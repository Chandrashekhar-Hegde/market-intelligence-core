//! Instrument's first answer (0.20, #278): should I buy it now? The lean with its votes and
//! record, what to do if buying, and how far the price can travel over time.
use gm_domain::analysis::{
    lean::{Action as LeanAction, Lean, Outcomes, State, Todo},
    plain::RangeRow,
};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Bounds, Div, FontWeight, Hsla, ParentElement as _, PathBuilder, Pixels, Styled as _,
    Window, canvas, div, point,
};

use crate::{api::Instrument, fmt, tokens, ui};

/// A point as a share of the drawing's width and height.
type Pt = (f32, f32);

fn chance(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

pub fn lean_of(i: &Instrument) -> Option<(Lean, Option<Todo>)> {
    let v = &i.analysis["lean"];
    let lean: Lean = serde_json::from_value(v.clone()).ok()?;
    let todo = serde_json::from_value(v["todo"].clone()).ok();
    Some((lean, todo))
}

/// The lean's reason: its headline up to the first full stop, after "Buy now, hold about a month: ".
pub fn why(l: &Lean) -> String {
    let first = l.headline.split(". ").next().unwrap_or_default();
    let reason = first.split_once(": ").map_or(first, |(_, r)| r);
    let mut c = reason.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string()
        + "."
}

/// Outside India's listings there is no lean (0.32): it is tested on NSE, and on the S&P 500
/// every lean group was flat. Says so where the decision card would be.
pub fn no_lean_note(i: &Instrument, cx: &App) -> Option<Div> {
    let indian = [".NS", ".BO"].iter().any(|x| i.symbol.ends_with(x))
        || ["^NSE", "^CNX", "^BSESN"]
            .iter()
            .any(|x| i.symbol.starts_with(x));
    (i.analysis["lean"].is_null() && !indian).then(|| {
        ui::card(cx).mt_4().child(div().text_sm().child(
            "No Buy now, Wait or Avoid here: the lean is tested on NSE, where Buy now beat the average share by 0.84% a month. On the S&P 500 since 2016 it had no edge, nor did buying after a 10% fall once the index's past members were counted. Other markets are untested. The numbers below are facts, not a call.",
        ))
    })
}

/// The decision card: none when the history is too short for a lean.
pub fn decision_card(i: &Instrument, cx: &App) -> Option<Div> {
    let (l, todo) = lean_of(i)?;
    let muted = cx.theme().muted_foreground;
    let mut card = ui::card(cx)
        .mt_4()
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child("Should I buy it now?"),
        )
        .child(
            h_flex()
                .gap_3()
                .items_center()
                .flex_wrap()
                .child(ui::lean_badge(l.action, l.proven, cx))
                .child(
                    div()
                        .text_size(tokens::TEXT_HERO)
                        .font_weight(FontWeight::BOLD)
                        .child(why(&l)),
                ),
        )
        .child(
            h_flex()
                .mt_1()
                .gap_x_5()
                .gap_y_1()
                .flex_wrap()
                // The 5-Star check is a watch, not part of the lean (0.26): not shown as a light.
                .children(
                    l.votes
                        .iter()
                        .filter(|v| v.name != "5-Star")
                        .map(|v| ui::signal_light(v, cx)),
                ),
        )
        .children(
            l.driver
                .as_ref()
                .map(|d| ui::news_reason("news-reason", d, l.news_driven, cx)),
        )
        // The news-ties betas left the card: jargon at this level (0.30 UI walk).
        // When to sell (0.23): a lean never says "buy" without its exit.
        .children(
            serde_json::from_value::<crate::api::Exit>(i.analysis["lean"]["exit"].clone())
                .ok()
                .map(|e| {
                    div().font_weight(FontWeight::SEMIBOLD).child(ui::exit_line(
                        l.action,
                        &e,
                        &i.currency,
                    ))
                }),
        );
    if l.proven {
        card = card.child(div().text_sm().child(l.headline.clone()));
    } else {
        // The evidence the lean rests on: the pooled NSE test (0.32), after its reason.
        card = card.children(l.headline.split_once(". ").map(|(_, rest)| {
            div()
                .mt_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(rest.to_string())
        }));
    }
    if let Some(r) = l.record.as_ref().filter(|_| !l.proven) {
        card = card.child(
            v_flex()
                .mt_2()
                .gap_1()
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        // Coloured by the number against the usual day, so a bar never reads
                        // "good" in red or "bad" in green (0.30 UI walk).
                        .child(ui::meter(
                            r.rose,
                            Some(r.any_day),
                            if r.rose > r.any_day { tokens::palette(cx).up } else { tokens::palette(cx).down },
                            cx,
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                // Its own past, a small sample: so a good number here can sit
                                // under "Don't buy now", which comes from the tested rule.
                                .child(format!("{} of its own past days like today", chance(r.rose))),
                        ),
                )
                .child(div().text_sm().text_color(muted).child(format!(
                    "On {} past days with the same {}, {} rose more than costs within a month (between {} and {}, counting separate months). On any day: {} (the tick). Context only: across NSE since 2016, a share's own record like this didn't predict (where it disagreed with the lean, Buy now did better).",
                    fmt::count(r.days),
                    r.matched,
                    chance(r.rose),
                    chance(r.low),
                    chance(r.high),
                    chance(r.any_day),
                ))),
        );
    }
    if let Some(t) = todo {
        card = card.child(trade_view(&t, &l, &i.currency, cx));
    }
    let trend_against = l
        .votes
        .iter()
        .any(|v| v.name == "Trend" && v.state == State::Against);
    let flip = match l.action {
        LeanAction::BuyNow => Some(format!(
            "It stops being a buy below {} (its 200-day average).",
            fmt::price(l.flip_level)
        )),
        _ if trend_against => Some(format!(
            "The trend turns up above {} (its 200-day average).",
            fmt::price(l.flip_level)
        )),
        _ => None,
    };
    Some(card.children(flip.map(|f| div().text_sm().text_color(muted).child(f))))
}

/// One way of trading, in rupees on the amount put in: the chance of profit, wins against
/// losses, the average, and the best and worst 5%.
fn outcome_column(title: String, o: &Outcomes, amount: f64, ccy: &str, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let rs = |x: f64| {
        let m = fmt::money((x * amount).abs(), ccy);
        if x < 0.0 {
            format!("−{m}")
        } else {
            format!("+{m}")
        }
    };
    let ratio = if o.avg_loss > 0.0 {
        format!(
            "Wins average {}, losses {}: {:.1} to 1",
            rs(o.avg_win),
            rs(-o.avg_loss),
            o.avg_win / o.avg_loss
        )
    } else {
        format!("Wins average {}; none lost", rs(o.avg_win))
    };
    let line = |big: String, small: String| {
        v_flex()
            .child(div().font_weight(FontWeight::BOLD).child(big))
            .child(div().text_sm().text_color(muted).child(small))
    };
    v_flex()
        .flex_1()
        .min_w(tokens::TILE_W)
        .p_3()
        .gap_2()
        .rounded_md()
        .bg(cx.theme().background)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(line(
            format!("{} made money", chance(o.profit_share)),
            format!(
                "between {} and {}, counting separate months; any day: {}",
                chance(o.low),
                chance(o.high),
                chance(o.any_profit_share)
            ),
        ))
        .child(line(
            ratio,
            "how big the wins were against the losses".into(),
        ))
        .child(line(
            format!("{} on average", rs(o.expected)),
            format!("any day: {}", rs(o.any_expected)),
        ))
        .child(line(
            format!("Best 5%: {} or more", rs(o.best)),
            format!("Worst 5%: {} or worse", rs(o.worst)),
        ))
}

/// What buying now would do, from this share's own past days like today: holding a month
/// against selling at the stop, sized so the stop costs 0.6% of ₹10 lakh.
fn trade_view(t: &Todo, l: &Lean, ccy: &str, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let head = match l.action {
        LeanAction::BuyNow => "If you buy",
        _ => "If you buy anyway",
    };
    let mut v = v_flex()
        .mt_2()
        .gap_2()
        .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
            "{head}: {} for {} shares near {}",
            fmt::money(t.amount, ccy),
            fmt::count(t.shares as usize),
            fmt::price(t.buy_near)
        )))
        .child(div().text_sm().text_color(muted).child(format!(
            "Sized so that selling at the stop ({}) loses about {}: 0.6% of {}, the most one trade should cost.{}",
            fmt::price(t.stop),
            fmt::money(t.loss_at_stop, ccy),
            fmt::money(t.capital, "INR"),
            // Said only when it is big enough to matter (0.30: "about 0.00%" was noise).
            t.impact.filter(|m| *m >= 0.0005).map_or(String::new(), |m| format!(
                " The order itself moves the price about {:.2}%.",
                m * 100.0
            ))
        )));
    let Some(r) = &t.record else { return v };
    v = v
        .child(div().text_sm().text_color(muted).child(format!(
            "What this trade did on {} past days with the same {}:",
            fmt::count(r.trades),
            r.matched
        )))
        .child(
            h_flex()
                .gap_3()
                .flex_wrap()
                .items_start()
                .child(outcome_column("Hold for a month".into(), &r.hold, t.amount, ccy, cx))
                .child(outcome_column(
                    format!(
                        "Sell if it closes below {} (sold there {} of the time)",
                        fmt::price(t.stop),
                        chance(r.stop_share)
                    ),
                    &r.with_stop,
                    t.amount,
                    ccy,
                    cx,
                )),
        )
        .child(div().text_sm().text_color(muted).child(
            "The stop caps a loss but sells many dips that recover: across 1,185 NSE shares it lowered the average month on buy-now days from +2.3% to +1.5%. Choose it if a big loss would hurt more than a smaller average gain. Past results, not a promise; not a proven edge.",
        ));
    v
}

/// Where the price can be after 1 day to 3 months: the middle half and 9 in 10 of past
/// stretches, spreading out as time passes.
fn spreading(rows: &[RangeRow], cx: &App) -> Option<impl gpui_kit::IntoElement> {
    let rows: Vec<RangeRow> = rows
        .iter()
        .filter(|r| r.horizon_days > 0)
        .cloned()
        .collect();
    let last = rows.iter().map(|r| r.horizon_days).max()? as f32;
    let span = rows
        .iter()
        .flat_map(|r| [r.returns[0].abs(), r.returns[4].abs()])
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE) as f32;
    let pal = tokens::palette(cx);
    // x by the square root of time, the way a random walk spreads; y: return, 0 in the middle.
    let x = move |d: f32| (d / last).sqrt();
    let y = move |r: f64| 0.5 - 0.45 * (r as f32 / span);
    let band = |lo: usize, hi: usize| -> (Vec<Pt>, Vec<Pt>) {
        let mut up = vec![(0.0, 0.5)];
        let mut down = vec![(0.0, 0.5)];
        for r in &rows {
            up.push((x(r.horizon_days as f32), y(r.returns[hi])));
            down.push((x(r.horizon_days as f32), y(r.returns[lo])));
        }
        (up, down)
    };
    let (outer, inner) = (band(0, 4), band(1, 3));
    let median: Vec<(f32, f32)> = std::iter::once((0.0, 0.5))
        .chain(
            rows.iter()
                .map(|r| (x(r.horizon_days as f32), y(r.returns[2]))),
        )
        .collect();
    let fill =
        |b: Bounds<Pixels>, up: &[(f32, f32)], down: &[(f32, f32)], c: Hsla, w: &mut Window| {
            let at = |(px, py): (f32, f32)| {
                point(
                    b.origin.x + b.size.width * px,
                    b.origin.y + b.size.height * py,
                )
            };
            let mut p = PathBuilder::fill();
            p.move_to(at(up[0]));
            up[1..]
                .iter()
                .chain(down.iter().rev())
                .for_each(|q| p.line_to(at(*q)));
            p.close();
            if let Ok(p) = p.build() {
                w.paint_path(p, c);
            }
        };
    let line = |b: Bounds<Pixels>, pts: &[(f32, f32)], c: Hsla, w: &mut Window| {
        let at = |(px, py): (f32, f32)| {
            point(
                b.origin.x + b.size.width * px,
                b.origin.y + b.size.height * py,
            )
        };
        let mut p = PathBuilder::stroke(tokens::LINE_BOLD);
        p.move_to(at(pts[0]));
        pts[1..].iter().for_each(|q| p.line_to(at(*q)));
        if let Ok(p) = p.build() {
            w.paint_path(p, c);
        }
    };
    let labels: Vec<(String, String)> = rows
        .iter()
        .map(|r| {
            (
                r.label.clone(),
                format!("{} to {}", fmt::pct(r.returns[0]), fmt::pct(r.returns[4])),
            )
        })
        .collect();
    let muted = cx.theme().muted_foreground;
    Some(
        v_flex()
            .gap_1()
            .child(
                canvas(
                    |_, _, _| {},
                    move |b, _, w, _| {
                        fill(b, &outer.0, &outer.1, pal.fan_outer, w);
                        fill(b, &inner.0, &inner.1, pal.fan_inner, w);
                        line(b, &[(0.0, 0.5), (1.0, 0.5)], pal.mid, w);
                        line(b, &median, pal.zero, w);
                    },
                )
                .w_full()
                .h(tokens::MOUNTAIN_H),
            )
            .child(
                h_flex()
                    .gap_x_5()
                    .gap_y_1()
                    .flex_wrap()
                    .children(labels.into_iter().map(|(label, range)| {
                        h_flex()
                            .gap_1()
                            .text_sm()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                            .child(div().text_color(muted).child(range))
                    })),
            ),
    )
}

/// "How it moves": the spreading range and three numbers from the physics of markets (0.19).
pub fn how_it_moves(i: &Instrument, cx: &App) -> Option<Div> {
    let picture = spreading(&i.plain.ranges, cx)?;
    let rep = &i.analysis["report"];
    let mut tiles = h_flex().gap_2().flex_wrap();
    if let Some(v) = rep["tails"]["var_99"].as_f64() {
        tiles = tiles.child(ui::stat_tile(
            format!("−{:.1}%", (1.0 - (-v).exp()) * 100.0),
            "A 1-in-100-day fall: about two or three days a year fall further",
            cx,
        ));
    }
    if let Some((l, todo)) = lean_of(i) {
        if let Some(v) = l.votes.iter().find(|v| v.name == "Big fall") {
            tiles = tiles.child(ui::stat_tile(
                if v.state == State::Against {
                    "Yes"
                } else {
                    "No"
                },
                format!(
                    "A big fall this month? After one, moves stay larger for weeks ({})",
                    v.words
                ),
                cx,
            ));
        }
        if let Some(m) = todo.and_then(|t| t.impact) {
            tiles = tiles.child(ui::stat_tile(
                format!("{:.2}%", m * 100.0),
                "How far a ₹10 lakh-sized order moves its own price",
                cx,
            ));
        }
    }
    Some(
        v_flex()
            .mt_6()
            .gap_2()
            .child(ui::section(
                "How far it can go",
                "Where the price ended after 1 day to 3 months in its own past: the darker band holds the middle 50%, the lighter 90%. The range spreads out as time passes.",
                cx,
            ))
            .child(picture)
            .child(tiles),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Context, IntoElement, Point, Render, TestAppContext, WindowBounds,
        WindowOptions, px, size,
    };

    /// RELIANCE's real answer, trimmed, with the lean switched to Buy now so every part draws.
    fn reliance() -> Instrument {
        let a: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/analyze_buy_now.json")).unwrap();
        Instrument {
            symbol: "RELIANCE.NS".into(),
            name: "Reliance Industries Limited".into(),
            currency: "INR".into(),
            price: 1341.6,
            change_pct: None,
            plain: serde_json::from_value(a["plain"].clone()).unwrap(),
            scoreboard: vec![],
            findings: vec![],
            bars: vec![],
            quality: serde_json::Value::Null,
            analysis: a,
        }
    }

    struct Page(Instrument);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .children(decision_card(&self.0, cx))
                .children(how_it_moves(&self.0, cx))
        }
    }

    #[test]
    fn the_answer_reads_plainly() {
        let (l, todo) = lean_of(&reliance()).unwrap();
        assert_eq!(l.action, LeanAction::BuyNow);
        assert!(todo.is_some_and(|t| t.stop < t.buy_near && t.record.is_some()));
        let w = why(&l);
        assert!(w.ends_with('.') && w.starts_with(char::is_uppercase), "{w}");
        assert!(!w.contains("Not a proven edge"), "{w}");
    }

    #[gpui_kit::test]
    fn the_card_and_the_spreading_range_draw(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, _) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(900.), px(1400.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Page(reliance())))
                .expect("window")
        });
        cx.update_window(window, |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}
