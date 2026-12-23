//! A price chart you can work with: scroll (or pinch) to zoom around the mouse, drag to move
//! through time, double-click to see everything, hover for a crosshair that snaps to each bar
//! and reads its open/high/low/close, and draw lines that show the % move between two points.
use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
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
/// What can be drawn over the prices (0.23, 0.24), saved in Settings. Drawing tools, not calls:
/// none of them has passed a test here (CHART-TO-QUANT), apart from the 200-day average the lean
/// reads.
pub const LAYERS: [(&str, &str); 16] = [
    ("avg5", "5-day"),
    ("avg10", "10-day"),
    ("avg20", "20-day"),
    ("avg50", "50-day"),
    ("avg200", "200-day"),
    ("ema", "Exponential"),
    ("bollinger", "Bollinger"),
    ("vwap", "VWAP"),
    ("levels", "Support & resistance"),
    ("prev", "Yesterday's high, low, close"),
    ("year", "52-week high, low"),
    ("boxes", "Find consolidation"),
    ("rsi", "RSI"),
    ("macd", "MACD"),
    ("volume", "Volume"),
    ("log", "Log scale"),
];
/// The tools in groups, as the toggles show them (0.26).
const TOOL_GROUPS: [(&str, &[&str]); 4] = [
    (
        "Averages",
        &["avg5", "avg10", "avg20", "avg50", "avg200", "ema"],
    ),
    (
        "Bands and levels",
        &["bollinger", "vwap", "levels", "prev", "year", "boxes"],
    ),
    ("Under the chart", &["rsi", "macd", "volume"]),
    ("Scale", &["log"]),
];

/// The averages offered, with the colour each is drawn in (`tokens::series`).
const AVERAGES: [(&str, usize, usize); 5] = [
    ("avg5", 5, 9),
    ("avg10", 10, 5),
    ("avg20", 20, 7),
    ("avg50", 50, 8),
    ("avg200", 200, 6),
];
/// How many support and how many resistance levels are drawn: the nearest to the price.
const LEVELS_EACH: usize = 2;
/// The 52-week high and low: about 250 sessions.
const YEAR_BARS: usize = 250;

/// The nearest swing lows under `price` (support) and swing highs over it (resistance), up to
/// `LEVELS_EACH` of each, nearest first.
pub fn support_resistance(bars: &[Bar], price: f64) -> (Vec<f64>, Vec<f64>) {
    let (h, l): (Vec<f64>, Vec<f64>) = bars.iter().map(|b| (b.high, b.low)).unzip();
    let (tops, bottoms) = gm_domain::indicators::swings(&h, &l, gm_domain::indicators::SWING_SIDE);
    let mut support: Vec<f64> = bottoms
        .iter()
        .map(|&i| l[i])
        .filter(|p| *p < price)
        .collect();
    let mut resistance: Vec<f64> = tops.iter().map(|&i| h[i]).filter(|p| *p > price).collect();
    support.sort_by(|a, b| b.total_cmp(a));
    resistance.sort_by(f64::total_cmp);
    support.dedup_by(|a, b| (*a / *b - 1.0).abs() < 0.002);
    resistance.dedup_by(|a, b| (*a / *b - 1.0).abs() < 0.002);
    support.truncate(LEVELS_EACH);
    resistance.truncate(LEVELS_EACH);
    (support, resistance)
}

/// What the latest consolidation box says: "Tight for 12 days between ₹98.20 and ₹101.40:
/// a close above ₹101.40 breaks out".
pub fn box_words(b: &gm_domain::indicators::Consolidation, last_index: usize, last: f64) -> String {
    let days = b.end + 1 - b.start;
    let state = if b.end == last_index {
        format!("a close above ₹{} breaks out", fmt::price(b.high))
    } else if last > b.high {
        "it has broken out above it".to_string()
    } else if last < b.low {
        "it has broken down below it".to_string()
    } else {
        "it is back inside it".to_string()
    };
    format!(
        "Tight for {days} bars between ₹{} and ₹{}: {state}",
        fmt::price(b.low),
        fmt::price(b.high)
    )
}
/// Volume bars take the bottom fifth of the plot.
const VOLUME_SHARE: f32 = 0.2;

/// Another symbol's closes on the shown bars' days, rebased to the shown close on the first day
/// both have: (position, rebased price).
pub fn versus(shown: &[Bar], other: &std::collections::HashMap<String, f64>) -> Vec<(f64, f64)> {
    let Some(scale) = shown
        .iter()
        .find_map(|b| other.get(&b.date).map(|o| b.close / o))
    else {
        return Vec::new();
    };
    shown
        .iter()
        .enumerate()
        .filter_map(|(i, b)| other.get(&b.date).map(|o| (i as f64, o * scale)))
        .collect()
}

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
            volume: b.volume,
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
pub fn today_bar(points: &[crate::api::Minute]) -> Option<Bar> {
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
        volume: points.iter().map(|p| p.5).sum(),
        date,
        open: first.1,
        high: points.iter().map(|p| p.2).fold(f64::NEG_INFINITY, f64::max),
        low: points.iter().map(|p| p.3).fold(f64::INFINITY, f64::min),
        close: points.last()?.4,
    })
}

/// Intraday bars from (start, open, high, low, close), labelled in IST: times for one day, day
/// and time for longer ranges. "3d" keeps the last three sessions.
pub fn intraday_bars(range: &str, points: &[crate::api::Minute]) -> (Vec<Bar>, Vec<i64>) {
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
        .map(|&(t, open, high, low, close, volume)| Bar {
            volume,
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

/// A line drawn on the chart from `a` to `b`, each (where, price). "Where" is the daily bar's
/// index, or for intraday bars their start time in Unix seconds, so a line stays put as bars
/// arrive.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drawn {
    intraday: bool,
    a: (f64, f64),
    b: (f64, f64),
}

/// A drawn line as shown: its ends as (bar of the window, price), and its words.
type Segment = ((f64, f64), (f64, f64), String);
/// A line over the prices: its (position, price) points, colour and legend.
type Overlay = (Vec<(f64, f64)>, gpui_kit::Hsla, String);

/// Where bars and prices sit in the plot (pixels from its top-left corner); the price axis and
/// time labels sit outside it, to the right and below.
#[derive(Clone, Copy, Debug)]
struct Geo {
    w: f32,
    h: f32,
    n: usize,
    lo: f64,
    hi: f64,
    /// Prices on a log scale: equal % moves take equal heights.
    log: bool,
}

impl Geo {
    /// Across the plot for bar `i` of the window (its middle); fractions allowed.
    fn x(&self, i: f64) -> f32 {
        ((i + 0.5) / self.n.max(1) as f64) as f32 * self.w
    }
    fn y(&self, p: f64) -> f32 {
        if self.log {
            let (hi, lo) = (self.hi.ln(), self.lo.ln());
            return ((hi - p.max(f64::MIN_POSITIVE).ln()) / (hi - lo).max(f64::MIN_POSITIVE))
                as f32
                * self.h;
        }
        ((self.hi - p) / (self.hi - self.lo).max(f64::MIN_POSITIVE)) as f32 * self.h
    }
    /// The bar of the window under `x`, snapped to the nearest one.
    fn bar_at(&self, x: f32) -> usize {
        let i = (x / self.w.max(1.0)) as f64 * self.n as f64 - 0.5;
        (i.round().max(0.0) as usize).min(self.n.saturating_sub(1))
    }
    fn price_at(&self, y: f32) -> f64 {
        let f = (y / self.h.max(1.0)) as f64;
        if self.log {
            return (self.hi.ln() - f * (self.hi.ln() - self.lo.ln())).exp();
        }
        self.hi - f * (self.hi - self.lo)
    }
}

/// A round step for about `count` price lines across `range` (1, 2 or 5 times a power of ten).
fn nice_step(range: f64, count: f64) -> f64 {
    let raw = (range / count).max(f64::MIN_POSITIVE);
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    mag * if f < 1.5 {
        1.0
    } else if f < 3.0 {
        2.0
    } else if f < 7.0 {
        5.0
    } else {
        10.0
    }
}

/// A drawn point sticks to the bar's open, high, low or close when the mouse is this close to it.
const MAGNET_PX: f32 = 12.0;
/// About this many price lines on the axis, and time labels under the chart.
const PRICE_LINES: f64 = 5.0;
const TIME_LABELS: usize = 5;
/// Candles' bodies take this share of their slot.
const CANDLE_BODY: f32 = 0.7;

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
    /// What is drawn over the prices (`LAYERS` keys); read from Settings on the first draw.
    layers: Option<Vec<&'static str>>,
    /// "Compare with…": another symbol's closes by date.
    versus: Option<(String, std::collections::HashMap<String, f64>)>,
    /// The mouse over the chart, in pixels from its top-left corner.
    hover: Option<(f32, f32)>,
    /// "Draw a line" is on: dragging draws instead of moving through time.
    draw: bool,
    /// The chart tools' toggles are open (0.26: folded by default, so the chart sits near its
    /// ranges and the panes under it stay in view).
    tools_open: bool,
    lines: Vec<Drawn>,
    drawing: Option<Drawn>,
    /// Lines set by the screen (Live's range, level, stop and target): price, colour, label.
    marks: Vec<(f64, gpui_kit::Hsla, String)>,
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
            layers: None,
            versus: None,
            hover: None,
            draw: false,
            tools_open: false,
            lines: Vec::new(),
            drawing: None,
            marks: Vec::new(),
        }
    }

    /// Labelled lines from the screen, drawn whatever the chart's own layers are.
    pub fn set_marks(&mut self, marks: Vec<(f64, gpui_kit::Hsla, String)>, cx: &mut Context<Self>) {
        if marks != self.marks {
            self.marks = marks;
            cx.notify();
        }
    }

    /// New bars, showing the last `sessions` of them. A short range on show keeps its tab but
    /// asks for the new bars' intraday ones: the old instrument's must never take a live trade.
    /// Lines drawn on another instrument go.
    pub fn set(&mut self, bars: Vec<Bar>, sessions: usize, cx: &mut Context<Self>) {
        let first = |b: &[Bar]| b.first().map(|x| (x.date.clone(), x.close.to_bits()));
        if first(&self.bars) != first(&bars) {
            self.lines.clear();
        }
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

    /// Intraday bars for a short range (1D, 3D, 1W, 1M), from the owner's fetch. A new range
    /// shows all its bars; the same range fetched again keeps the zoom.
    pub fn set_intraday(
        &mut self,
        range: &'static str,
        points: &[crate::api::Minute],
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
        let same = self.intraday.as_ref().is_some_and(|i| i.range == range);
        let len = bars.len();
        if !same || self.end > len || self.end == self.series().len() {
            let width = if same { self.end - self.start } else { len };
            self.end = len;
            self.start = len.saturating_sub(width);
        }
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

    /// The bars on show: the short range's, or the daily ones.
    fn has(&self, layer: &str) -> bool {
        self.layers.as_ref().is_some_and(|l| l.contains(&layer))
    }

    fn toggle(&mut self, layer: &'static str, cx: &mut Context<Self>) {
        let l = self.layers.get_or_insert_with(Vec::new);
        if let Some(i) = l.iter().position(|k| *k == layer) {
            l.remove(i);
        } else {
            l.push(layer);
        }
        let saved: Vec<String> = l.iter().map(|k| k.to_string()).collect();
        if cx.has_global::<crate::settings::Prefs>() {
            crate::settings::update(cx, |p| p.chart_layers = saved);
        }
        cx.notify();
    }

    /// Draws another symbol's daily closes over these, rebased (None takes it away).
    pub fn set_versus(&mut self, other: Option<(String, Vec<Bar>)>, cx: &mut Context<Self>) {
        self.versus =
            other.map(|(s, bars)| (s, bars.into_iter().map(|b| (b.date, b.close)).collect()));
        cx.notify();
    }

    fn series(&self) -> &[Bar] {
        self.intraday.as_ref().map_or(&self.bars, |i| &i.bars)
    }

    /// Today's session so far as the last daily bar (replacing it if it is already today's), so
    /// the daily ranges move during the session.
    pub fn set_today(&mut self, bar: Bar, cx: &mut Context<Self>) {
        let at_end = self.intraday.is_none() && self.end == self.bars.len();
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
                let following = self.end == i.bars.len();
                i.bars.push(Bar {
                    volume: 0.0,
                    date,
                    open: price,
                    high: price,
                    low: price,
                    close: price,
                });
                i.starts.push(begin);
                if following {
                    self.end = i.bars.len();
                }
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

    /// The plot's geometry for the bars on show, from the chart's size at the last frame.
    fn geo(&self) -> Option<Geo> {
        let b = self.bounds.get();
        let shown = self.series().get(self.start..self.end)?;
        if shown.is_empty() {
            return None;
        }
        let (lo, hi) = shown
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
                (lo.min(b.low), hi.max(b.high))
            });
        let pad = (hi - lo).max(hi.abs() * 1e-4) * 0.05;
        Some(Geo {
            w: (f32::from(b.size.width) - f32::from(crate::tokens::CHART_AXIS_W)).max(1.0),
            h: (f32::from(b.size.height) - f32::from(crate::tokens::CHART_AXIS_H)).max(1.0),
            n: shown.len(),
            lo: lo - pad,
            hi: hi + pad,
            log: self.has("log") && lo - pad > 0.0,
        })
    }

    /// "Where" for a bar position of the whole series (fractions allowed): the daily index, or
    /// the intraday time.
    fn key_of(&self, pos: f64) -> f64 {
        match &self.intraday {
            None => pos,
            Some(i) => {
                let k = (pos.floor().max(0.0) as usize).min(i.starts.len().saturating_sub(1));
                i.starts[k] as f64 + (pos - k as f64) * i.step as f64
            }
        }
    }

    /// The bar position of the whole series for a "where".
    fn pos_of(&self, key: f64) -> f64 {
        match &self.intraday {
            None => key,
            Some(i) => {
                let k = i
                    .starts
                    .partition_point(|s| *s as f64 <= key)
                    .saturating_sub(1);
                k as f64 + (key - i.starts.get(k).copied().unwrap_or(0) as f64) / i.step as f64
            }
        }
    }

    /// The point under the mouse (pixels in the plot) as (where, price): on the nearest bar,
    /// and on its open, high, low or close when the mouse is within `MAGNET_PX` of one.
    fn point_at(&self, (x, y): (f32, f32)) -> Option<(f64, f64)> {
        let g = self.geo()?;
        let k = g.bar_at(x);
        let bar = self.series().get(self.start + k)?;
        let price = [bar.open, bar.high, bar.low, bar.close]
            .into_iter()
            .map(|p| (p, (g.y(p) - y).abs()))
            .filter(|(_, d)| *d <= MAGNET_PX)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or_else(|| g.price_at(y), |(p, _)| p);
        Some((self.key_of((self.start + k) as f64), price))
    }

    /// The mouse relative to the chart's top-left corner.
    fn local(&self, p: gpui_kit::Point<Pixels>) -> (f32, f32) {
        let b = self.bounds.get();
        (
            f32::from(p.x) - f32::from(b.origin.x),
            f32::from(p.y) - f32::from(b.origin.y),
        )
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
        (self.start, self.end) = zoom_window(
            self.start,
            self.end,
            self.series().len(),
            dy,
            self.across(ev.position.x),
        );
        cx.notify();
    }

    fn mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.local(ev.position);
        self.hover = Some(at);
        if let Some(d) = self.drawing {
            if ev.dragging()
                && let Some(p) = self.point_at(at)
            {
                self.drawing = Some(Drawn { b: p, ..d });
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some((x0, s0, e0)) = self.drag {
            if !ev.dragging() {
                self.drag = None;
            } else {
                cx.stop_propagation();
                let w = f32::from(self.bounds.get().size.width).max(1.0);
                (self.start, self.end) = pan_window(
                    s0,
                    e0,
                    self.series().len(),
                    (f32::from(ev.position.x) - x0) / w,
                );
            }
        }
        cx.notify();
    }

    fn mouse_down(&mut self, ev: &MouseDownEvent) {
        if self.draw {
            let intraday = self.intraday.is_some();
            self.drawing = self.point_at(self.local(ev.position)).map(|p| Drawn {
                intraday,
                a: p,
                b: p,
            });
        } else {
            self.drag = Some((f32::from(ev.position.x), self.start, self.end));
        }
    }

    fn mouse_up(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        if let Some(d) = self.drawing.take()
            && d.a != d.b
        {
            self.lines.push(d);
        }
        cx.notify();
    }

    /// The + / − buttons: zoom around the latest bar.
    fn step(&mut self, dy: f32, cx: &mut Context<Self>) {
        (self.start, self.end) = zoom_window(self.start, self.end, self.series().len(), dy, 1.0);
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
        use gpui_kit::prelude::FluentBuilder as _;
        use gpui_kit::{ContentMask, fill, point};
        let t = cx.theme();
        let (muted, fg, bg) = (t.muted_foreground, t.foreground, t.background);
        let pal = crate::tokens::palette(cx);
        if self.bars.is_empty() {
            return v_flex().child(div().text_color(muted).child("No prices."));
        }
        let style: &'static str = match self.style {
            Some(s) => s,
            None => {
                let saved = cx
                    .try_global::<crate::settings::Prefs>()
                    .map(|p| p.chart_style.clone());
                STYLES
                    .iter()
                    .find(|(k, _)| Some(*k) == saved.as_deref())
                    .map_or("candles", |(k, _)| k)
            }
        };
        if self.layers.is_none() {
            // Screenshots name theirs: GM_DESKTOP_LAYERS=avg50,avg200,volume.
            let saved = match std::env::var("GM_DESKTOP_LAYERS") {
                Ok(l) => l.split(',').map(String::from).collect(),
                Err(_) => cx
                    .try_global::<crate::settings::Prefs>()
                    .map(|p| p.chart_layers.clone())
                    .unwrap_or_default(),
            };
            self.layers = Some(
                LAYERS
                    .iter()
                    .filter(|(k, _)| saved.iter().any(|s| s == k))
                    .map(|(k, _)| *k)
                    .collect(),
            );
        }
        let intraday = self.intraday.is_some();
        let unit = if intraday { "bars" } else { "sessions" };
        let all = self.series().to_vec();
        let shown = all[self.start..self.end].to_vec();
        let n = shown.len();
        let drawn_bars = if style == "heikin" {
            heikin_ashi(&shown)
        } else {
            shown.clone()
        };
        let last = shown[n - 1].clone();
        let geo = self.geo();
        // Drawn over the prices (daily bars only for the averages and the comparison).
        let mut over: Vec<Overlay> = Vec::new();
        let closes: Vec<f64> = all.iter().map(|b| b.close).collect();
        let (from, to) = (self.start, self.end);
        // A series over every bar, cut to the bars on show (NaN where it has no value yet).
        let window = |v: &[f64]| -> Vec<(f64, f64)> {
            (from..to)
                .filter(|&i| v[i].is_finite())
                .map(|i| ((i - from) as f64, v[i]))
                .collect()
        };
        {
            // Colours from `tokens::series` past the first five (one family of blues). On
            // intraday bars the same tools average that many bars (0.26).
            let ema = self.has("ema");
            let unit = if intraday { "bar" } else { "day" };
            let kind = if ema {
                "exponential average"
            } else {
                "average"
            };
            for (k, days, ix) in AVERAGES {
                if self.has(k) {
                    let v = if ema {
                        gm_domain::indicators::ema_series(&closes, days)
                    } else {
                        gm_domain::indicators::sma_series(&closes, days)
                    };
                    over.push((
                        window(&v),
                        crate::tokens::series(ix, cx),
                        format!("{days}-{unit} {kind}"),
                    ));
                }
            }
            if let (false, Some((sym, other))) = (intraday, &self.versus) {
                over.push((
                    versus(&shown, other),
                    crate::tokens::series(0, cx),
                    format!("{sym}, from the same start"),
                ));
            }
        }
        if self.has("bollinger") {
            let [_, up, lo] = gm_domain::indicators::bollinger_series(
                &closes,
                gm_domain::indicators::BOLLINGER_DAYS,
                gm_domain::indicators::BOLLINGER_K,
            );
            over.push((
                window(&up),
                pal.mid,
                "Bollinger bands: the 20-bar average, two usual swings above and below".into(),
            ));
            over.push((window(&lo), pal.mid, String::new()));
        }
        if let (true, Some(i)) = (self.has("vwap"), &self.intraday) {
            let (h, l): (Vec<f64>, Vec<f64>) = all.iter().map(|b| (b.high, b.low)).unzip();
            let vol: Vec<f64> = all.iter().map(|b| b.volume).collect();
            let day: Vec<i64> = i.starts.iter().map(|t| (t + 330 * 60) / 86_400).collect();
            if vol.iter().any(|v| *v > 0.0) {
                let v = gm_domain::indicators::vwap_series(&h, &l, &closes, &vol, &day);
                over.push((
                    window(&v),
                    crate::tokens::series(8, cx),
                    "VWAP (the day's average price by volume)".into(),
                ));
            }
        }
        // Flat lines across the plot: (price, colour, label).
        let mut levels: Vec<(f64, gpui_kit::Hsla, String)> = Vec::new();
        if self.has("levels") {
            let (support, resistance) = support_resistance(&all, last.close);
            levels.extend(
                support
                    .into_iter()
                    .map(|p| (p, pal.up, format!("Support {}", fmt::price(p)))),
            );
            levels.extend(
                resistance
                    .into_iter()
                    .map(|p| (p, pal.down, format!("Resistance {}", fmt::price(p)))),
            );
        }
        // Daily bars, whatever is on show: the session before the latest, and the last year.
        let daily = &self.bars;
        if let (true, Some(y)) = (
            self.has("prev"),
            daily.len().checked_sub(2).map(|k| &daily[k]),
        ) {
            levels.push((
                y.high,
                pal.mid,
                format!("Yesterday's high {}", fmt::price(y.high)),
            ));
            levels.push((
                y.low,
                pal.mid,
                format!("Yesterday's low {}", fmt::price(y.low)),
            ));
            levels.push((
                y.close,
                pal.mid,
                format!("Yesterday's close {}", fmt::price(y.close)),
            ));
        }
        if self.has("year") && !daily.is_empty() {
            let year = &daily[daily.len().saturating_sub(YEAR_BARS)..];
            let hi = year
                .iter()
                .map(|b| b.high)
                .fold(f64::NEG_INFINITY, f64::max);
            let lo = year.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
            levels.push((hi, pal.up, format!("52-week high {}", fmt::price(hi))));
            levels.push((lo, pal.down, format!("52-week low {}", fmt::price(lo))));
        }
        levels.extend(self.marks.iter().cloned());
        // Only the levels inside the prices on show are drawn.
        if let Some(g) = geo {
            levels.retain(|(p, _, _)| *p > g.lo && *p < g.hi);
        }
        // Consolidation boxes on the bars on show, and what the latest says.
        let boxes: Vec<gm_domain::indicators::Consolidation> = if self.has("boxes") {
            let (h, l): (Vec<f64>, Vec<f64>) = all.iter().map(|b| (b.high, b.low)).unzip();
            gm_domain::indicators::consolidations(&h, &l, &closes)
                .into_iter()
                .filter(|b| b.end >= from && b.start < to)
                .collect()
        } else {
            Vec::new()
        };
        let box_note = if self.has("boxes") {
            Some(match boxes.last() {
                Some(b) => box_words(b, all.len() - 1, last.close),
                None => "No consolidation on show: no stretch of 5 or more bars stayed within 1.5 times the usual daily range.".into(),
            })
        } else {
            None
        };
        let volumes: Vec<f64> = if self.has("volume") {
            shown.iter().map(|b| b.volume).collect()
        } else {
            Vec::new()
        };
        let legend = h_flex().gap_3().flex_wrap().text_xs().children(
            over.iter()
                .filter(|o| !o.2.is_empty())
                .map(|(_, c, label)| {
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .w(crate::tokens::SWATCH)
                                .h(crate::tokens::LINE_BOLD)
                                .bg(*c),
                        )
                        .child(label.clone())
                }),
        );
        let painted_over = over.clone();
        let painted_levels = levels.clone();
        let painted_boxes: Vec<(f64, f64, f64, f64)> = boxes
            .iter()
            .map(|b| {
                (
                    b.start.max(from) as f64 - from as f64,
                    (b.end.min(to - 1) - from) as f64,
                    b.low,
                    b.high,
                )
            })
            .collect();
        // The mouse, snapped to its bar.
        let hovered = self.hover.zip(geo).and_then(|((x, y), g)| {
            (x >= 0.0 && x <= g.w && y >= 0.0 && y <= g.h).then(|| (g.bar_at(x), y))
        });
        let readout = match hovered {
            Some((k, _)) => {
                let b = &shown[k];
                let prev = (self.start + k)
                    .checked_sub(1)
                    .and_then(|i| all.get(i))
                    .map(|p| p.close);
                format!(
                    "{} · Open {} · High {} · Low {} · Close {}{} · from then to the latest: {}",
                    b.date,
                    fmt::price(b.open),
                    fmt::price(b.high),
                    fmt::price(b.low),
                    fmt::price(b.close),
                    prev.map_or(String::new(), |p| format!(
                        " ({} that {})",
                        fmt::pct(b.close / p - 1.0),
                        if intraday { "bar" } else { "day" }
                    )),
                    fmt::pct(last.close / b.close - 1.0)
                )
            }
            None => format!(
                "{} to {} · {n} {unit} · {}",
                shown[0].date,
                last.date,
                fmt::pct(last.close / shown[0].close - 1.0)
            ),
        };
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
        let style_row = h_flex()
            .flex_wrap()
            .gap_1()
            .children(STYLES.map(|(key, label)| {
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
            }))
            .child(div().w(crate::tokens::GAP))
            .child({
                let on = self.layers.as_ref().map_or(0, Vec::len);
                Button::new("chart-tools")
                    .label(if on == 0 {
                        "Chart tools".to_string()
                    } else {
                        format!("Chart tools ({on} on)")
                    })
                    .ghost()
                    .compact()
                    .selected(self.tools_open)
                    .on_click(cx.listener(|c, _, _, cx| {
                        c.tools_open = !c.tools_open;
                        cx.notify();
                    }))
            })
            .when_some(self.versus.as_ref(), |r, (sym, _)| {
                r.child(
                    Button::new("versus-clear")
                        .label(format!("Stop comparing {sym}"))
                        .ghost()
                        .compact()
                        .on_click(cx.listener(|c, _, _, cx| c.set_versus(None, cx))),
                )
            })
            .child(div().w(crate::tokens::GAP))
            .child(
                Button::new("draw-line")
                    .label("Draw a line")
                    .ghost()
                    .compact()
                    .selected(self.draw)
                    .on_click(cx.listener(|c, _, _, cx| {
                        c.draw = !c.draw;
                        cx.notify();
                    })),
            )
            .when(!self.lines.is_empty(), |r| {
                r.child(
                    Button::new("clear-lines")
                        .label("Clear lines")
                        .ghost()
                        .compact()
                        .on_click(cx.listener(|c, _, _, cx| {
                            c.lines.clear();
                            cx.notify();
                        })),
                )
            });
        // Drawn lines on this kind of bars, as (window position, price) pairs, with their words.
        let lines: Vec<Segment> = self
            .lines
            .iter()
            .chain(self.drawing.iter())
            .filter(|l| l.intraday == intraday)
            .map(|l| {
                let (pa, pb) = (self.pos_of(l.a.0), self.pos_of(l.b.0));
                let (s, e) = if pa <= pb { (l.a, l.b) } else { (l.b, l.a) };
                let span = (pa - pb).abs().round() as usize;
                let words = format!("{} in {span} {unit}", fmt::pct(e.1 / s.1 - 1.0));
                (
                    (pa - self.start as f64, l.a.1),
                    (pb - self.start as f64, l.b.1),
                    words,
                )
            })
            .collect();
        let bounds = Rc::clone(&self.bounds);
        let painted_lines = lines.clone();
        let chart = canvas(
            move |b, window, _| {
                // The labels are placed from the size at the last frame: draw again once known.
                if bounds.get() != b {
                    bounds.set(b);
                    window.refresh();
                }
            },
            move |b, _, window, _| {
                let Some(g) = geo else { return };
                let (bw, bh) = (
                    f32::from(b.size.width).max(1.0),
                    f32::from(b.size.height).max(1.0),
                );
                let at = |x: f32, y: f32| {
                    point(
                        b.origin.x + b.size.width * (x / bw),
                        b.origin.y + b.size.height * (y / bh),
                    )
                };
                let frac = |x: f32, y: f32| (x / bw, y / bh);
                let hline = |y: f32, color, window: &mut Window| {
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            at(0.0, y),
                            at(g.w, y) + point(crate::tokens::ZERO, crate::tokens::LINE_THIN),
                        ),
                        color,
                    ))
                };
                // Price lines.
                let step = nice_step(g.hi - g.lo, PRICE_LINES);
                let mut p = (g.lo / step).ceil() * step;
                while p < g.hi {
                    hline(g.y(p), pal.track, window);
                    p += step;
                }
                let plot = Bounds::from_corners(at(0.0, 0.0), at(g.w, g.h));
                window.with_content_mask(Some(ContentMask { bounds: plot }), |window| {
                    let slot = g.w / n as f32;
                    // Volume first, so the prices sit over it.
                    let most = volumes.iter().copied().fold(0.0, f64::max);
                    if most > 0.0 {
                        for (i, v) in volumes.iter().enumerate() {
                            let x = g.x(i as f64);
                            let half = (slot * CANDLE_BODY / 2.0).max(0.5);
                            let top = g.h - (v / most) as f32 * g.h * VOLUME_SHARE;
                            window.paint_quad(fill(
                                Bounds::from_corners(at(x - half, top), at(x + half, g.h)),
                                pal.track,
                            ));
                        }
                    }
                    match style {
                        "line" | "area" => {
                            let pts: Vec<(f32, f32)> = drawn_bars
                                .iter()
                                .enumerate()
                                .map(|(i, x)| frac(g.x(i as f64), g.y(x.close)))
                                .collect();
                            if style == "area" {
                                let floor: Vec<(f32, f32)> =
                                    pts.iter().map(|(x, _)| (*x, g.h / bh)).collect();
                                crate::futures::paint_band(b, &pts, &floor, pal.fan_inner, window);
                            }
                            crate::futures::paint_line(
                                b,
                                &pts,
                                crate::tokens::LINE_BOLD,
                                pal.zero,
                                window,
                            );
                        }
                        _ => {
                            let body = if style == "bars" {
                                BAR_BODY
                            } else {
                                CANDLE_BODY
                            };
                            for (i, x) in drawn_bars.iter().enumerate() {
                                let cx_ = g.x(i as f64);
                                let color = if x.close >= x.open { pal.up } else { pal.down };
                                let half = (slot * body / 2.0).max(0.5);
                                let thin = f32::from(crate::tokens::LINE_THIN) / 2.0;
                                window.paint_quad(fill(
                                    Bounds::from_corners(
                                        at(cx_ - thin, g.y(x.high)),
                                        at(cx_ + thin, g.y(x.low).max(g.y(x.high) + 1.0)),
                                    ),
                                    color,
                                ));
                                if style == "bars" {
                                    // Open to the left, close to the right.
                                    let tick = (slot * 0.4).max(1.0);
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            at(cx_ - tick, g.y(x.open)),
                                            at(cx_, g.y(x.open) + 1.0),
                                        ),
                                        color,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            at(cx_, g.y(x.close)),
                                            at(cx_ + tick, g.y(x.close) + 1.0),
                                        ),
                                        color,
                                    ));
                                } else {
                                    let (top, bottom) =
                                        (g.y(x.open.max(x.close)), g.y(x.open.min(x.close)));
                                    window.paint_quad(fill(
                                        Bounds::from_corners(
                                            at(cx_ - half, top),
                                            at(cx_ + half, bottom.max(top + 1.0)),
                                        ),
                                        color,
                                    ));
                                }
                            }
                        }
                    }
                    for (pts, color, _) in &painted_over {
                        if pts.len() >= 2 {
                            let f: Vec<(f32, f32)> =
                                pts.iter().map(|(i, p)| frac(g.x(*i), g.y(*p))).collect();
                            crate::futures::paint_line(
                                b,
                                &f,
                                crate::tokens::LINE_BOLD,
                                *color,
                                window,
                            );
                        }
                    }
                    // Consolidation boxes, behind the latest price.
                    for (s, e, lo, hi) in &painted_boxes {
                        let half = slot / 2.0;
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                at(g.x(*s) - half, g.y(*hi)),
                                at(g.x(*e) + half, g.y(*lo)),
                            ),
                            pal.fan_inner,
                        ));
                    }
                    for (p, c, _) in &painted_levels {
                        hline(g.y(*p), *c, window);
                    }
                    // The latest price, across the whole plot.
                    hline(g.y(last.close), pal.mid, window);
                    // Lines drawn by hand.
                    for ((ia, pa), (ib, pb), _) in &painted_lines {
                        let pts = [frac(g.x(*ia), g.y(*pa)), frac(g.x(*ib), g.y(*pb))];
                        crate::futures::paint_line(b, &pts, crate::tokens::LINE_BOLD, fg, window);
                    }
                    // The crosshair: on the bar under the mouse, and level with the mouse.
                    if let Some((k, y)) = hovered {
                        let x = g.x(k as f64);
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                at(x, 0.0),
                                at(x, g.h) + point(crate::tokens::LINE_THIN, crate::tokens::ZERO),
                            ),
                            pal.mid,
                        ));
                        hline(y, pal.mid, window);
                        let c = g.y(drawn_bars[k].close);
                        let r = f32::from(crate::tokens::DOT) / 2.0;
                        window.paint_quad(
                            fill(Bounds::from_corners(at(x - r, c - r), at(x + r, c + r)), fg)
                                .corner_radii(crate::tokens::DOT),
                        );
                    }
                });
            },
        )
        .absolute()
        .size_full();
        // Labels around the plot, placed from the same geometry.
        let tag = |y: f32, text: String, fill_: gpui_kit::Hsla, ink: gpui_kit::Hsla| {
            div()
                .absolute()
                .right(crate::tokens::ZERO)
                .top(crate::tokens::at(y) - crate::tokens::CHART_TAG_H / 2.0)
                .h(crate::tokens::CHART_TAG_H)
                .w(crate::tokens::CHART_AXIS_W)
                .px_1()
                .rounded_sm()
                .bg(fill_)
                .text_color(ink)
                .text_xs()
                .child(text)
        };
        let mut labels: Vec<AnyElement> = Vec::new();
        if let Some(g) = geo {
            let step = nice_step(g.hi - g.lo, PRICE_LINES);
            let mut p = (g.lo / step).ceil() * step;
            while p < g.hi {
                labels.push(
                    tag(g.y(p), fmt::price(p), crate::tokens::TRANSPARENT, muted)
                        .into_any_element(),
                );
                p += step;
            }
            for j in 0..TIME_LABELS {
                let k = j * (n - 1) / (TIME_LABELS - 1).max(1);
                let left = (g.x(k as f64) - f32::from(crate::tokens::CHART_TIME_W) / 2.0)
                    .clamp(0.0, (g.w - f32::from(crate::tokens::CHART_TIME_W)).max(0.0));
                labels.push(
                    div()
                        .absolute()
                        .left(crate::tokens::at(left))
                        .top(crate::tokens::at(g.h))
                        .w(crate::tokens::CHART_TIME_W)
                        .text_xs()
                        .text_color(muted)
                        .text_center()
                        .child(shown[k].date.clone())
                        .into_any_element(),
                );
            }
            let up = last.close >= shown[0].close;
            let fill_ = if up { pal.up } else { pal.down };
            labels.push(
                tag(
                    g.y(last.close),
                    fmt::price(last.close),
                    fill_,
                    crate::tokens::text_on(fill_, cx),
                )
                .into_any_element(),
            );
            if let Some((_, y)) = hovered {
                labels.push(tag(y, fmt::price(g.price_at(y)), fg, bg).into_any_element());
            }
            // Each level's name at the left of its line; a name that would sit on another's is
            // left off (its line is still drawn).
            let mut placed: Vec<f32> = Vec::new();
            for (p, c, words) in &levels {
                let y = g.y(*p);
                if placed
                    .iter()
                    .any(|q| (q - y).abs() < f32::from(crate::tokens::CHART_TAG_H))
                {
                    continue;
                }
                placed.push(y);
                labels.push(
                    div()
                        .absolute()
                        .left(crate::tokens::ZERO)
                        .top(crate::tokens::at(g.y(*p)) - crate::tokens::CHART_TAG_H)
                        .px_1()
                        .text_xs()
                        .text_color(crate::tokens::ink(*c, cx))
                        .child(words.clone())
                        .into_any_element(),
                );
            }
            for ((ia, pa), (ib, pb), words) in &lines {
                let (x, y) = if ia > ib {
                    (g.x(*ia), g.y(*pa))
                } else {
                    (g.x(*ib), g.y(*pb))
                };
                labels.push(
                    div()
                        .absolute()
                        .left(crate::tokens::at(
                            (x + f32::from(crate::tokens::GAP))
                                .min(g.w - f32::from(crate::tokens::CHART_TIME_W)),
                        ))
                        .top(crate::tokens::at(y) - crate::tokens::CHART_TAG_H)
                        .px_1()
                        .rounded_sm()
                        .bg(fg)
                        .text_color(bg)
                        .text_xs()
                        .child(words.clone())
                        .into_any_element(),
                );
            }
        }
        // The tools, in groups, when opened (0.26).
        let tools = self.tools_open.then(|| {
            v_flex()
                .gap_1()
                .children(TOOL_GROUPS.iter().map(|(group, keys)| {
                    h_flex()
                        .flex_wrap()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .w(crate::tokens::COL_LABEL)
                                .text_xs()
                                .text_color(muted)
                                .child(*group),
                        )
                        .children(
                            keys.iter()
                                .filter_map(|k| LAYERS.iter().find(|(key, _)| key == k))
                                .map(|&(key, label)| {
                                    Button::new(SharedString::from(format!("layer-{key}")))
                                        .label(label)
                                        .ghost()
                                        .compact()
                                        .selected(self.has(key))
                                        .on_click(cx.listener(move |c, _, _, cx| c.toggle(key, cx)))
                                }),
                        )
                }))
        });
        // A tool that can't draw on these bars says so instead of doing nothing.
        let tool_note: Vec<&str> = [
            (
                self.has("vwap") && !intraday,
                "VWAP is today's average price by volume: it draws on 1D to 1M.",
            ),
            (
                self.has("vwap") && intraday && !all.iter().any(|b| b.volume > 0.0),
                "VWAP needs traded volume, which these bars don't carry.",
            ),
            (
                self.versus.is_some() && intraday,
                "Compare with… draws on the daily ranges (3M and longer).",
            ),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, t)| t)
        .collect();
        // Lower panes: RSI and MACD over the same bars (0.24).
        let mut panes: Vec<AnyElement> = Vec::new();
        if let Some(g) = geo {
            let w = g.w;
            let pane = |title: String,
                        lines: Vec<(Vec<(f64, f64)>, gpui_kit::Hsla)>,
                        bars: Vec<(f64, f64)>,
                        lo: f64,
                        hi: f64,
                        marks: Vec<f64>| {
                let span = (hi - lo).max(1e-9);
                let x = move |i: f64| (i as f32 + 0.5) / g.n as f32 * w;
                v_flex()
                    .child(div().text_xs().text_color(muted).child(title))
                    .child(
                        div()
                            .h(crate::tokens::INDICATOR_H)
                            .w_full()
                            .relative()
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |b, _, window, _| {
                                        let (bw, bh) = (
                                            f32::from(b.size.width).max(1.0),
                                            f32::from(b.size.height).max(1.0),
                                        );
                                        let y = |v: f64| ((hi - v) / span) as f32;
                                        for m in &marks {
                                            let top = b.origin.y + b.size.height * y(*m);
                                            window.paint_quad(fill(
                                                Bounds::from_corners(
                                                    point(b.origin.x, top),
                                                    point(
                                                        b.origin.x + b.size.width * (w / bw),
                                                        top + crate::tokens::LINE_THIN,
                                                    ),
                                                ),
                                                pal.track,
                                            ));
                                        }
                                        let zero = y(0.0);
                                        for (i, v) in &bars {
                                            let (a, c) = (zero.min(y(*v)), zero.max(y(*v)));
                                            let cx_ = x(*i) / bw;
                                            let half = 0.35 * w / g.n as f32 / bw;
                                            window.paint_quad(fill(
                                                Bounds::from_corners(
                                                    point(
                                                        b.origin.x + b.size.width * (cx_ - half),
                                                        b.origin.y + b.size.height * a,
                                                    ),
                                                    point(
                                                        b.origin.x + b.size.width * (cx_ + half),
                                                        b.origin.y
                                                            + b.size.height * c.max(a + 1.0 / bh),
                                                    ),
                                                ),
                                                if *v >= 0.0 {
                                                    pal.up_soft
                                                } else {
                                                    pal.down_soft
                                                },
                                            ));
                                        }
                                        for (pts, c) in &lines {
                                            let f: Vec<(f32, f32)> = pts
                                                .iter()
                                                .map(|(i, v)| (x(*i) / bw, y(*v)))
                                                .collect();
                                            crate::futures::paint_line(
                                                b,
                                                &f,
                                                crate::tokens::LINE_BOLD,
                                                *c,
                                                window,
                                            );
                                        }
                                    },
                                )
                                .size_full(),
                            ),
                    )
                    .into_any_element()
            };
            if self.has("rsi") {
                let r =
                    gm_domain::indicators::rsi_series(&closes, gm_domain::indicators::RSI_PERIOD);
                let now = r.last().copied().filter(|v| v.is_finite());
                panes.push(pane(
                    format!(
                        "RSI (14 bars): {} · over 70 is often called overbought and under 30 oversold; not a tested signal here",
                        now.map_or("not enough bars".into(), |v| format!("{v:.0}"))
                    ),
                    vec![(window(&r), crate::tokens::series(6, cx))],
                    Vec::new(),
                    0.0,
                    100.0,
                    vec![30.0, 50.0, 70.0],
                ));
            }
            if self.has("macd") {
                let [line, sig, hist] = gm_domain::indicators::macd_series(
                    &closes,
                    gm_domain::indicators::MACD_FAST,
                    gm_domain::indicators::MACD_SLOW,
                    gm_domain::indicators::MACD_SIGNAL,
                );
                let (l, s, h) = (window(&line), window(&sig), window(&hist));
                let m = l
                    .iter()
                    .chain(&s)
                    .chain(&h)
                    .map(|p| p.1.abs())
                    .fold(1e-9, f64::max);
                let now = match (line.last(), sig.last()) {
                    (Some(a), Some(b)) if a.is_finite() && b.is_finite() => format!(
                        "{} its signal line by {}",
                        if a >= b { "above" } else { "below" },
                        fmt::price((a - b).abs())
                    ),
                    _ => "not enough bars".into(),
                };
                panes.push(pane(
                    format!("MACD (12, 26, 9): {now} · bars are the gap; not a tested signal here"),
                    vec![
                        (l, crate::tokens::series(5, cx)),
                        (s, crate::tokens::series(8, cx)),
                    ],
                    h,
                    -m,
                    m,
                    vec![0.0],
                ));
            }
        }
        let hint = if self.draw {
            "Drag on the chart to draw a line: it shows the % move, and its ends stick to the nearest open, high, low or close."
        } else if style == "heikin" {
            "Heikin-Ashi: smoothed prices, not trades · hover to read a bar · drag to move · Ctrl/⌘ + scroll to zoom"
        } else {
            "Hover to read any bar · drag to move · Ctrl/⌘ + scroll or pinch to zoom · double-click for all"
        };
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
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
                    .items_center()
                    .text_xs()
                    .flex_wrap()
                    .child(style_row),
            )
            .children(tools)
            .children(
                tool_note
                    .into_iter()
                    .map(|t| div().text_xs().text_color(muted).child(t)),
            )
            .child(legend)
            // One line each, kept the same height whatever they say, so nothing moves.
            .child(
                div()
                    .h(crate::tokens::STATUS_H)
                    .w_full()
                    .truncate()
                    .text_xs()
                    .text_color(muted)
                    .child(hint),
            )
            .child(
                div()
                    .id("price-readout")
                    .test_support()
                    .h(crate::tokens::STATUS_2_H)
                    .overflow_hidden()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(readout),
            )
            .child(
                div()
                    .id("price-chart")
                    .test_support()
                    .relative()
                    .h(crate::tokens::PRICE_CHART_H)
                    .w_full()
                    .when(self.draw, |d| d.cursor_crosshair())
                    .when(!self.draw, |d| d.cursor_grab())
                    .child(chart)
                    .children(labels)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.zoom(ev, cx)))
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        cx.stop_propagation();
                        let f = this.across(ev.position.x);
                        let len = this.series().len();
                        (this.start, this.end) =
                            zoom_window(this.start, this.end, len, pinch_out_by(ev), f);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, _| this.mouse_down(ev)),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &gpui_kit::MouseUpEvent, _, cx| this.mouse_up(cx)),
                    )
                    .on_mouse_move(
                        cx.listener(|this, ev: &MouseMoveEvent, _, cx| this.mouse_move(ev, cx)),
                    )
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !hovered {
                            this.hover = None;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                        this.drag = None;
                        if ev.click_count() >= 2 && !this.draw {
                            this.show_all(cx);
                        }
                    })),
            )
            .children(box_note.map(|n| {
                div()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(n)
            }))
            .children(panes)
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
            volume: 0.0,
            date: date.into(),
            open: o,
            high: h,
            low: l,
            close: c,
        }
    }

    /// The averages are the plain mean of the last N closes; "Compare with" starts from the same
    /// price; the log scale maps equal % moves to equal heights and reads prices back.
    #[test]
    fn averages_comparison_and_log_scale() {
        let all: Vec<Bar> = (0..10)
            .map(|i| bar(&format!("d{i}"), 1.0, 1.0, 1.0, (i + 1) as f64))
            .collect();
        // Support and resistance: the nearest swing low under the price and high over it.
        let zig: Vec<Bar> = [
            5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0,
        ]
        .iter()
        .chain(&[8.0, 7.0, 6.0, 5.0, 6.0, 7.0])
        .enumerate()
        .map(|(i, c)| bar(&format!("z{i}"), *c, *c, *c, *c))
        .collect();
        let (support, resistance) = support_resistance(&zig, 7.5);
        assert_eq!((support, resistance), (vec![4.0], vec![9.0, 10.0]));
        let b = gm_domain::indicators::Consolidation {
            start: 3,
            end: 9,
            low: 98.2,
            high: 101.4,
        };
        assert_eq!(
            box_words(&b, 9, 100.0),
            "Tight for 7 bars between ₹98.20 and ₹101.40: a close above ₹101.40 breaks out"
        );
        assert!(box_words(&b, 12, 103.0).ends_with("it has broken out above it"));
        let other: std::collections::HashMap<String, f64> =
            [("d2".to_string(), 50.0), ("d3".to_string(), 100.0)].into();
        // Starts at d2's close (3), then doubles with the other.
        assert_eq!(versus(&all, &other), vec![(2.0, 3.0), (3.0, 6.0)]);
        let g = Geo {
            w: 100.0,
            h: 100.0,
            n: 10,
            lo: 10.0,
            hi: 1000.0,
            log: true,
        };
        assert!(
            (g.y(100.0) - 50.0).abs() < 1e-3,
            "100 sits halfway between 10 and 1000"
        );
        assert!(
            (g.price_at(g.y(250.0)) - 250.0).abs() < 1e-3,
            "f32 pixels: well under a paisa"
        );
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
        let points: Vec<crate::api::Minute> = (0..4)
            .flat_map(|d| {
                (0..2).map(move |k| {
                    (
                        day0 - (3 - d) * 86_400 + k * 300,
                        100.0,
                        101.0,
                        99.0,
                        100.5,
                        0.0,
                    )
                })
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
            (open, 100.0, 101.0, 99.5, 100.5, 0.0),
            (open + 4 * 3600, 100.5, 103.0, 100.0, 102.0, 0.0),
            (open + 6 * 3600, 102.0, 102.5, 98.0, 99.0, 0.0),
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
                c.set_intraday(
                    "1d",
                    &[(1_796_010_300, 100.0, 100.0, 100.0, 100.0, 0.0)],
                    cx,
                );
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
                c.set_intraday(
                    "1d",
                    &[(1_796_010_300, 100.0, 100.0, 100.0, 100.0, 0.0)],
                    cx,
                );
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
            // The tools are folded until asked for (0.26).
            assert!(!chart.read(cx).tools_open);
            window.click("chart-tools", cx);
            window.render_frame(cx);
            // Every layer turns on, draws, and turns off again (0.23).
            for (key, _) in LAYERS {
                window.click(SharedString::from(format!("layer-{key}")), cx);
                window.render_frame(cx);
                assert!(chart.read(cx).has(key), "{key} on");
                assert!(window.find("price-chart").visible(), "{key} draws");
            }
            for (key, _) in LAYERS {
                window.click(SharedString::from(format!("layer-{key}")), cx);
                assert!(!chart.read(cx).has(key), "{key} off");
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
                volume: 0.0,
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
    fn price_lines_fall_on_round_numbers() {
        assert_eq!(nice_step(100.0, 5.0), 20.0);
        assert_eq!(nice_step(7.0, 5.0), 1.0);
        assert_eq!(nice_step(0.9, 5.0), 0.2);
    }

    #[gpui_kit::test]
    async fn the_crosshair_snaps_to_bars_and_drawn_ends_stick_to_prices(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{AppContext as _, Bounds, point, size};
        cx.update(gpui_kit::init);
        let chart = cx.update(|cx| cx.new(|_| PriceChart::new()));
        cx.update(|cx| {
            chart.update(cx, |c, cx| {
                // Ten bars rising by 1; the plot is 1000 px wide (plus the axis), 400 tall.
                let bars = (0..10)
                    .map(|i| {
                        bar(
                            &format!("d{i}"),
                            100.0 + i as f64,
                            101.0 + i as f64,
                            99.0 + i as f64,
                            100.5 + i as f64,
                        )
                    })
                    .collect();
                c.set(bars, 10, cx);
                c.bounds.set(Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(
                        px(1000.) + crate::tokens::CHART_AXIS_W,
                        px(400.) + crate::tokens::CHART_AXIS_H,
                    ),
                });
                let g = c.geo().unwrap();
                // Each bar has a 100 px slot: x = 260 is nearest bar 2.
                assert_eq!(g.bar_at(260.0), 2);
                assert_eq!(g.bar_at(5000.0), 9, "never past the last bar");
                // Near bar 2's close (102.5) a drawn end sticks to it; far away it doesn't.
                let (where_, price) = c.point_at((250.0, g.y(102.5) + 3.0)).unwrap();
                assert_eq!((where_, price), (2.0, 102.5));
                let (_, free) = c.point_at((250.0, g.y(108.0))).unwrap();
                assert!((free - 108.0).abs() < 0.01, "{free}");
                // A drag that ends where it began draws nothing; a real one stays.
                c.drawing = Some(Drawn {
                    intraday: false,
                    a: (2.0, 102.5),
                    b: (2.0, 102.5),
                });
                c.mouse_up(cx);
                assert!(c.lines.is_empty());
                c.drawing = Some(Drawn {
                    intraday: false,
                    a: (2.0, 102.5),
                    b: (7.0, 107.5),
                });
                c.mouse_up(cx);
                assert_eq!(c.lines.len(), 1);
                // Another instrument's bars clear the lines.
                c.set(vec![bar("x", 5.0, 5.0, 5.0, 5.0)], 10, cx);
                assert!(c.lines.is_empty());
            });
        });
    }

    #[gpui_kit::test]
    async fn intraday_lines_are_kept_by_time_and_short_ranges_zoom(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::init);
        let chart = cx.update(|cx| cx.new(|_| PriceChart::new()));
        cx.update(|cx| {
            chart.update(cx, |c, cx| {
                c.set(vec![bar("2026-11-27", 1.0, 1.0, 1.0, 1.0)], 250, cx);
                let t0 = 1_796_010_300;
                let pts: Vec<_> = (0..100)
                    .map(|i| (t0 + 60 * i, 100.0, 100.0, 100.0, 100.0, 0.0))
                    .collect();
                c.set_intraday("1d", &pts, cx);
                assert_eq!((c.start, c.end), (0, 100), "a new range shows all its bars");
                // Bar 10 and a half is 10.5 minutes in, and back.
                assert_eq!(c.key_of(10.5), (t0 + 630) as f64);
                assert_eq!(c.pos_of((t0 + 630) as f64), 10.5);
                // The short ranges zoom too.
                c.step(-ZOOM_STEP, cx);
                assert!(
                    c.end - c.start < 100 && c.end == 100,
                    "{}..{}",
                    c.start,
                    c.end
                );
                // A new minute while following the latest bar keeps following it.
                c.live(101.0, t0 + 60 * 100 + 5, cx);
                assert_eq!(c.end, 101);
            });
        });
    }

    #[test]
    fn dragging_right_goes_back_in_time_and_stops_at_the_ends() {
        assert_eq!(pan_window(2250, 2500, 2500, 0.4), (2150, 2400));
        assert_eq!(pan_window(100, 350, 2500, 1.0), (0, 250));
        assert_eq!(pan_window(2250, 2500, 2500, -1.0), (2250, 2500));
    }
}
