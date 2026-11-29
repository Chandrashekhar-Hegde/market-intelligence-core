//! A price chart you can work with: scroll (or pinch) to zoom around the mouse, drag to move
//! through time, double-click to see everything, hover for the day's open/high/low/close.
use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{ActiveTheme, chart::CandlestickChart, h_flex, v_flex};
use gpui_kit::{
    Bounds, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, PinchEvent, Pixels, Render, ScrollEvent,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, canvas, div,
};

use crate::{api::Bar, fmt};

/// Never zoom in closer than this many sessions: below it a candle chart says nothing.
const MIN_BARS: usize = 20;
/// One press of + or −: the same as this many pixels of wheel (about a third wider or narrower).
pub(crate) const ZOOM_STEP: f32 = 100.0;
/// The range buttons: about a year, five and ten of trading sessions.
const RANGES: [(&str, usize); 3] = [("1Y", 250), ("5Y", 1250), ("10Y", 2500)];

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
}

impl PriceChart {
    pub fn new() -> Self {
        Self {
            bars: Vec::new(),
            start: 0,
            end: 0,
            bounds: Rc::default(),
            drag: None,
        }
    }

    /// New bars, showing the last `sessions` of them.
    pub fn set(&mut self, bars: Vec<Bar>, sessions: usize, cx: &mut Context<Self>) {
        self.end = bars.len();
        self.start = self.end.saturating_sub(sessions);
        self.bars = bars;
        cx.notify();
    }

    /// Show the last `sessions` (a range tab).
    pub fn show_last(&mut self, sessions: usize, cx: &mut Context<Self>) {
        self.end = self.bars.len();
        self.start = self.end.saturating_sub(sessions);
        cx.notify();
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
        if !ev.dragging() {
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
        (self.start, self.end) = zoom_window(self.start, self.end, self.bars.len(), dy, 1.0);
        cx.notify();
    }

    fn show_all(&mut self, cx: &mut Context<Self>) {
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
        let muted = cx.theme().muted_foreground;
        let pal = crate::tokens::palette(cx);
        if self.bars.is_empty() {
            return v_flex().child(div().text_color(muted).child("No prices."));
        }
        let shown = self.bars[self.start..self.end].to_vec();
        let (first, last) = (shown[0].date.clone(), shown[shown.len() - 1].date.clone());
        let change = shown[shown.len() - 1].close / shown[0].close - 1.0;
        let n = shown.len();
        let bounds = Rc::clone(&self.bounds);
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(format!(
                        "{first} to {last} · {n} sessions · {}",
                        fmt::pct(change)
                    ))
                    .child(div().flex_1())
                    // The ranges sit next to the chart they change.
                    .children(RANGES.map(|(label, sessions)| {
                        use gpui_kit::component::Selectable as _;
                        use gpui_kit::component::button::{Button, ButtonVariants as _};
                        let shown = self.end - self.start;
                        Button::new(label)
                            .label(label)
                            .ghost()
                            .compact()
                            .selected(
                                shown == sessions.min(self.bars.len())
                                    && self.end == self.bars.len(),
                            )
                            .on_click(cx.listener(move |c, _, _, cx| c.show_last(sessions, cx)))
                    }))
                    .child(zoom_buttons(
                        "price-zoom",
                        cx,
                        |c, cx| c.step(-ZOOM_STEP, cx),
                        |c, cx| c.step(ZOOM_STEP, cx),
                        |c, cx| c.show_all(cx),
                    )),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("Ctrl/⌘ + scroll or pinch to zoom · drag to move · hover for the day"),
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
                    .child(
                        CandlestickChart::new(shown)
                            .x(|b| b.date.clone())
                            .open(|b| b.open)
                            .high(|b| b.high)
                            .low(|b| b.low)
                            .close(|b| b.close)
                            .bullish(pal.up)
                            .bearish(pal.down)
                            .tick_margin((n / 6).max(1))
                            .appear(false)
                            .tooltip_value(|_, _, v| fmt::price(v).into()),
                    )
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| this.zoom(ev, cx)))
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        cx.stop_propagation();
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
                            this.start = 0;
                            this.end = this.bars.len();
                            cx.notify();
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
