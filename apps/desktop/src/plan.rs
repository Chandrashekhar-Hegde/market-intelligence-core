//! Plan: "₹X for this long, losing at most ₹L: how should I hold it?" The server simulates each
//! real choice (an overnight fund, one ETF, NIFTY and gold, the momentum lean, your own picks)
//! with whole units and costs (`gm_domain::analysis::planner`); this screen shows the pick and why.
use gm_domain::analysis::{
    plain::{Bin, mountain_of},
    planner::{Outcome, Plan},
};
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants as _},
    chart::BarChart,
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, div,
};

use crate::{api, fmt};

/// Periods offered, in trading days.
pub(crate) const PERIODS: [(&str, usize); 7] = [
    ("1 day", 1),
    ("3 days", 3),
    ("1 week", 5),
    ("1 month", 21),
    ("3 months", 63),
    ("1 year", 250),
    ("3 years", 750),
];

pub struct PlanView {
    amount: Entity<InputState>,
    max_loss: Entity<InputState>,
    goal: Entity<InputState>,
    picks: Entity<InputState>,
    days: usize,
    result: Option<Result<api::PlanAnswer, String>>,
    /// The choice whose orders and mountain are shown: the pick until another row is clicked.
    selected: Option<usize>,
    busy: bool,
    _task: Option<Task<()>>,
}

impl PlanView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = crate::settings::get(cx).clone();
        let amount =
            cx.new(|cx| InputState::new(window, cx).default_value(format!("{}", prefs.amount)));
        let max_loss =
            cx.new(|cx| InputState::new(window, cx).default_value(format!("{}", prefs.max_loss)));
        let goal = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("optional");
            if prefs.goal > 0.0 {
                s.default_value(format!("{}", prefs.goal))
            } else {
                s
            }
        });
        let picks = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Your own NSE picks, e.g. RELIANCE, ITC")
        });
        let days = std::env::var("GM_DESKTOP_DAYS")
            .ok()
            .and_then(|d| d.parse().ok())
            .unwrap_or(prefs.days);
        let mut v = Self {
            amount,
            max_loss,
            goal,
            picks,
            days,
            result: None,
            selected: None,
            busy: false,
            _task: None,
        };
        // Filled on open with the saved amount and period, not blank until "Plan it".
        v.run(cx);
        v
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let num = |e: &Entity<InputState>, cx: &Context<Self>| -> f64 {
            e.read(cx)
                .value()
                .replace([',', '₹', ' '], "")
                .parse()
                .unwrap_or(0.0)
        };
        let (amount, max_loss) = (num(&self.amount, cx), num(&self.max_loss, cx));
        let goal = num(&self.goal, cx).max(0.0);
        let picks = self.picks.read(cx).value().to_string();
        let days = self.days;
        self.busy = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = api::plan(amount, days, max_loss, goal, &picks).await;
            this.update(cx, |v, cx| {
                v.result = Some(result);
                v.selected = None;
                v.busy = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

fn signed(v: f64) -> String {
    let m = fmt::money(v.abs(), "INR");
    if v < 0.0 {
        format!("−{m}")
    } else {
        format!("+{m}")
    }
}

#[allow(clippy::too_many_arguments)]
fn plan_view(
    p: &Plan,
    selected: usize,
    muted: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    good: gpui_kit::Hsla,
    bad: gpui_kit::Hsla,
    method: &str,
    cx: &mut Context<PlanView>,
) -> impl IntoElement {
    let with_goal = p.options.iter().any(|o| o.goal_chance.is_some());
    let pick = &p.options[p.pick];
    let head = |s: &'static str, w: gpui_kit::Pixels| div().w(w).text_right().child(s);
    v_flex()
        .w_full()
        .mt_6()
        .child(
            crate::ui::card(cx)
                .child(div().text_xs().text_color(muted).child("Do this"))
                .child(
                    div()
                        .text_size(crate::tokens::TEXT_HERO)
                        .font_weight(FontWeight::BOLD)
                        .child(pick.name.clone()),
                )
                .child(div().w_full().child(p.why.clone()))
                .child(
                    h_flex()
                        .mt_1()
                        .gap_2()
                        .flex_wrap()
                        .child(crate::ui::stat_tile(signed(pick.median), "Typical result after costs", cx))
                        .child(crate::ui::stat_tile(
                            format!("{:.0}%", pick.profit_chance * 100.0),
                            "Of 10,000 futures that make money",
                            cx,
                        ))
                        .child(crate::ui::stat_tile(
                            signed(pick.worst_5_avg),
                            "Average of the worst 5% of futures",
                            cx,
                        ))
                        .child(crate::ui::stat_tile(
                            fmt::money(pick.costs, "INR"),
                            "Costs to buy and sell",
                            cx,
                        )),
                )
                .child(div().text_sm().text_color(muted).child(
                    "Its orders are below the table. Click any choice to see its own mountain and orders.",
                )),
        )
        // The table keeps its columns and scrolls sideways in a narrow panel; the text wraps.
        .child(
            div().id("plan-table").w_full().overflow_x_scroll().child(
                v_flex()
                    .min_w(crate::tokens::PLAN_TABLE_MIN)
                    .child(
                        h_flex()
                            .w_full()
                            .mt_4()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .text_sm()
                            .text_color(muted)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(crate::tokens::COL_NAME)
                                    .child("Every choice, after costs"),
                            )
                            .child(head("Typical", crate::tokens::COL_NUM_L))
                            .child(head("90% between", crate::tokens::COL_NAME))
                            .child(head("Profit in", crate::tokens::COL_NUM))
                            .child(head("Worst 5% average", crate::tokens::COL_MONEY))
                            .child(head("Costs", crate::tokens::COL_NUM))
                            .child(head("Stop-loss", crate::tokens::COL_NUM_L))
                            .child(head("Within limit", crate::tokens::COL_NUM_L))
                            .when(with_goal, |r| {
                                r.child(head("Reaches goal", crate::tokens::COL_NUM_L))
                            }),
                    )
                    .children(p.options.iter().enumerate().map(|(i, o)| {
                        h_flex()
                            .id(SharedString::from(format!("plan-row-{i}")))
                            .test_support()
                            .w_full()
                            .py_1()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected = Some(i);
                                cx.notify();
                            }))
                            .border_b_1()
                            .border_color(border)
                            .when(i == selected, |r| r.font_weight(FontWeight::BOLD))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(crate::tokens::COL_NAME)
                                    .truncate()
                                    .child(o.name.clone()),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_L)
                                    .text_right()
                                    .text_color(if o.median >= 0.0 { good } else { bad })
                                    .child(signed(o.median)),
                            )
                            .child(div().w(crate::tokens::COL_NAME).text_right().child(format!(
                                "{} to {}",
                                signed(o.low),
                                signed(o.high)
                            )))
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM)
                                    .text_right()
                                    .child(format!("{:.0}%", o.profit_chance * 100.0)),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_MONEY)
                                    .text_right()
                                    .child(signed(o.worst_5_avg)),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM)
                                    .text_right()
                                    .child(fmt::money(o.costs, "INR")),
                            )
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(
                                o.stop.map_or("none".to_string(), |s| {
                                    format!("{:.1}% below", s * 100.0)
                                }),
                            ))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(
                                if o.within_limit {
                                    "✔"
                                } else {
                                    "✘ too risky"
                                },
                            ))
                            .when_some(o.goal_chance, |r, c| {
                                r.child(
                                    div()
                                        .w(crate::tokens::COL_NUM_L)
                                        .text_right()
                                        .child(format!("{:.0}%", c * 100.0)),
                                )
                            })
                    })),
            ),
        )
        .child(
            div()
                .w_full()
                .mt_3()
                .text_sm()
                .text_color(muted)
                .child(method.to_string()),
        )
}

impl Render for PlanView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = crate::tokens::palette(cx);
        let theme = cx.theme();
        // Gains and losses in the same colours as every chart.
        let (muted, border, good, bad, danger) = (
            theme.muted_foreground,
            theme.border,
            pal.up,
            pal.down,
            theme.danger,
        );
        let header = v_flex()
            .w_full()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Plan"))
            .child(div().w_full().text_sm().text_color(muted).child(
                "Say how much, for how long, the most you can stand to lose and, if you like, how much you want to make. Each choice is played out 10,000 times on real days from the past two years, all holdings on the same days so they move together as they did, in whole units, after every charge. Today's leans and news decide which shares are offered (a momentum share must lean Buy now) and are shown beside each; the odds give every holding the market's long-run growth, because nothing tested shows one share beats another.",
            ));
        let periods = h_flex()
            .gap_1()
            .mt_4()
            .children(PERIODS.iter().map(|&(label, d)| {
                Button::new(SharedString::from(format!("days-{d}")))
                    .label(label)
                    .compact()
                    .when(self.days == d, |b| b.primary())
                    .when(self.days != d, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.days = d;
                        this.run(cx);
                    }))
            }));
        let controls = h_flex()
            .flex_wrap()
            .mt_3()
            .gap_3()
            .items_center()
            .child(div().child("Amount ₹"))
            .child(
                div()
                    .w(crate::tokens::INPUT_S)
                    .child(Input::new(&self.amount)),
            )
            .child(div().child("Most I can lose ₹"))
            .child(
                div()
                    .w(crate::tokens::INPUT_S)
                    .child(Input::new(&self.max_loss)),
            )
            .child(div().child("I want to make ₹"))
            .child(
                div()
                    .w(crate::tokens::INPUT_S)
                    .child(Input::new(&self.goal)),
            )
            .child(
                div()
                    .w(crate::tokens::INPUT_L)
                    .child(Input::new(&self.picks)),
            )
            .child(
                Button::new("plan-run")
                    .label(if self.busy { "Working…" } else { "Plan it" })
                    .primary()
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
            );
        let body = match &self.result {
            None => div()
                .mt_6()
                .child(if self.busy { "Simulating…" } else { "" }),
            Some(Err(e)) => {
                crate::ready(window, cx, "plan");
                div()
                    .mt_6()
                    .text_color(danger)
                    .child(SharedString::from(e.clone()))
            }
            Some(Ok(a)) => {
                crate::ready(window, cx, "plan");
                let a = a.clone();
                let selected = self
                    .selected
                    .filter(|i| *i < a.plan.options.len())
                    .unwrap_or(a.plan.pick);
                let pal = crate::tokens::palette(cx);
                div()
                    .w_full()
                    .children((!a.skipped_picks.is_empty()).then(|| {
                        div().mt_4().text_color(danger).child(format!(
                            "Left out: {}.",
                            a.skipped_picks
                                .iter()
                                .map(|p| format!(
                                    "{} ({})",
                                    p["symbol"].as_str().unwrap_or(""),
                                    p["why"].as_str().unwrap_or("")
                                ))
                                .collect::<Vec<_>>()
                                .join("; ")
                        ))
                    }))
                    .child(plan_view(
                        &a.plan, selected, muted, border, good, bad, &a.method, cx,
                    ))
                    .child(chosen_view(&a.plan.options[selected], &a, muted, pal))
                    .child(leans_view(&a.plan.options[selected], &a, cx))
                    .children(
                        a.choices_why
                            .as_ref()
                            .map(|w| div().mt_3().text_sm().child(w.clone())),
                    )
                    .children(
                        a.track_record
                            .as_ref()
                            .and_then(|t| t["line"].as_str())
                            .map(|l| div().mt_3().text_sm().child(l.to_string())),
                    )
            }
        };
        v_flex()
            .w_full()
            .child(header)
            .child(periods)
            .child(controls)
            .child(body)
    }
}

/// Each share in the chosen option with what it leans today and the news behind it (0.22).
fn leans_view(o: &Outcome, a: &api::PlanAnswer, cx: &App) -> impl IntoElement {
    use gm_domain::analysis::lean::Action;
    let muted = cx.theme().muted_foreground;
    let rows: Vec<_> = o
        .bought
        .iter()
        .filter_map(|b| Some((b, a.leans.get(&b.symbol)?)))
        .collect();
    v_flex()
        .mt_4()
        .gap_2()
        .when(!rows.is_empty(), |d| {
            d.child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child("What each leans today"),
            )
        })
        .children(rows.into_iter().enumerate().map(|(i, (b, l))| {
            let action = l.action.unwrap_or(Action::Wait);
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(
                            div()
                                .w(crate::tokens::COL_WIDE)
                                .truncate()
                                .child(b.name.clone()),
                        )
                        .child(
                            div()
                                .w(crate::tokens::COL_ACTION)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(crate::tokens::ink(
                                    crate::tokens::lean_color(action, cx),
                                    cx,
                                ))
                                .child(format!(
                                    "{}{}",
                                    crate::ui::lean_label(action, false),
                                    if action == Action::Avoid {
                                        " · think again"
                                    } else {
                                        ""
                                    }
                                )),
                        )
                        .child(crate::ui::sparkline(&l.spark, false, cx)),
                )
                .children(l.exit.as_ref().map(|e| {
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(crate::ui::exit_line(action, e, "INR"))
                }))
                .children(
                    l.headline
                        .clone()
                        .filter(|_| !l.news_driven)
                        .map(|h| div().text_sm().text_color(muted).child(h)),
                )
                .children(
                    l.driver
                        .as_ref()
                        .map(|d| crate::ui::news_reason(("plan-news", i), d, l.news_driven, cx)),
                )
        }))
}

/// "2026-12-07" as "Mon 7 Dec 2026".
fn day(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .map_or(d.to_string(), |d| d.format("%a %-d %b %Y").to_string())
}

/// The orders for one choice, in the order to place them: what to buy and how much, the
/// stop-loss when the choice needs one, and when to sell. Placed by the person at their broker:
/// the app never places an order (principle 6).
pub fn orders(o: &Outcome, sell_by: Option<&str>, prices_as_of: Option<&str>) -> Vec<String> {
    let when = sell_by.map_or("at the end of the period".to_string(), |d| {
        format!("around {}", day(d))
    });
    let mut out = Vec::new();
    for b in &o.bought {
        if b.symbol.starts_with("AMFI:") {
            out.push(format!(
                "Invest {} in {} ({:.3} units); redeem it {when}. It has no stop: its value only grows.",
                fmt::money(b.amount, "INR"),
                b.name,
                b.units
            ));
            continue;
        }
        let price = b.amount / b.units;
        out.push(format!(
            "Buy {} {} at about ₹{} ({}), with a limit order at or near that price.{}",
            b.units,
            b.symbol,
            fmt::price(price),
            fmt::money(b.amount, "INR"),
            b.impact.map_or(String::new(), |m| format!(
                " An order this size moves its price by about {:.2}% ({}), so a limit a little above the last price fills.",
                m * 100.0,
                fmt::money(m * b.amount, "INR")
            ))
        ));
        if let Some(s) = o.stop {
            out.push(format!(
                "Stop-loss: sell all {} {} if it falls to ₹{} ({:.1}% below what you paid). At most brokers this is a GTT stop-loss order.",
                b.units,
                b.symbol,
                fmt::price(price * (1.0 - s)),
                s * 100.0
            ));
        }
    }
    if o.bought.iter().any(|b| !b.symbol.starts_with("AMFI:")) {
        out.push(format!("Sell whatever is left {when}."));
    }
    if o.cash_left >= 1.0 {
        out.push(format!(
            "{} stays in cash: whole units don't divide it exactly.",
            fmt::money(o.cash_left, "INR")
        ));
    }
    let mut note = format!(
        "Costs to buy and sell: {}. Place these at your broker yourself: the app never places orders.",
        fmt::money(o.costs, "INR")
    );
    if let Some(d) = prices_as_of {
        note.push_str(&format!(
            " Prices are the close of {}; check today's before you buy.",
            day(d)
        ));
    }
    if let (Some(_), Some(c)) = (o.stop, o.stopped_chance) {
        note.push_str(&format!(
            " The stop sold before the end in {:.0}% of the 10,000 futures. It was tested on each day's close: a stop that triggers during the day usually sells nearer its price, and a gap can sell below it.",
            c * 100.0
        ));
    }
    out.push(note);
    out
}

/// The selected choice: its mountain of results after costs, then its orders.
fn chosen_view(
    o: &Outcome,
    a: &api::PlanAnswer,
    muted: gpui_kit::Hsla,
    pal: crate::tokens::Palette,
) -> impl IntoElement {
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    let bins = mountain_of(&o.percentiles, 25);
    let spread = o
        .percentiles
        .get(99)
        .zip(o.percentiles.get(1))
        .map_or(0.0, |(h, l)| h - l);
    let (red, green, red_l, green_l) = (pal.down, pal.up, pal.down_soft, pal.up_soft);
    v_flex()
        .w_full()
        .mt_4()
        .gap_1()
        .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!("{}: what could happen", o.name)))
        .child(if spread < 1.0 {
            div().child(format!("Every future ends at {}: its value only grows.", rs(o.median)))
        } else {
            div()
                .child(div().text_sm().text_color(muted).child(format!(
                    "Results after costs in 10,000 futures: {}% make money; the typical result is {}.{} Hover a bar for its band; click another choice above to see its own.",
                    (o.profit_chance * 100.0).round(),
                    rs(o.median),
                    o.stopped_chance.map_or(String::new(), |c| format!(
                        " The tall red bar is the stop-loss selling, in {:.0}% of futures.",
                        c * 100.0
                    ))
                )))
                .child(
                    div().h(crate::tokens::MOUNTAIN_H).child(
                        BarChart::new(bins)
                            .band(move |b: &Bin| SharedString::from(rs((b.lo + b.hi) / 2.0)))
                            .value(|b: &Bin| b.share * 100.0)
                            .fill(move |b: &Bin, _, _, _| match ((b.lo + b.hi) / 2.0 >= 0.0, b.peak) {
                                (true, true) => green,
                                (true, false) => green_l,
                                (false, true) => red,
                                (false, false) => red_l,
                            })
                            .tick_margin(5)
                            .appear(false)
                            .tooltip_title(move |b: &Bin| SharedString::from(format!("{} to {}", rs(b.lo), rs(b.hi))))
                            .tooltip_value(|_, v| SharedString::from(format!("{:.1}% of futures", v))),
                    ),
                )
        })
        .child(div().mt_3().font_weight(FontWeight::BOLD).child("Your orders"))
        .children(
            orders(o, a.sell_by.as_deref(), a.prices_as_of.as_deref())
                .into_iter()
                .enumerate()
                .map(|(k, l)| div().text_sm().child(format!("{}. {l}", k + 1))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_domain::analysis::planner::Bought;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

    fn outcome(name: &str, bought: Vec<Bought>, stop: Option<f64>) -> Outcome {
        Outcome {
            name: name.into(),
            bought,
            cash_left: 292.0,
            costs: 266.0,
            median: 540.0,
            low: -4_000.0,
            high: 7_000.0,
            worst_5_avg: -4_900.0,
            profit_chance: 0.55,
            percentiles: (0..=100).map(|p| -5_000.0 + 120.0 * p as f64).collect(),
            within_limit: true,
            goal_chance: None,
            stop,
            stopped_chance: stop.map(|_| 0.18),
        }
    }

    fn etf() -> Bought {
        Bought {
            impact: Some(0.0012),
            symbol: "NIFTYBEES".into(),
            name: "NIFTY 50 ETF (NIFTYBEES)".into(),
            units: 341.0,
            amount: 99_708.4,
        }
    }

    #[test]
    fn orders_say_what_to_buy_where_to_stop_and_when_to_sell() {
        let o = outcome("All in the NIFTY 50 ETF", vec![etf()], Some(0.042));
        let lines = orders(&o, Some("2026-12-31"), Some("2026-12-02"));
        assert!(
            lines[0].starts_with("Buy 341 NIFTYBEES at about ₹292.40 (₹99,708)"),
            "{lines:#?}"
        );
        // The square-root law's impact: 0.12% of ₹99,708 is ₹120.
        assert!(
            lines[0].contains("moves its price by about 0.12% (₹120)"),
            "{lines:#?}"
        );
        // 292.40 × (1 − 0.042) = 280.12
        assert!(
            lines[1].contains("sell all 341 NIFTYBEES if it falls to ₹280.12 (4.2% below"),
            "{lines:#?}"
        );
        assert_eq!(lines[2], "Sell whatever is left around Thu 31 Dec 2026.");
        assert!(lines[3].starts_with("₹292 stays in cash"));
        let note = lines.last().unwrap();
        assert!(
            note.contains("the app never places orders")
                && note.contains("close of Wed 2 Dec 2026"),
            "{note}"
        );
        assert!(note.contains("sold before the end in 18%"), "{note}");
        // Held to the end: no stop line, and a fund is redeemed, never stopped.
        let held = orders(&outcome("x", vec![etf()], None), None, None);
        assert!(held.iter().all(|l| !l.contains("Stop-loss")), "{held:#?}");
        let fund = Bought {
            impact: None,
            symbol: "AMFI:147531".into(),
            name: "Canara Robeco Overnight Fund".into(),
            units: 6.943,
            amount: 9_999.0,
        };
        let parked = orders(
            &outcome("Park it", vec![fund], None),
            Some("2026-12-07"),
            None,
        );
        assert!(parked[0].starts_with("Invest ₹9,999 in Canara Robeco Overnight Fund (6.943 units); redeem it around Mon 7 Dec 2026"), "{parked:#?}");
        assert!(parked.iter().all(|l| !l.starts_with("Sell whatever")));
    }

    #[gpui_kit::test]
    async fn clicking_a_choice_shows_its_own_orders(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::settings::Prefs::default());
        });
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1300.), px(1400.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| PlanView::new(window, cx))
            })
            .expect("window")
        });
        let lean: api::PlanLean = serde_json::from_value(serde_json::json!({
            "action": "avoid", "news_driven": true,
            "driver": {"words": "\"Index falls\" (Mint)", "url": "https://example.com/a"},
            "spark": [1.0, 2.0, 1.5],
        }))
        .unwrap();
        let answer = api::PlanAnswer {
            leans: [(etf().symbol, lean)].into_iter().collect(),
            plan: Plan {
                amount: 100_000.0,
                days: 21,
                max_loss: 5_000.0,
                options: vec![
                    outcome("Park it", vec![], None),
                    outcome("All in the NIFTY 50 ETF", vec![etf()], Some(0.042)),
                ],
                pick: 0,
                why: "why".into(),
                chance_error: 0.01,
            },
            method: "method".into(),
            track_record: None,
            choices_why: None,
            skipped_picks: vec![serde_json::json!({"symbol": "ZOMATO", "why": "no longer trades"})],
            prices_as_of: Some("2026-12-02".into()),
            sell_by: Some("2026-12-31".into()),
        };
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.result = Some(Ok(answer));
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(view.read(cx).selected, None, "the pick is shown first");
            window.click("plan-row-1", cx);
            assert_eq!(view.read(cx).selected, Some(1));
            window.render_frame(cx);
        })
        .unwrap();
    }
}
