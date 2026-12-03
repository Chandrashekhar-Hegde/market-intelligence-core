//! A price chart you can work with: scroll (or pinch) to zoom around the mouse, drag to move
//! through time, double-click to see everything, hover for the day's open/high/low/close.
use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    ActiveTheme,
    chart::{AreaChart, CandlestickChart, LineChart},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Bounds, ClickEvent, Context, EventEmitter, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement as _, PinchEvent, Pixels, Render,
    ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
    Window, canvas, div,
};

use crate::{api::Bar, fmt};

/// Never zoom in closer than this many sessions: below it a candle chart says nothing.
const MIN_BARS: usize = 20;
/// One press of + or −: the same as this many pixels of wheel (about a third wider or narrower).
pub(crate) const ZOOM_STEP: f32 = 100.0;
/// The daily ranges: about three months, a year, five and ten of trading sessions.
const RANGES: [(&str, usize); 4] = [("3M", 63), ("1Y", 250), ("5Y", 1250), ("10Y", 2500)];
/// The short ranges, drawn from intraday bars: label, and the range asked of the server
/// ("3d" is the last three sessions of the 5-day series).
pub const SHORT: [(&str, &str); 4] = [("1D", "1d"), ("3D", "3d"), ("1W", "5d"), ("1M", "1mo")];
/// The chart styles on offer (owner, 30 Nov 2026), and how each is named on its button.
pub const STYLES: [(&str, &str); 5] = [
    ("candles", "Candles"),
    ("line", "Line"),
    ("area", "Area"),
    ("bars", "Bars"),
    ("heikin", "Heikin-Ashi"),
];
/// "Bars" are candles this thin: the high-low line with the open-to-close body as a narrow bar.
const BAR_BODY: f32 = 0.15;

/// The chart asks its owner for intraday bars of a short range.
pub struct WantIntraday(pub &'static str);

/// Intraday bars on show: the range, the bars with their start times, and the bar length.
struct Intraday {
    range: &'static str,
    bars: Vec<Bar>,
    starts: Vec<i64>,
    step: i64,
}

/// Heikin-Ashi bars (smoothed, not traded prices): close = (o+h+l+c)/4, open = the mean of the
/// previous bar's smoothed open and close, high and low widened to include them.
pub fn heikin_ashi(bars: &[Bar]) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::with_capacity(bars.len());
    for b in bars {
        let close = (b.open + b.high + b.low + b.close) / 4.0;
        let open = out
            .last()
            .map_or((b.open + b.close) / 2.0, |p| (p.open + p.close) / 2.0);
        out.push(Bar {
            date: b.date.clone(),
            open,
            high: b.high.max(open).max(close),
            low: b.low.min(open).min(close),
            close,
        });
    }
    out
}

/// A pause longer than this between bars separates two sessions: lunch breaks (Tokyo, Hong
/// Kong) are under 2 hours, the night between sessions over 15.
const SESSION_GAP: i64 = 6 * 3600;

/// The latest session so far as one daily bar, from its intraday bars (a "1d" answer holds one
/// session): the first open, the highest high, the lowest low and the latest close. Dated by the
/// session's first trade in IST, which is the exchange's own date for every market from Europe
/// westward and Japan eastward: a US session starts at 20:00 IST on New York's date and runs
/// past IST midnight, crypto's day starts at 05:30 IST on the UTC date.
pub fn today_bar(points: &[(i64, f64, f64, f64, f64)]) -> Option<Bar> {
    // The latest session: the points after the last pause longer than `SESSION_GAP`.
    let from = points
        .windows(2)
        .rposition(|w| w[1].0 - w[0].0 > SESSION_GAP)
        .map_or(0, |i| i + 1);
    let points = &points[from..];
    let first = points.first()?;
    let date = chrono::DateTime::from_timestamp(first.0 + 330 * 60, 0)?
        .format("%Y-%m-%d")
        .to_string();
    Some(Bar {
        date,
        open: first.1,
        high: points.iter().map(|p| p.2).fold(f64::NEG_INFINITY, f64::max),
        low: points.iter().map(|p| p.3).fold(f64::INFINITY, f64::min),
        close: points.last()?.4,
    })
}

/// Intraday bars from (start, open, high, low, close), labelled in IST: times for one day, day
/// and time for longer ranges. "3d" keeps the last three sessions.
pub fn intraday_bars(range: &str, points: &[(i64, f64, f64, f64, f64)]) -> (Vec<Bar>, Vec<i64>) {
    let ist = |t: i64| chrono::DateTime::from_timestamp(t + 330 * 60, 0).unwrap_or_default();
    let mut points = points.to_vec();
    if range == "3d" {
        let mut days: Vec<chrono::NaiveDate> =
            points.iter().map(|p| ist(p.0).date_naive()).collect();
        days.dedup();
        if let Some(first) = days.iter().rev().nth(2).copied() {
            points.retain(|p| ist(p.0).date_naive() >= first);
        }
    }
    let format = if range == "1d" {
        "%H:%M"
    } else {
        "%d %b %H:%M"
    };
    let bars = points
        .iter()
        .map(|&(t, open, high, low, close)| Bar {
            date: ist(t).format(format).to_string(),
            open,
            high,
            low,
            close,
        })
        .collect();
    (bars, points.iter().map(|p| p.0).collect())
}

/// How much one pixel of wheel widens the view (0.3%): `ZOOM_STEP` of wheel is about a third.
const ZOOM_PER_PIXEL: f32 = 0.003;

/// A wheel over a chart zooms it only with Ctrl or ⌘ held (how browsers also deliver a trackpad
/// pinch); a plain wheel belongs to the page, which must keep scrolling with the pointer over a
/// chart (owner, 29 Nov). The answer is how far to zoom out, in pixels: GPUI reports a wheel
/// turned up as a positive scroll on every platform, and that means "zoom in".
pub(crate) fn zoom_request(ev: &ScrollEvent) -> Option<f32> {
    (ev.modifiers.control || ev.modifiers.platform)
        .then(|| -f32::from(ev.delta.pixel_delta(crate::tokens::SCROLL_LINE).y))
}

/// A trackpad pinch (GPUI's own gesture on the desktop): opening the fingers zooms in.
pub(crate) fn pinch_out_by(ev: &PinchEvent) -> f32 {
    -ev.delta / ZOOM_PER_PIXEL
}

pub struct PriceChart {
    bars: Vec<Bar>,
    start: usize,
    end: usize,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(f32, usize, usize)>,
    /// Set while a short range (intraday bars) is on show instead of the daily window.
    intraday: Option<Intraday>,
    /// The date of the live "today" bar appended to the daily bars, while the market trades.
    today: Option<String>,
    /// The style chosen here; until then, the one saved in Settings (candles without them).
    style: Option<&'static str>,
}

impl EventEmitter<WantIntraday> for PriceChart {}

impl PriceChart {
    pub fn new() -> Self {
        Self {
            bars: Vec::new(),
            start: 0,
            end: 0,
            bounds: Rc::default(),
            drag: None,
            intraday: None,
            today: None,
            style: None,
        }
    }

    /// New bars, showing the last `sessions` of them. A short range on show keeps its tab but
    /// asks for the new bars' intraday ones: the old instrument's must never take a live trade.
    pub fn set(&mut self, bars: Vec<Bar>, sessions: usize, cx: &mut Context<Self>) {
        self.end = bars.len();
        self.start = self.end.saturating_sub(sessions);
        self.bars = bars;
        self.today = None;
        if let Some(i) = self.intraday.take() {
            cx.emit(WantIntraday(i.range));
        }
        cx.notify();
    }

    /// Show the last `sessions` (a range tab) of the daily bars.
    pub fn show_last(&mut self, sessions: usize, cx: &mut Context<Self>) {
        self.intraday = None;
        self.end = self.bars.len();
        self.start = self.end.saturating_sub(sessions);
        cx.notify();
    }

    /// Intraday bars for a short range (1D, 3D, 1W, 1M), from the owner's fetch.
    pub fn set_intraday(
        &mut self,
        range: &'static str,
        points: &[(i64, f64, f64, f64, f64)],
        cx: &mut Context<Self>,
    ) {
        let (bars, starts) = intraday_bars(range, points);
        if bars.is_empty() {
            return;
        }
        let step = starts
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|d| *d > 0)
            .min()
            .unwrap_or(60);
        self.intraday = Some(Intraday {
            range,
            bars,
            starts,
            step,
        });
        cx.notify();
    }

    /// The short range on show, if any (its intraday bars are fetched again now and then).
    pub fn intraday_range(&self) -> Option<&'static str> {
        self.intraday.as_ref().map(|i| i.range)
    }

    /// Today's session so far as the last daily bar (replacing it if it is already today's), so
    /// the daily ranges move during the session.
    pub fn set_today(&mut self, bar: Bar, cx: &mut Context<Self>) {
        let at_end = self.end == self.bars.len();
        if self.bars.last().is_some_and(|b| b.date == bar.date) {
            *self.bars.last_mut().expect("non-empty") = bar.clone();
        } else {
            self.bars.push(bar.clone());
            if at_end {
                self.end = self.bars.len();
                self.start = (self.start + 1).min(self.end.saturating_sub(1));
            }
        }
        self.today = Some(bar.date);
        cx.notify();
    }

    /// A live trade at `price` (Unix seconds `at`): the last intraday bar takes it, or a new bar
    /// starts once its interval has passed; on the daily ranges, today's bar takes it.
    pub fn live(&mut self, price: f64, at: i64, cx: &mut Context<Self>) {
        if let Some(i) = &mut self.intraday {
            let (Some(last), Some(&start)) = (i.bars.last_mut(), i.starts.last()) else {
                return;
            };
            if at < start + i.step {
                last.close = price;
                last.high = last.high.max(price);
                last.low = last.low.min(price);
            } else {
                let begin = start + i.step * ((at - start) / i.step);
                let fmt = if i.range == "1d" {
                    "%H:%M"
                } else {
                    "%d %b %H:%M"
                };
                let date = chrono::DateTime::from_timestamp(begin + 330 * 60, 0)
                    .unwrap_or_default()
                    .format(fmt)
                    .to_string();
                i.bars.push(Bar {
                    date,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                });
                i.starts.push(begin);
            }
            cx.notify();
        } else if let (Some(today), Some(last)) = (&self.today, self.bars.last_mut())
            && last.date == *today
        {
            last.close = price;
            last.high = last.high.max(price);
            last.low = last.low.min(price);
            cx.notify();
        }
    }

    /// Where the mouse is across the chart, 0 at the left edge and 1 at the right.
    fn across(&self, x: Pixels) -> f32 {
        let b = self.bounds.get();
        let w = f32::from(b.size.width).max(1.0);
        ((f32::from(x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0)
    }

    fn zoom(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) {
        // A plain wheel scrolls the page; only Ctrl/⌘ + wheel zooms (and then the page stays).
        let Some(dy) = zoom_request(ev) else { return };
        cx.stop_propagation();
        if self.intraday.is_some() {
            return;
        }
        (self.start, self.end) = zoom_window(
            self.start,
            self.end,
            self.bars.len(),
            dy,
            self.across(ev.position.x),
        );
        cx.notify();
    }

    fn pan(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((x0, s0, e0)) = self.drag else {
            return;
        };
        if !ev.dragging() || self.intraday.is_some() {
            self.drag = None;
            return;
        }
        cx.stop_propagation();
        let w = f32::from(self.bounds.get().size.width).max(1.0);
        (self.start, self.end) =
            pan_window(s0, e0, self.bars.len(), (f32::from(ev.position.x) - x0) / w);
        cx.notify();
    }

    /// The + / − buttons: zoom around the latest day.
    fn step(&mut self, dy: f32, cx: &mut Context<Self>) {
        if self.intraday.is_some() {
            return;
        }
        (self.start, self.end) = zoom_window(self.start, self.end, self.bars.len(), dy, 1.0);
        cx.notify();
    }

    fn show_all(&mut self, cx: &mut Context<Self>) {
        self.intraday = None;
        (self.start, self.end) = (0, self.bars.len());
        cx.notify();
    }
}

/// + / − / All buttons for a chart that zooms; `id` keeps each chart's buttons apart.
pub(crate) fn zoom_buttons<T: 'static>(
    id: &'static str,
    cx: &mut Context<T>,
    zoom_in: impl Fn(&mut T, &mut Context<T>) + 'static,
    zoom_out: impl Fn(&mut T, &mut Context<T>) + 'static,
    all: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> gpui_kit::Div {
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    h_flex()
        .gap_1()
        .child(
            Button::new((id, 0usize))
                .label("+")
                .ghost()
                .compact()
                .tooltip("Zoom in")
                .on_click(cx.listener(move |t, _, _, cx| zoom_in(t, cx))),
        )
        .child(
            Button::new((id, 1usize))
                .label("−")
                .ghost()
                .compact()
                .tooltip("Zoom out")
                .on_click(cx.listener(move |t, _, _, cx| zoom_out(t, cx))),
        )
        .child(
            Button::new((id, 2usize))
                .label("All")
                .ghost()
                .compact()
                .tooltip("Show everything")
                .on_click(cx.listener(move |t, _, _, cx| all(t, cx))),
        )
}

impl Render for PriceChart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::Selectable as _;
        use gpui_kit::component::button::{Button, ButtonVariants as _};
        let muted = cx.theme().muted_foreground;
        let pal = crate::tokens::palette(cx);
        if self.bars.is_empty() {
            return v_flex().child(div().text_color(muted).child("No prices."));
        }
        let style: String = match self.style {
            Some(s) => s.to_string(),
            None => cx
                .try_global::<crate::settings::Prefs>()
                .map_or_else(|| "candles".to_string(), |p| p.chart_style.clone()),
        };
        let (shown, unit) = match &self.intraday {
            Some(i) => (i.bars.clone(), "bars"),
            None => (self.bars[self.start..self.end].to_vec(), "sessions"),
        };
        let (first, last) = (shown[0].date.clone(), shown[shown.len() - 1].date.clone());
        let change = shown[shown.len() - 1].close / shown[0].close - 1.0;
        let n = shown.len();
        let bounds = Rc::clone(&self.bounds);
        let short = self.intraday_range();
        let range_row = h_flex()
            .gap_1()
            .children(SHORT.map(|(label, range)| {
                Button::new(label)
                    .label(label)
                    .ghost()
                    .compact()
                    .selected(short == Some(range))
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(WantIntraday(range))))
            }))
            .child(div().w(crate::tokens::GAP))
            .children(RANGES.map(|(label, sessions)| {
                let width = self.end - self.start;
                Button::new(label)
                    .label(label)
                    .ghost()
                    .compact()
                    .selected(
                        short.is_none()
                            && width == sessions.min(self.bars.len())
                            && self.end == self.bars.len(),
                    )
                    .on_click(cx.listener(move |c, _, _, cx| c.show_last(sessions, cx)))
            }));
        let style_row = h_flex().gap_1().children(STYLES.map(|(key, label)| {
            Button::new(SharedString::from(format!("style-{key}")))
                .label(label)
                .ghost()
                .compact()
                .selected(style == key)
                .on_click(cx.listener(move |c, _, _, cx| {
                    c.style = Some(key);
                    if cx.has_global::<crate::settings::Prefs>() {
                        crate::settings::update(cx, |p| p.chart_style = key.to_string());
                    }
                    cx.notify();
                }))
        }));
        let (lo, hi) = shown
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
                (lo.min(b.low), hi.max(b.high))
            });
        let pad = (hi - lo).max(hi.abs() * 1e-4) * 0.05;
        let ticks = (n / 6).max(1);
        let chart: AnyElement = match style.as_str() {
            "line" => LineChart::new(shown.clone())
                .x(|b: &Bar| b.date.clone())
                .y(|b: &Bar| b.close)
                .stroke(pal.zero)
                .linear()
                .y_domain(lo - pad, hi + pad)
                .tick_margin(ticks)
                .appear(false)
                .tooltip_value(|_, v| fmt::price(v).into())
                .into_any_element(),
            "area" => AreaChart::new(shown.clone())
                .x(|b: &Bar| b.date.clone())
                .y(|b: &Bar| b.close)
                .stroke(pal.zero)
                .fill(pal.fan_inner)
                .linear()
                .y_domain(lo - pad, hi + pad)
                .tick_margin(ticks)
                .appear(false)
                .tooltip_value(|_, _, v| fmt::price(v).into())
                .into_any_element(),
            _ => {
                let data = if style == "heikin" {
                    heikin_ashi(&shown)
                } else {
                    shown.clone()
                };
                CandlestickChart::new(data)
                    .x(|b| b.date.clone())
                    .open(|b| b.open)
                    .high(|b| b.high)
                    .low(|b| b.low)
                    .close(|b| b.close)
                    .bullish(pal.up)
                    .bearish(pal.down)
                    .body_width_ratio(if style == "bars" { BAR_BODY } else { 0.7 })
                    .tick_margin(ticks)
                    .appear(false)
                    .tooltip_value(|_, _, v| fmt::price(v).into())
                    .into_any_element()
            }
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(format!("{first} to {last} · {n} {unit} · {}", fmt::pct(change)))
                    .child(div().flex_1())
                    // The ranges sit next to the chart they change.
                    .child(range_row)
                    .child(zoom_buttons(
                        "price-zoom",
                        cx,
                        |c, cx| c.step(-ZOOM_STEP, cx),
                        |c, cx| c.step(ZOOM_STEP, cx),
                        |c, cx| c.show_all(cx),
                    )),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .text_xs()
                    .text_color(muted)
                    .child(style_row)
                    .child(div().flex_1())
                    .child(match (short, style.as_str()) {
                        (_, "heikin") => "Heikin-Ashi: smoothed prices, not trades · hover for the smoothed value",
                        (Some(_), _) => "Today's moves in short bars, updated live · hover for a bar",
                        (None, _) => "Ctrl/⌘ + scroll or pinch to zoom · drag to move · hover for the day",
                    }),
            )
            .child(
                div()
                    .id("price-chart")
                    .test_support()
                    .relative()
                    .h(crate::tokens::PRICE_CHART_H)
                    .w_full()
                    .cursor_grab()
                    .child(
                        canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .child(chart)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.zoom(ev, cx)))
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        cx.stop_propagation();
                        if this.intraday.is_some() {
                            return;
                        }
                        let f = this.across(ev.position.x);
                        (this.start, this.end) =
                            zoom_window(this.start, this.end, this.bars.len(), pinch_out_by(ev), f);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, _| {
                            this.drag = Some((f32::from(ev.position.x), this.start, this.end));
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.pan(ev, cx)))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.drag = None;
                        if ev.click_count() >= 2 {
                            this.show_all(cx);
                        }
                    })),
            )
    }
}

/// Zoom the window [start, end) of `len` bars by a scroll of `dy` pixels, keeping the bar under
/// the mouse (at fraction `f` across) where it is. Scrolling down (positive) widens the view.
pub(crate) fn zoom_window(start: usize, end: usize, len: usize, dy: f32, f: f32) -> (usize, usize) {
    let n = (end - start).max(1) as f32;
    let new_n = (n * (1.0 + dy * ZOOM_PER_PIXEL))
        .clamp(MIN_BARS.min(len) as f32, len as f32)
        .round() as usize;
    let anchor = start as f32 + f * n;
    let s = ((anchor - f * new_n as f32).round().max(0.0) as usize).min(len - new_n);
    (s, s + new_n)
}

/// Move the window by a drag of `frac` of the chart's width (right = back in time).
pub(crate) fn pan_window(s0: usize, e0: usize, len: usize, frac: f32) -> (usize, usize) {
    let n = e0 - s0;
    let shift = (frac * n as f32).round() as i64;
    let s = (s0 as i64 - shift).clamp(0, (len - n) as i64) as usize;
    (s, s + n)
}

/// Test help shared by the chart tests: a wheel with Ctrl held, as browsers send a pinch.
#[cfg(test)]
pub(crate) mod test_util {
    use gpui_kit::{
        App, InputEvent as _, Modifiers, MouseMoveEvent, ScrollDelta, ScrollEvent, Window, point,
        px,
    };

    pub fn ctrl_scroll(window: &mut Window, id: &'static str, dy: f32, cx: &mut App) {
        use gpui_kit::test::TestWindowExt as _;
        window.render_frame(cx);
        let position = window.find(id).bounds().center();
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        window.dispatch_event(
            MouseMoveEvent {
                position,
                modifiers: ctrl,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.dispatch_event(
            ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(dy))),
                modifiers: ctrl,
                ..Default::default()
            }
            .to_platform_input(),
            cx,
        );
        window.render_frame(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    fn bar(date: &str, o: f64, h: f64, l: f64, c: f64) -> Bar {
        Bar {
            date: date.into(),
            open: o,
            high: h,
            low: l,
            close: c,
        }
    }

    #[test]
    fn heikin_ashi_matches_a_hand_worked_series() {
        let ha = heikin_ashi(&[
            bar("d1", 10.0, 12.0, 9.0, 11.0),
            bar("d2", 11.0, 13.0, 10.0, 12.0),
        ]);
        // First bar: close (10+12+9+11)/4 = 10.5, open (10+11)/2 = 10.5.
        assert!((ha[0].close - 10.5).abs() < 1e-12 && (ha[0].open - 10.5).abs() < 1e-12);
        // Second: close (11+13+10+12)/4 = 11.5, open (10.5+10.5)/2 = 10.5, high 13, low 10.
        assert!((ha[1].close - 11.5).abs() < 1e-12 && (ha[1].open - 10.5).abs() < 1e-12);
        assert_eq!((ha[1].high, ha[1].low), (13.0, 10.0));
    }

    #[test]
    fn intraday_bars_keep_three_sessions_for_3d_and_today_is_one_bar() {
        // Four IST days (09:15 IST = 03:45 UTC), two bars each, 5 minutes apart.
        let day0 = 1_796_010_300i64; // 2026-11-30 03:45 UTC
        let points: Vec<(i64, f64, f64, f64, f64)> = (0..4)
            .flat_map(|d| {
                (0..2).map(move |k| (day0 - (3 - d) * 86_400 + k * 300, 100.0, 101.0, 99.0, 100.5))
            })
            .collect();
        let (bars, starts) = intraday_bars("3d", &points);
        assert_eq!(bars.len(), 6, "the last three sessions only");
        assert_eq!(starts[0], day0 - 2 * 86_400);
        let (one, _) = intraday_bars("1d", &points[6..]);
        assert_eq!(one[0].date, "09:15");
        let today = today_bar(&points).unwrap();
        assert_eq!(today.date, "2026-11-30");
        assert_eq!(
            (today.open, today.high, today.low, today.close),
            (100.0, 101.0, 99.0, 100.5)
        );
    }

    #[test]
    fn a_us_session_past_ist_midnight_is_one_bar_on_new_yorks_date() {
        // 2 Dec 2026, 14:30 UTC (20:00 IST) to 3 Dec 02:00 IST (20:30 UTC).
        let open = 1_796_221_800;
        let points = [
            (open, 100.0, 101.0, 99.5, 100.5),
            (open + 4 * 3600, 100.5, 103.0, 100.0, 102.0),
            (open + 6 * 3600, 102.0, 102.5, 98.0, 99.0),
        ];
        let b = today_bar(&points).unwrap();
        assert_eq!(b.date, "2026-12-02");
        assert_eq!((b.open, b.high, b.low, b.close), (100.0, 103.0, 98.0, 99.0));
    }

    #[gpui_kit::test]
    async fn new_bars_drop_the_old_instruments_intraday_ones(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::init);
        let chart = cx.update(|cx| cx.new(|_| PriceChart::new()));
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let a = asked.clone();
        cx.update(|cx| {
            cx.subscribe(&chart, move |_, w: &WantIntraday, _| {
                a.borrow_mut().push(w.0)
            })
            .detach();
            chart.update(cx, |c, cx| {
                c.set(vec![bar("2026-11-27", 1.0, 1.0, 1.0, 1.0)], 250, cx);
                c.set_intraday("1d", &[(1_796_010_300, 100.0, 100.0, 100.0, 100.0)], cx);
                // Another instrument opens while 1D is on show.
                c.set(vec![bar("2026-11-27", 50.0, 50.0, 50.0, 50.0)], 250, cx);
                assert!(c.intraday.is_none(), "the old 1-minute bars are gone");
                c.live(51.0, 1_796_010_330, cx);
                assert_eq!(
                    c.bars.last().unwrap().close,
                    50.0,
                    "no stray trade lands anywhere"
                );
            });
        });
        cx.run_until_parked();
        assert_eq!(
            *asked.borrow(),
            vec!["1d"],
            "and its own 1-minute bars are asked for"
        );
    }

    #[gpui_kit::test]
    async fn live_trades_move_the_last_bar_and_start_new_ones(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::init);
        let chart = cx.update(|cx| cx.new(|_| PriceChart::new()));
        cx.update(|cx| {
            chart.update(cx, |c, cx| {
                c.set(vec![bar("2026-11-27", 1.0, 1.0, 1.0, 1.0)], 250, cx);
                // Today's bar so far, then a live trade above its high.
                c.set_today(bar("2026-11-30", 100.0, 101.0, 99.0, 100.5), cx);
                c.live(102.0, 1_796_020_000, cx);
                assert_eq!(c.bars.len(), 2);
                let t = c.bars.last().unwrap();
                assert_eq!((t.close, t.high), (102.0, 102.0));
                // One-minute bars: a trade inside the last bar updates it, a later one starts a new bar.
                c.set_intraday("1d", &[(1_796_010_300, 100.0, 100.0, 100.0, 100.0)], cx);
                c.live(100.4, 1_796_010_330, cx);
                assert_eq!(c.intraday.as_ref().unwrap().bars.len(), 1);
                c.live(100.6, 1_796_010_300 + 125, cx);
                let i = c.intraday.as_ref().unwrap();
                assert_eq!(i.bars.len(), 2);
                assert_eq!(
                    i.starts[1],
                    1_796_010_300 + 120,
                    "the new bar starts on its minute"
                );
                assert_eq!(i.bars[0].close, 100.4);
            });
        });
    }

    #[gpui_kit::test]
    async fn every_style_draws_and_short_ranges_ask_for_intraday_bars(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, size};
        cx.update(gpui_kit::init);
        let bars: Vec<Bar> = (0..300)
            .map(|i| bar(&format!("d{i}"), 100.0, 102.0, 99.0, 100.0 + i as f64 * 0.1))
            .collect();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (window, chart) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: gpui_kit::Point::default(),
                    size: size(px(1100.), px(700.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| {
                cx.new(|cx| {
                    let mut c = PriceChart::new();
                    c.set(bars, 250, cx);
                    c
                })
            })
            .expect("window")
        });
        let seen = asked.clone();
        cx.update(|cx| {
            cx.subscribe(&chart, move |_, w: &WantIntraday, _| {
                seen.borrow_mut().push(w.0)
            })
            .detach();
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for (key, _) in STYLES {
                window.click(SharedString::from(format!("style-{key}")), cx);
                window.render_frame(cx);
                assert_eq!(chart.read(cx).style, Some(key));
                assert!(window.find("price-chart").visible(), "{key} draws");
            }
            window.click("1W", cx);
            window.click("1M", cx);
        })
        .unwrap();
        assert_eq!(*asked.borrow(), vec!["5d", "1mo"]);
    }

    /// A page that scrolls, with the chart on it.
    struct Page {
        chart: gpui_kit::Entity<PriceChart>,
        scroll: gpui_kit::ScrollHandle,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("page")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(v_flex().h(px(3000.)).child(self.chart.clone()))
        }
    }

    #[gpui_kit::test]
    async fn a_plain_wheel_scrolls_the_page_and_ctrl_wheel_zooms_the_chart(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AppContext as _, ScrollDelta, point, size};
        cx.update(gpui_kit::init);
        let bars: Vec<Bar> = (0..300)
            .map(|i| Bar {
                date: format!("d{i}"),
                open: 100.0,
                high: 101.0,
                low: 99.0,
                close: 100.0 + i as f64 * 0.1,
            })
            .collect();
        let (window, page) = cx.update(|cx| {
            let options = gpui_kit::WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds {
                    origin: gpui_kit::Point::default(),
                    size: size(px(1000.), px(700.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| {
                let chart = cx.new(|cx| {
                    let mut c = PriceChart::new();
                    c.set(bars, 100, cx);
                    c
                });
                cx.new(|_| Page {
                    chart,
                    scroll: gpui_kit::ScrollHandle::new(),
                })
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // A plain wheel down over the chart scrolls the page; the chart stays as it was.
            window.scroll(
                "price-chart",
                ScrollDelta::Pixels(point(px(0.), px(-120.))),
                cx,
            );
            window.render_frame(cx);
            let p = page.read(cx);
            assert_eq!(
                p.chart.read(cx).end - p.chart.read(cx).start,
                100,
                "the chart moved"
            );
            assert!(p.scroll.offset().y < px(0.), "the page must scroll");
            let scrolled = p.scroll.offset().y;
            // Ctrl + wheel up zooms the chart in, and the page stays where it is.
            test_util::ctrl_scroll(window, "price-chart", 120., cx);
            let p = page.read(cx);
            let c = p.chart.read(cx);
            assert!(c.end - c.start < 100, "zoomed in: {}..{}", c.start, c.end);
            assert_eq!(p.scroll.offset().y, scrolled, "the page must not move");
            // A range button shows the last year again.
            p.chart.clone().update(cx, |c, cx| c.show_all(cx));
            page.read(cx).scroll.set_offset(point(px(0.), px(0.)));
            window.render_frame(cx);
            window.click("1Y", cx);
            let c = page.read(cx).chart.read(cx);
            assert_eq!(
                (c.start, c.end),
                (50, 300),
                "1Y shows the last 250 sessions"
            );
        })
        .unwrap();
    }

    #[test]
    fn zoom_keeps_the_bar_under_the_mouse_and_stays_in_range() {
        // 250 of 2500 bars, mouse in the middle: zooming in halves around bar 2375.
        let (s, e) = zoom_window(2250, 2500, 2500, -170.0, 0.5);
        assert!(e - s < 250 && e - s >= MIN_BARS, "{s}..{e}");
        assert!(((s + e) / 2).abs_diff(2375) <= 1, "{s}..{e}");
        // Zooming far out shows everything, never past the ends.
        assert_eq!(zoom_window(2250, 2500, 2500, 10_000.0, 0.5), (0, 2500));
        // Never closer than MIN_BARS.
        let (s, e) = zoom_window(0, 30, 2500, -10_000.0, 0.0);
        assert_eq!(e - s, MIN_BARS);
    }

    #[test]
    fn dragging_right_goes_back_in_time_and_stops_at_the_ends() {
        assert_eq!(pan_window(2250, 2500, 2500, 0.4), (2150, 2400));
        assert_eq!(pan_window(100, 350, 2500, 1.0), (0, 250));
        assert_eq!(pan_window(2250, 2500, 2500, -1.0), (2250, 2500));
    }
}
