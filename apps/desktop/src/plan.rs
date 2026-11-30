//! Plan: "₹X for this long, losing at most ₹L: how should I hold it?" The server simulates each
//! real choice (an overnight fund, one ETF, NIFTY and gold, the momentum lean, your own picks)
//! with whole units and costs (`gm_domain::analysis::planner`); this screen shows the pick and why.
use gm_domain::analysis::planner::Plan;
use gpui_kit::component::{
    ActiveTheme,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div,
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
            busy: false,
            _task: None,
        };
        if std::env::var("GM_DESKTOP_SCREEN").as_deref() == Ok("plan") {
            v.run(cx);
        }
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

fn plan_view(
    p: &Plan,
    muted: gpui_kit::Hsla,
    border: gpui_kit::Hsla,
    good: gpui_kit::Hsla,
    bad: gpui_kit::Hsla,
    method: &str,
) -> impl IntoElement {
    let with_goal = p.options.iter().any(|o| o.goal_chance.is_some());
    let pick = &p.options[p.pick];
    let head = |s: &'static str, w: gpui_kit::Pixels| div().w(w).text_right().child(s);
    v_flex()
        .w_full()
        .mt_6()
        .child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child(format!("Do this: {}", pick.name)),
        )
        .child(div().w_full().mt_1().child(p.why.clone()))
        .child(div().w_full().mt_2().child(format!(
                "Buy: {}{}. Costs to buy and sell: {}.",
                pick.bought
                    .iter()
                    .map(|b| if b.symbol.starts_with("AMFI:") {
                        format!(
                            "{} ({:.3} units, {})",
                            b.name,
                            b.units,
                            fmt::money(b.amount, "INR")
                        )
                    } else {
                        format!(
                            "{} × {} ({})",
                            b.units,
                            b.symbol,
                            fmt::money(b.amount, "INR")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", "),
                if pick.cash_left >= 1.0 {
                    format!("; {} stays in cash", fmt::money(pick.cash_left, "INR"))
                } else {
                    String::new()
                },
                fmt::money(pick.costs, "INR"),
            )))
        // The table keeps its columns and scrolls sideways in a narrow panel; the text wraps.
        .child(
            div().id("plan-table").w_full().overflow_x_scroll().child(
                v_flex()
                    .min_w(crate::tokens::TABLE_MIN)
                    .child(
                        h_flex()
                            .w_full()
                            .mt_4()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .text_sm()
                            .text_color(muted)
                            .child(div().flex_1().min_w_0().child("Every choice, after costs"))
                            .child(head("Typical", crate::tokens::COL_NUM_L))
                            .child(head("90% between", crate::tokens::COL_NAME))
                            .child(head("Profit in", crate::tokens::COL_NUM))
                            .child(head("Worst 5% average", crate::tokens::COL_MONEY))
                            .child(head("Costs", crate::tokens::COL_NUM_S))
                            .child(head("Within limit", crate::tokens::COL_NUM_L))
                            .when(with_goal, |r| {
                                r.child(head("Reaches goal", crate::tokens::COL_NUM_L))
                            }),
                    )
                    .children(p.options.iter().enumerate().map(|(i, o)| {
                        h_flex()
                            .w_full()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .when(i == p.pick, |r| r.font_weight(FontWeight::BOLD))
                            .child(div().flex_1().min_w_0().truncate().child(o.name.clone()))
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
                                    .child(format!("{:.0} of 100", o.profit_chance * 100.0)),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_MONEY)
                                    .text_right()
                                    .child(signed(o.worst_5_avg)),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_S)
                                    .text_right()
                                    .child(fmt::money(o.costs, "INR")),
                            )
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
                                        .child(format!("{:.0} of 100", c * 100.0)),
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
        let theme = cx.theme();
        let (muted, border, good, bad, danger) = (
            theme.muted_foreground,
            theme.border,
            theme.success,
            theme.danger,
            theme.danger,
        );
        let header = v_flex()
            .w_full()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Plan"))
            .child(div().w_full().text_sm().text_color(muted).child(
                "Say how much, for how long, the most you can stand to lose and, if you like, how much you want to make. Each real choice is played out 10,000 times on the past two years' days (all holdings on the same days, so they move together as they did), in whole units, after every charge. Nothing here forecasts direction: every holding is given the market's long-run growth.",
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
                div()
                    .w_full()
                    .child(plan_view(&a.plan, muted, border, good, bad, &a.method))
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
