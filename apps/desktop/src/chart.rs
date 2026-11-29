//! A price chart you can work with: scroll (or pinch) to zoom around the mouse, drag to move
//! through time, double-click to see everything, hover for the day's open/high/low/close.
use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{ActiveTheme, chart::CandlestickChart, h_flex, v_flex};
use gpui_kit::{
    Bounds, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, ParentElement as _, Pixels, Render, ScrollEvent,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
};

use crate::{api::Bar, fmt};

/// Never zoom in closer than this many sessions: below it a candle chart says nothing.
const MIN_BARS: usize = 20;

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
        let dy = f32::from(ev.delta.pixel_delta(crate::tokens::SCROLL_LINE).y);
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
        let w = f32::from(self.bounds.get().size.width).max(1.0);
        (self.start, self.end) =
            pan_window(s0, e0, self.bars.len(), (f32::from(ev.position.x) - x0) / w);
        cx.notify();
    }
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
                    .child(format!("{first} to {last} · {n} sessions · {}", fmt::pct(change)))
                    .child(div().text_color(muted).child("Scroll to zoom · drag to move · double-click for everything · hover for the day")),
            )
            .child(
                div()
                    .id("price-chart")
                    .relative()
                    .h(crate::tokens::PRICE_CHART_H)
                    .w_full()
                    .cursor_grab()
                    .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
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
fn zoom_window(start: usize, end: usize, len: usize, dy: f32, f: f32) -> (usize, usize) {
    let n = (end - start).max(1) as f32;
    let new_n = (n * (1.0 + dy * 0.003))
        .clamp(MIN_BARS.min(len) as f32, len as f32)
        .round() as usize;
    let anchor = start as f32 + f * n;
    let s = ((anchor - f * new_n as f32).round().max(0.0) as usize).min(len - new_n);
    (s, s + new_n)
}

/// Move the window by a drag of `frac` of the chart's width (right = back in time).
fn pan_window(s0: usize, e0: usize, len: usize, frac: f32) -> (usize, usize) {
    let n = e0 - s0;
    let shift = (frac * n as f32).round() as i64;
    let s = (s0 as i64 - shift).clamp(0, (len - n) as i64) as usize;
    (s, s + n)
}

#[cfg(test)]
mod tests {
    use super::*;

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
