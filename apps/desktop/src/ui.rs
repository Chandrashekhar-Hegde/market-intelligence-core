//! The UI kit (0.20, #277): the pieces every screen is built from, so the screens look like one
//! app and lead with pictures, not paragraphs. Sizes and colours come from `tokens`.
use gm_domain::analysis::lean::{Action as LeanAction, Vote};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Div, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, canvas, div, point, relative,
};

use crate::tokens;

/// A card: a rounded, bordered panel on the page.
pub fn card(cx: &App) -> Div {
    let t = cx.theme();
    v_flex()
        .gap_2()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(t.border)
        .bg(t.secondary)
}

/// A section heading with the line that says how to read it.
pub fn section(title: impl Into<SharedString>, how: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .gap_0p5()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child(title.into()),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(how.into()),
        )
}

/// Text that opens `url` in the browser (a new tab on the web), so a headline can be read and
/// checked at its source. Plain text when there is no link.
pub fn link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    url: &str,
    cx: &App,
) -> Stateful<Div> {
    let text: SharedString = text.into();
    let d = div().id(id);
    if url.is_empty() {
        return d.child(text);
    }
    let url = url.to_string();
    d.cursor_pointer()
        .text_color(cx.theme().link)
        .hover(|s| s.bg(cx.theme().secondary_hover))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .child(format!("{text} ↗"))
}

/// Why today's news changed the lean, with the story's link: "Changed by today's news: …".
pub fn news_reason(
    id: impl Into<ElementId>,
    driver: &gm_domain::analysis::lean::Driver,
    changed: bool,
    cx: &App,
) -> Stateful<Div> {
    let lead = if changed {
        "Changed by today's news (no track record yet): "
    } else {
        "Today's news: "
    };
    link(
        id,
        format!("{lead}{}", driver.words),
        driver.url.as_deref().unwrap_or_default(),
        cx,
    )
    .text_sm()
}

pub fn lean_label(action: LeanAction, proven: bool) -> &'static str {
    match (action, proven) {
        (LeanAction::BuyNow, true) => "Buy: proven here",
        (LeanAction::Avoid, true) => "Sell: proven here",
        // When to sell is said beside it, never "hold 1 month" alone (0.23): `exit_line`.
        (LeanAction::BuyNow, false) => "Buy now",
        (LeanAction::Wait, _) => "Wait",
        (LeanAction::Avoid, false) => "Don't buy now",
    }
}

/// What decides "Sell now" for one holding (0.26): its price now, today's move, a usual day's
/// move, its 200-day average and the month's closes.
pub struct Held<'a> {
    pub price: Option<f64>,
    pub change: f64,
    pub usual: f64,
    pub avg200: f64,
    pub recent: &'a [f64],
    pub currency: &'a str,
    /// An NSE or BSE share (not a fund): the only kind the Sell now rules were tested on.
    pub nse: bool,
}

impl<'a> Held<'a> {
    /// From a Today row: live price and move, its swings, its lean's 200-day average.
    pub fn of(item: &'a crate::api::TodayItem) -> Self {
        let n = item.spark.len();
        Held {
            price: item.last_price,
            change: item.change_pct.unwrap_or(0.0) / 100.0,
            usual: item.vol_annual.unwrap_or(0.0) / 252f64.sqrt(),
            avg200: item.lean.as_ref().map_or(0.0, |l| l.flip_level),
            recent: &item.spark[n.saturating_sub(gm_domain::analysis::lean::TRAIL_DAYS)..],
            currency: item.currency.as_deref().unwrap_or("INR"),
            nse: (item.symbol.ends_with(".NS") || item.symbol.ends_with(".BO"))
                && item.instrument_type.as_deref() != Some("ETF")
                && !gm_domain::analysis::screen::is_etf(
                    item.symbol.split('.').next().unwrap_or(""),
                    None,
                ),
        }
    }
}

/// "Sell now" for a holding (0.26): urgent after a hard fall under its 200-day average, or
/// 10% under this month's high. Both lagged the average NSE share over the next month
/// (`bin/lean_study`). `(urgent, words)`, or None.
pub fn sell_now_line(h: &Held) -> Option<(bool, String)> {
    use gm_domain::analysis::lean::{SellNow, sell_now};
    // Only where it was tested (principle 1, frozen 10 Dec 2026): NSE and BSE shares, not funds,
    // not other markets.
    if !h.nse {
        return None;
    }
    let why = sell_now(h.price?, h.change, h.usual, h.avg200, h.recent)?;
    let money = |v: f64| match h.currency {
        "INR" | "" => format!("₹{}", crate::fmt::price(v)),
        c => format!("{} {c}", crate::fmt::price(v)),
    };
    Some(match why {
        SellNow::Urgent { change, usual } => (
            true,
            format!(
                "Urgent: sell now if you own it. Down {:.1}% today ({:.1} times a usual day) and under its 200-day average: on NSE, shares that did this lagged the average share by 2.2% over the next month.",
                -change * 100.0,
                -change / usual,
            ),
        ),
        SellNow::BelowHigh { high, .. } => (
            false,
            format!(
                "Sell now if you own it: 10% or more under its highest close this month ({}). On NSE, shares like this lagged the average share by 0.7% over the next month.",
                money(high),
            ),
        ),
    })
}

/// Today's likely close and the chance it closes up (0.26), for an NSE or BSE share while the
/// session is open: "Likely close today ₹1,331–₹1,346 (90%) · 72% chance it closes up". `now`:
/// minutes after midnight IST.
pub fn today_odds(item: &crate::api::TodayItem, now: u32) -> Option<String> {
    use gm_domain::analysis::close_range::{chance_up_today, close_range_today};
    if !(item.symbol.ends_with(".NS") || item.symbol.ends_with(".BO")) || !(555..930).contains(&now)
    {
        return None;
    }
    let (price, sigma) = (item.last_price?, item.sigma_oc?);
    let prev = price / (1.0 + item.change_pct? / 100.0);
    let elapsed = (now - 555) as f64 / 375.0;
    let (lo, hi) = close_range_today(price, sigma, elapsed)?;
    let up = chance_up_today(price, prev, sigma, elapsed)?;
    Some(format!(
        "Likely close today ₹{}–₹{} (90%) · {:.0}% chance it closes up",
        crate::fmt::price(lo),
        crate::fmt::price(hi),
        up * 100.0
    ))
}

/// Minutes after midnight in India now.
pub fn ist_minutes() -> u32 {
    use chrono::Timelike;
    let t = crate::fmt::now() + chrono::Duration::minutes(330);
    t.hour() * 60 + t.minute()
}

/// A solid red badge: "Urgent: sell now" or "Sell now", louder than any lean.
pub fn sell_badge(urgent: bool, cx: &App) -> Div {
    let c = cx.theme().danger;
    div()
        .px_3()
        .py_1()
        .rounded_md()
        .font_weight(FontWeight::BOLD)
        .bg(c)
        .text_color(tokens::text_on(c, cx))
        .child(if urgent {
            "Urgent: sell now"
        } else {
            "Sell now"
        })
}

/// What to do and when to sell, in one line (0.23): a lean never says "buy" without its exit.
pub fn exit_line(action: LeanAction, exit: &crate::api::Exit, currency: &str) -> String {
    let below = match currency {
        "INR" | "" => format!("₹{}", crate::fmt::price(exit.stop)),
        c => format!("{} {c}", crate::fmt::price(exit.stop)),
    };
    match action {
        LeanAction::BuyNow => match exit.sell_by {
            Some(d) => format!(
                "Sell by {}, or sooner if it closes below {below}",
                d.format("%-d %b")
            ),
            None => format!("Sell within a month, or sooner if it closes below {below}"),
        },
        LeanAction::Wait => format!("If you own it: keep it; sell if it closes below {below}"),
        LeanAction::Avoid => "If you own it: sell or trim. Don't add to it now".to_string(),
    }
}

/// The same in a few words, for a table cell: "Sell by 6 Jan or below ₹2,444.10".
pub fn exit_short(action: LeanAction, exit: &crate::api::Exit) -> String {
    let below = crate::fmt::price(exit.stop);
    match (action, exit.sell_by) {
        (LeanAction::BuyNow, Some(d)) => format!("Sell by {} or below {below}", d.format("%-d %b")),
        (LeanAction::Avoid, _) => "Own it? Sell or trim".to_string(),
        _ => format!("Own it? Sell below {below}"),
    }
}

/// The lean's badge: solid for a proven call, outlined for a lean, so the two never look alike.
pub fn lean_badge(action: LeanAction, proven: bool, cx: &App) -> Div {
    let c = tokens::lean_color(action, cx);
    let b = div()
        .px_3()
        .py_1()
        .rounded_md()
        .font_weight(FontWeight::BOLD)
        .child(lean_label(action, proven));
    if proven {
        b.bg(c).text_color(tokens::text_on(c, cx))
    } else {
        let ink = tokens::ink(c, cx);
        b.border(tokens::OUTLINE_W)
            .border_color(ink)
            .text_color(ink)
    }
}

/// One vote of the lean: a coloured dot, its name and what it says today.
pub fn signal_light(vote: &Vote, cx: &App) -> Div {
    h_flex()
        .gap_1p5()
        .items_center()
        .child(
            div()
                .size(tokens::DOT)
                .rounded_full()
                .flex_none()
                .bg(tokens::vote_color(vote.state, cx)),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(vote.name.clone()),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(vote.words.clone()),
        )
}

/// A horizontal gauge filled to `value` (0–1), with a tick at `mark` (e.g. "any day").
pub fn meter(value: f64, mark: Option<f64>, color: Hsla, cx: &App) -> Div {
    let pal = tokens::palette(cx);
    let at = |x: f64| relative(x.clamp(0.0, 1.0) as f32);
    div()
        .relative()
        .w(tokens::METER_W)
        .h(tokens::METER_H)
        .rounded_full()
        // The page's track colour vanishes on a card; the faint text tone shows on both.
        .bg(pal.mid)
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .h_full()
                .rounded_full()
                .w(at(value))
                .bg(color),
        )
        .children(mark.map(|m| {
            div()
                .absolute()
                .left(at(m))
                .top(-tokens::METER_TICK_OVERHANG)
                .h(tokens::METER_H + tokens::METER_TICK_OVERHANG * 2.0)
                .w(tokens::METER_TICK_W)
                .bg(pal.zero)
        }))
}

/// A small line of recent closes, green if it ended higher than it began, red if lower.
pub fn sparkline(closes: &[f64], large: bool, cx: &App) -> impl IntoElement {
    let pal = tokens::palette(cx);
    let (w, h) = if large {
        (tokens::SPARK_L_W, tokens::SPARK_L_H)
    } else {
        (tokens::SPARK_W, tokens::SPARK_H)
    };
    let pts: Vec<f64> = closes.iter().copied().filter(|x| x.is_finite()).collect();
    // One neutral colour (0.30 UI walk): coloured by its own weeks, a line could be green beside
    // a red "today" number and read as a contradiction. The number beside it carries the colour.
    let color = pal.path;
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            if pts.len() < 2 {
                return;
            }
            let lo = pts.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = pts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let span = (hi - lo).max(f64::MIN_POSITIVE);
            let at = |i: usize, v: f64| {
                point(
                    b.origin.x + b.size.width * (i as f32 / (pts.len() - 1) as f32),
                    b.origin.y + b.size.height * (((hi - v) / span) as f32),
                )
            };
            let mut path = PathBuilder::stroke(tokens::LINE_BOLD);
            path.move_to(at(0, pts[0]));
            for (i, v) in pts.iter().enumerate().skip(1) {
                path.line_to(at(i, *v));
            }
            if let Ok(p) = path.build() {
                window.paint_path(p, color);
            }
        },
    )
    .w(w)
    .h(h)
    .flex_none()
}

/// A big number with the line that says what it counts.
pub fn stat_tile(big: impl Into<SharedString>, caption: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .min_w(tokens::TILE_W)
        .flex_1()
        .gap_1()
        .p_3()
        .rounded_lg()
        .bg(cx.theme().muted)
        .child(
            div()
                .text_size(tokens::TEXT_STAT)
                .font_weight(FontWeight::BOLD)
                .child(big.into()),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(caption.into()),
        )
}

#[cfg(test)]
mod tests {

    #[test]
    fn today_odds_say_the_likely_close_and_the_chance_of_closing_up() {
        let item: crate::api::TodayItem = serde_json::from_value(serde_json::json!({
            "symbol": "RELIANCE.NS", "group": "India", "last_price": 1339.0, "change_pct": 0.8,
            "sigma_oc": 0.012,
        }))
        .unwrap();
        // 12:00 IST: 165 minutes into the 375-minute session.
        let line = today_odds(&item, 720).unwrap();
        assert!(line.starts_with("Likely close today ₹"), "{line}");
        assert!(line.ends_with("% chance it closes up"), "{line}");
        let pct: f64 = line
            .rsplit("· ")
            .next()
            .unwrap()
            .split('%')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(pct > 70.0, "up 0.8% at noon: {line}");
        // Before the open, after the close, or a US share: nothing.
        assert!(today_odds(&item, 540).is_none() && today_odds(&item, 940).is_none());
        let mut us = item.clone();
        us.symbol = "AAPL".into();
        assert!(today_odds(&us, 720).is_none());
    }

    #[test]
    fn a_hard_fall_is_urgent_and_10pc_off_the_high_is_sell_now() {
        let urgent = Held {
            price: Some(95.0),
            change: -0.05,
            usual: 0.02,
            avg200: 100.0,
            recent: &[100.0; 21],
            currency: "INR",
            nse: true,
        };
        let (u, words) = sell_now_line(&urgent).unwrap();
        assert!(
            u && words.starts_with(
                "Urgent: sell now if you own it. Down 5.0% today (2.5 times a usual day)"
            ),
            "{words}"
        );
        let off = Held {
            price: Some(89.0),
            change: -0.01,
            usual: 0.02,
            avg200: 80.0,
            recent: &[99.0],
            currency: "USD",
            nse: false,
        };
        // Outside NSE shares the rule is untested, so it says nothing (principle 1, 0.28).
        assert!(sell_now_line(&off).is_none());
        let off_nse = Held { nse: true, ..off };
        let (u, words) = sell_now_line(&off_nse).unwrap();
        assert!(!u && words.contains("(99.00 USD)"), "{words}");
        let fine = Held {
            price: Some(98.0),
            change: 0.0,
            usual: 0.02,
            avg200: 90.0,
            recent: &[99.0],
            currency: "INR",
            nse: true,
        };
        assert_eq!(sell_now_line(&fine), None);
    }

    use super::*;

    #[test]
    fn every_lean_says_when_to_sell() {
        let exit = crate::api::Exit {
            stop: 2444.1,
            sell_by: chrono::NaiveDate::from_ymd_opt(2027, 1, 6),
        };
        assert_eq!(
            exit_line(LeanAction::BuyNow, &exit, "INR"),
            "Sell by 6 Jan, or sooner if it closes below ₹2,444.10"
        );
        assert!(
            exit_line(LeanAction::Wait, &exit, "INR").contains("sell if it closes below ₹2,444.10")
        );
        assert!(exit_line(LeanAction::Avoid, &exit, "INR").starts_with("If you own it: sell"));
    }
    use gm_domain::analysis::lean::State;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, Context, Point, Render, TestAppContext, Window, WindowBounds,
        WindowOptions, px, size,
    };

    struct Kit;

    impl Render for Kit {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let vote = Vote {
                name: "Trend".into(),
                state: State::For,
                words: "above its 200-day average".into(),
            };
            card(cx)
                .child(section(
                    "Should I buy it now?",
                    "The lean and its record",
                    cx,
                ))
                .child(lean_badge(LeanAction::BuyNow, false, cx))
                .child(lean_badge(LeanAction::Avoid, true, cx))
                .child(signal_light(&vote, cx))
                .child(meter(0.53, Some(0.51), cx.theme().success, cx))
                .child(sparkline(&[1.0, 2.0, 1.5, 3.0], false, cx))
                .child(sparkline(&[3.0, 1.0], true, cx))
                .child(stat_tile("53%", "of 312 days like today rose", cx))
        }
    }

    #[gpui_kit::test]
    fn every_piece_draws(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, _) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(800.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Kit)).expect("window")
        });
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }

    #[test]
    fn a_lean_never_reads_as_proven() {
        assert_eq!(lean_label(LeanAction::BuyNow, false), "Buy now");
        assert_eq!(lean_label(LeanAction::BuyNow, true), "Buy: proven here");
        assert_ne!(
            lean_label(LeanAction::Avoid, false),
            lean_label(LeanAction::Avoid, true)
        );
    }
}
