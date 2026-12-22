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

/// What a plan can choose from (0.23), as the server's `pools`: the overnight fund is always in.
pub(crate) const POOLS: [(&str, &str); 5] = [
    ("etfs", "Index, gold and silver"),
    ("momentum", "Rose most in a year"),
    ("five_star", "5-Star watch"),
    ("buy_now", "NSE shares leaning Buy now"),
    ("picks", "My picks"),
];

/// The pools the server uses when none are named: momentum only from about 6 months; a day
/// trade takes the shares leaning Buy now (ETFs sit day trades out: their official open is biased).
pub(crate) fn default_pools(days: usize) -> Vec<&'static str> {
    if days == 0 {
        return vec!["buy_now", "picks"];
    }
    let mut p = vec!["etfs", "picks"];
    if days >= 126 {
        p.push("momentum");
    }
    p
}

/// The pick's shares as "RELIANCE 40, ITC 60" (its NSE holdings, by money), to adjust.
pub(crate) fn weights_of(o: &Outcome) -> String {
    let shares: Vec<_> = o
        .bought
        .iter()
        .filter(|b| !b.symbol.starts_with("AMFI:"))
        .collect();
    let total: f64 = shares.iter().map(|b| b.amount).sum();
    shares
        .iter()
        .map(|b| format!("{} {:.0}", b.symbol, b.amount / total.max(1.0) * 100.0))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Periods offered, in trading days; 0 is a day trade, open to close (0.23).
pub(crate) const PERIODS: [(&str, usize); 8] = [
    ("Intraday", 0),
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
    /// "Adjust": the pick's shares with your %, re-run as your picks at your weights (0.23).
    adjust: Entity<InputState>,
    /// Today's day trades, shown on the Intraday tab (0.24).
    day: Entity<crate::day_trade::DayTradeView>,
    /// The pools chosen; None until the user picks (the server's default).
    pools: Option<Vec<&'static str>>,
    days: usize,
    result: Option<Result<api::PlanAnswer, String>>,
    /// The choice whose orders and mountain are shown: the pick until another row is clicked.
    selected: Option<usize>,
    busy: bool,
    _task: Option<Task<()>>,
}

impl PlanView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut prefs = crate::settings::get(cx).clone();
        // Screenshots: GM_DESKTOP_MAX_LOSS sets the loss limit.
        if let Some(m) = std::env::var("GM_DESKTOP_MAX_LOSS")
            .ok()
            .and_then(|m| m.parse().ok())
        {
            prefs.max_loss = m;
        }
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
        let adjust = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Adjust: RELIANCE 40, ITC 60, then Re-run")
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
            adjust,
            day: cx.new(crate::day_trade::DayTradeView::new),
            pools: None,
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
        let mut picks = self.picks.read(cx).value().to_string();
        let weights = self.adjust.read(cx).value().trim().to_string();
        let mut pools = self.pools.clone();
        // Adjusted weights come back as your picks at your weights.
        if !weights.is_empty() {
            for (s, _) in parse(&weights).unwrap_or_default() {
                let s = s.trim_end_matches(".NS").to_string();
                if !picks.to_ascii_uppercase().split(',').any(|p| p.trim() == s) {
                    picks = if picks.trim().is_empty() {
                        s
                    } else {
                        format!("{picks},{s}")
                    };
                }
            }
            if let Some(p) = &mut pools
                && !p.contains(&"picks")
            {
                p.push("picks");
            }
        }
        let ask = api::PlanAsk {
            amount,
            days: self.days,
            max_loss,
            goal,
            picks,
            pools,
            weights,
        };
        self.busy = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = api::plan(ask).await;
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
    futures: &str,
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
                            format!("Of {futures} that make money"),
                            cx,
                        ))
                        .child(crate::ui::stat_tile(
                            signed(pick.worst_5_avg),
                            format!("Average of the worst 5% of {futures}"),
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
                "Say how much, for how long, the most you can stand to lose and, if you like, how much you want to make. Each choice is played out 10,000 times on real days from the past two years, all holdings on the same days so they move together as they did, in whole units, after every charge. Today's leans decide which shares are offered (a momentum share must lean Buy now; news is context) and are shown beside each; the odds give every holding the market's long-run growth, because nothing tested shows one share beats another.",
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
        let effective = self
            .pools
            .clone()
            .unwrap_or_else(|| default_pools(self.days));
        let pools = h_flex()
            .gap_1()
            .mt_2()
            .flex_wrap()
            .items_center()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Choose from: the overnight fund and"),
            )
            .children(POOLS.iter().map(|&(key, label)| {
                let on = effective.contains(&key);
                Button::new(SharedString::from(format!("pool-{key}")))
                    .label(label)
                    .compact()
                    .when(on, |b| b.primary())
                    .when(!on, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut p = this
                            .pools
                            .clone()
                            .unwrap_or_else(|| default_pools(this.days));
                        if let Some(i) = p.iter().position(|k| *k == key) {
                            p.remove(i);
                        } else {
                            p.push(key);
                        }
                        this.pools = Some(p);
                        this.run(cx);
                    }))
            }));
        let adjust = h_flex()
            .gap_2()
            .mt_2()
            .items_center()
            .child(
                Button::new("plan-adjust")
                    .label("Adjust the pick's shares")
                    .compact()
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(Ok(a)) = &this.result {
                            let text = weights_of(&a.plan.options[a.plan.pick]);
                            this.adjust
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                    })),
            )
            .child(
                div()
                    .w(crate::tokens::INPUT_L)
                    .child(Input::new(&self.adjust)),
            )
            .child(
                Button::new("plan-rerun")
                    .label("Re-run")
                    .compact()
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
            );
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
            // The limit as a share of the money (0.29): under about 5%, only cash fits.
            .children({
                let num = |e: &Entity<InputState>| -> f64 {
                    e.read(cx)
                        .value()
                        .replace([',', '₹', ' '], "")
                        .parse()
                        .unwrap_or(0.0)
                };
                let (a, m) = (num(&self.amount), num(&self.max_loss));
                (a > 0.0 && m >= 0.0).then(|| {
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("({:.0}% of it)", m / a * 100.0))
                })
            })
            // A label stays with its box when the row wraps.
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().child("I want to make ₹"))
                    .child(
                        div()
                            .w(crate::tokens::INPUT_S)
                            .child(Input::new(&self.goal)),
                    ),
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
                    .when(!how_first(), |d| {
                        d.child(plan_view(
                            &a.plan,
                            selected,
                            muted,
                            border,
                            good,
                            bad,
                            &a.method,
                            &if a.intraday {
                                format!("{} past days", a.history_days)
                            } else {
                                "10,000 futures".to_string()
                            },
                            cx,
                        ))
                        // What the period means, then the better choice beyond the limit, then the
                        // overnight funds by name when cash is the pick (0.29).
                        .children(
                            a.period
                                .as_ref()
                                .map(|w| div().mt_3().text_sm().child(w.clone())),
                        )
                        .children(
                            a.best_outside
                                .as_ref()
                                .and_then(|b| b["words"].as_str())
                                .map(|w| {
                                    div()
                                        .mt_2()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(w.to_string())
                                }),
                        )
                        .children(
                            a.cash_funds
                                .as_ref()
                                .filter(|_| a.plan.options[a.plan.pick].name.starts_with("Park it"))
                                .and_then(|c| c["words"].as_str())
                                .map(|w| {
                                    div()
                                        .mt_2()
                                        .text_sm()
                                        .text_color(muted)
                                        .child(w.to_string())
                                }),
                        )
                    })
                    .child(how_view(&a, muted, cx))
                    .children(
                        a.fan
                            .as_ref()
                            .filter(|f| selected == a.plan.pick && !f.is_empty())
                            .map(|f| fan_view(f, &a.plan.options[selected], &a, muted, pal)),
                    )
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
        // Screenshots: GM_DESKTOP_SECTION=how starts at "How this plan was chosen".
        if how_first() {
            return v_flex().w_full().child(body);
        }
        v_flex()
            .w_full()
            .child(header)
            .child(periods)
            // A day trade starts with today's picks; the plan below tests the past.
            .when(self.days == 0, |d| d.child(self.day.clone()))
            .child(pools)
            .child(controls)
            .child(adjust)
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
pub fn orders(
    o: &Outcome,
    sell_by: Option<&str>,
    prices_as_of: Option<&str>,
    intraday: bool,
) -> Vec<String> {
    let when = match sell_by {
        _ if intraday => "by 15:20 IST the same day, as an intraday (MIS) order".to_string(),
        Some(d) => format!("around {}", day(d)),
        None => "at the end of the period".to_string(),
    };
    let mut out = Vec::new();
    for b in &o.bought {
        if b.symbol.starts_with("AMFI:") {
            out.push(format!(
                "Invest {} in {} ({:.3} units); redeem it {}. It has no stop: its value only grows.",
                fmt::money(b.amount, "INR"),
                b.name,
                b.units,
                if intraday {
                    "the next working day (a fund is bought and sold at the day's price)"
                } else {
                    &when
                }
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
    if let (Some(_), Some(c)) = (o.stop, o.stopped_chance)
        && intraday
    {
        note.push_str(&format!(
            " The stop was reached on {:.0}% of past days (the day's low at or below it).",
            c * 100.0
        ));
    } else if let (Some(_), Some(c)) = (o.stop, o.stopped_chance) {
        note.push_str(&format!(
            " The stop sold before the end in {:.0}% of the 10,000 futures. It was tested on each day's close: a stop that triggers during the day usually sells nearer its price, and a gap can sell below it.",
            c * 100.0
        ));
    }
    out.push(note);
    out
}

fn how_first() -> bool {
    std::env::var("GM_DESKTOP_SECTION").as_deref() == Ok("how")
}

/// "How this plan was chosen" (0.23): the server's steps with this plan's numbers, and for a day
/// trade what intraday trading has done here.
fn how_view(a: &api::PlanAnswer, muted: gpui_kit::Hsla, cx: &App) -> impl IntoElement {
    crate::ui::card(cx)
        .mt_4()
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child("How this plan was chosen"),
        )
        .children(a.how.iter().map(|l| div().text_sm().child(l.clone())))
        .children(a.evidence.as_ref().map(|e| {
            div()
                .mt_1()
                .text_sm()
                .text_color(muted)
                .child(format!("What day trading has done here: {e}"))
        }))
}

/// Money lost at the stop: each traded holding sold `stop` under what was paid, plus costs.
pub(crate) fn stop_loss(o: &Outcome) -> Option<f64> {
    let traded: f64 = o
        .bought
        .iter()
        .filter(|b| !b.symbol.starts_with("AMFI:"))
        .map(|b| b.amount)
        .sum();
    o.stop.map(|s| -(s * traded) - o.costs)
}

/// The pick along the way (0.23): the middle half and 90% of futures by day, the typical path,
/// break-even, the stop's loss and the day to sell by.
fn fan_view(
    fan: &[gm_domain::analysis::planner::FanPoint],
    o: &Outcome,
    a: &api::PlanAnswer,
    muted: gpui_kit::Hsla,
    pal: crate::tokens::Palette,
) -> impl IntoElement {
    use gpui_kit::{Bounds, canvas, fill, point};
    let fan = fan.to_vec();
    let stop = stop_loss(o);
    let last_day = fan.last().map_or(1, |f| f.day).max(1) as f32;
    let lo = fan
        .iter()
        .map(|f| f.p[0])
        .chain(stop)
        .fold(0.0f64, f64::min);
    let hi = fan.iter().map(|f| f.p[4]).fold(0.0f64, f64::max);
    let span = (hi - lo).max(1.0);
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    let end = fan.last().map(|f| f.p).unwrap_or_default();
    v_flex()
        .w_full()
        .mt_4()
        .gap_1()
        .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
            "{} over the {} trading days",
            o.name,
            last_day as usize
        )))
        .child(div().text_sm().text_color(muted).child(format!(
            "Your result after costs if you sold on each day, in 10,000 futures: the darker band holds the middle half, the lighter one 90%, the line the typical result. By day {} the middle half is {} to {}{}.{}",
            last_day as usize,
            rs(end[1]),
            rs(end[3]),
            a.sell_by.as_deref().map_or(String::new(), |d| format!(" (sell by {})", crate::plan::day(d))),
            stop.map_or(String::new(), |s| format!(" The red line is the stop: if it is hit you lose about {}.", rs(s)))
        )))
        .child(
            div().h(crate::tokens::MOUNTAIN_H).w_full().child(
                canvas(
                    |_, _, _| {},
                    move |b, _, window, _| {
                        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
                        let x = |d: usize| d as f32 / last_day;
                        let y = |v: f64| ((hi - v) / span) as f32;
                        let line = |k: usize| -> Vec<(f32, f32)> {
                            std::iter::once((0.0, y(0.0)))
                                .chain(fan.iter().map(|f| (x(f.day), y(f.p[k]))))
                                .collect()
                        };
                        crate::futures::paint_band(b, &line(4), &line(0), pal.fan_outer, window);
                        crate::futures::paint_band(b, &line(3), &line(1), pal.fan_inner, window);
                        let flat = |v: f64, color, window: &mut gpui_kit::Window| {
                            let at = b.origin.y + b.size.height * y(v);
                            window.paint_quad(fill(
                                Bounds::from_corners(
                                    point(b.origin.x, at),
                                    point(b.origin.x + b.size.width, at + crate::tokens::LINE_THIN),
                                ),
                                color,
                            ));
                        };
                        flat(0.0, pal.zero, window);
                        if let Some(s) = stop {
                            flat(s, pal.down, window);
                        }
                        crate::futures::paint_line(b, &line(2), crate::tokens::LINE_BOLD, pal.path, window);
                        let _ = (w, h);
                    },
                )
                .size_full(),
            ),
        )
        .child(
            h_flex()
                .w_full()
                .text_xs()
                .text_color(muted)
                .child(div().flex_1().child("Today"))
                .child(format!(
                    "Day {}{}",
                    last_day as usize,
                    a.sell_by.as_deref().map_or(String::new(), |d| format!(" · sell by {}", crate::plan::day(d)))
                )),
        )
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
                    "Results after costs in {}: {}% make money; the most likely result is about {} and the typical one {}.{} Hover a bar for its band; click another choice above to see its own.",
                    if a.intraday { format!("{} past sessions", a.history_days) } else { "10,000 futures".to_string() },
                    (o.profit_chance * 100.0).round(),
                    rs(gm_domain::analysis::plain::most_likely(&o.percentiles).unwrap_or(o.median)),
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
            orders(o, a.sell_by.as_deref(), a.prices_as_of.as_deref(), a.intraday)
                .into_iter()
                .enumerate()
                .map(|(k, l)| div().text_sm().child(format!("{}. {l}", k + 1))),
        )
}

/// Adjusted weights pasted as "RELIANCE.NS 10, TCS.NS 5" or one per line → [(symbol, quantity)].
pub fn parse(text: &str) -> Result<Vec<(String, f64)>, String> {
    let out: Vec<(String, f64)> = text
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut it = p.split_whitespace();
            let (Some(s), Some(q), None) = (it.next(), it.next(), it.next()) else {
                return Err(format!(
                    "\"{p}\": write a symbol and a quantity, like RELIANCE.NS 10"
                ));
            };
            let q: f64 = q
                .replace(',', "")
                .parse()
                .map_err(|_| format!("\"{p}\": the quantity isn't a number"))?;
            Ok((s.to_ascii_uppercase(), q))
        })
        .collect::<Result<_, _>>()?;
    if out.is_empty() {
        return Err("Paste at least one holding, like RELIANCE.NS 10".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_holdings_are_read_or_refused_with_a_reason() {
        assert_eq!(
            parse("reliance.ns 10, TCS.NS 5\nAAPL 2.5").unwrap(),
            vec![
                ("RELIANCE.NS".into(), 10.0),
                ("TCS.NS".into(), 5.0),
                ("AAPL".into(), 2.5)
            ]
        );
        assert!(
            parse("RELIANCE.NS")
                .unwrap_err()
                .contains("a symbol and a quantity")
        );
        assert!(
            parse("RELIANCE.NS ten")
                .unwrap_err()
                .contains("isn't a number")
        );
        assert!(parse("  ").unwrap_err().contains("at least one"));
    }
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
        let lines = orders(&o, Some("2026-12-31"), Some("2026-12-02"), false);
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
        // A day trade sells the same day, and its stop is read from the day's low.
        let mut day_trade = o.clone();
        day_trade.stopped_chance = Some(0.3);
        let dt = orders(&day_trade, None, None, true);
        assert_eq!(
            dt[2],
            "Sell whatever is left by 15:20 IST the same day, as an intraday (MIS) order."
        );
        assert!(
            dt.last().unwrap().contains("reached on 30% of past days"),
            "{dt:#?}"
        );
        assert!(lines[3].starts_with("₹292 stays in cash"));
        let note = lines.last().unwrap();
        assert!(
            note.contains("the app never places orders")
                && note.contains("close of Wed 2 Dec 2026"),
            "{note}"
        );
        assert!(note.contains("sold before the end in 18%"), "{note}");
        // Held to the end: no stop line, and a fund is redeemed, never stopped.
        let held = orders(&outcome("x", vec![etf()], None), None, None, false);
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
            false,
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
            period: None,
            best_outside: None,
            cash_funds: None,
            skipped_picks: vec![serde_json::json!({"symbol": "ZOMATO", "why": "no longer trades"})],
            prices_as_of: Some("2026-12-02".into()),
            sell_by: Some("2026-12-31".into()),
            fan: Some(
                (1..=21)
                    .map(|d| gm_domain::analysis::planner::FanPoint {
                        day: d,
                        p: [-300.0, -100.0, 50.0, 200.0, 400.0].map(|v| v * d as f64 / 21.0),
                    })
                    .collect(),
            ),
            how: vec!["1. Candidates".into(), "5. The pick".into()],
            intraday: false,
            evidence: None,
            history_days: 500,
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
            // Adjust fills in the pick's shares with their % of the money.
            window.click("plan-adjust", cx);
            assert_eq!(view.read(cx).adjust.read(cx).value().as_ref(), "");
            view.update(cx, |v, _| {
                v.result.as_mut().unwrap().as_mut().unwrap().plan.pick = 1
            });
            window.click("plan-adjust", cx);
            assert_eq!(
                view.read(cx).adjust.read(cx).value().as_ref(),
                "NIFTYBEES 100"
            );
            // Choosing a pool starts from the default and adds it; Intraday is a period.
            window.click("pool-five_star", cx);
            assert_eq!(
                view.read(cx).pools.as_deref(),
                Some(&["etfs", "picks", "five_star"][..])
            );
            window.click("days-0", cx);
            assert_eq!(view.read(cx).days, 0);
            window.render_frame(cx);
        })
        .unwrap();
    }

    #[test]
    fn weights_and_the_stop_loss_in_rupees() {
        let mut o = outcome("x", vec![etf()], Some(0.05));
        assert_eq!(weights_of(&o), "NIFTYBEES 100");
        let spent = etf().amount;
        assert!((stop_loss(&o).unwrap() - (-(0.05 * spent) - o.costs)).abs() < 1e-9);
        o.stop = None;
        assert_eq!(stop_loss(&o), None);
        assert_eq!(default_pools(21), ["etfs", "picks"]);
        assert_eq!(default_pools(0), ["buy_now", "picks"]);
        assert_eq!(default_pools(250), ["etfs", "picks", "momentum"]);
    }
}
