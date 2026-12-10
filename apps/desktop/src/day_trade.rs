//! "Day trade today" (0.24, #313): the shares to day-trade today, each with its orders and live
//! result, how they were picked and what this trade has done. Shown on Today and on Plan's
//! Intraday tab.
use gm_domain::analysis::day_trade::State;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::{
    Context, FontWeight, IntoElement, ParentElement as _, Render, Styled as _, Task, Window, div,
};

use crate::{api, fmt};

/// While NSE is open the picks are fetched every this long (their prices move); otherwise less.
const LIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
const IDLE_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

pub struct DayTradeView {
    answer: Option<Result<api::DayTrade, String>>,
    _poll: Task<()>,
}

impl DayTradeView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            answer: None,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    let got = api::day_trade().await;
                    let open = matches!(&got, Ok(d) if d.status == "open");
                    let Ok(()) = this.update(cx, |v, cx| {
                        // A failed refresh keeps the last answer.
                        if got.is_ok() || v.answer.is_none() {
                            v.answer = Some(got);
                        }
                        cx.notify();
                    }) else {
                        return;
                    };
                    cx.background_executor()
                        .timer(if open { LIVE_EVERY } else { IDLE_EVERY })
                        .await;
                }
            }),
        }
    }
}

fn rs(v: f64) -> String {
    format!(
        "{}{}",
        if v >= 0.0 { "+" } else { "−" },
        fmt::money(v.abs(), "INR")
    )
}

/// What the card says at the top: how the shares were picked today, or when they will be.
pub fn headline(d: &api::DayTrade) -> String {
    let n = d.picks.len();
    let gap = format!("{:.0}%", d.rule.gap * 100.0);
    match d.status.as_str() {
        "open" | "closed" if n == 0 && !d.solo.is_empty() => format!(
            "No day trade today: {} opened 2% or more lower, but on their own. Only {:.0}% of the {} most traded shares opened 1% lower; a market-wide gap-down needs 30%. Shares that gapped down alone kept falling (by 0.10% more by 10:15, over 2 years).",
            d.solo.iter().take(3).map(|s| format!("{} ({})", s.name, fmt::pct(s.gap))).collect::<Vec<_>>().join(", "),
            d.breadth * 100.0,
            d.scanned
        ),
        "open" | "closed" if n == 0 => format!(
            "None of the {} most traded NSE shares opened {gap} or more below yesterday's close today, so there is no day trade. Keep the money for tomorrow.",
            d.scanned
        ),
        "open" => format!(
            "{n} of the {} most traded NSE shares opened {gap} or more below yesterday's close. Each is bought at {}, sold at its stop or by {}.",
            d.scanned, d.rule.entry, d.rule.exit
        ),
        "closed" => format!("Today's {n} picks, sold by {}:", d.rule.exit),
        "no_session" => "NSE is closed today. The next scan is at 09:21 IST on the next trading day.".into(),
        _ if n > 0 => format!(
            "The next scan is at 09:21 IST. The last session's picks{}:",
            d.picks[0].date.as_deref().map_or(String::new(), |x| format!(" ({x})"))
        ),
        _ => "The next scan is at 09:21 IST on a trading day: the shares to day-trade appear here then.".into(),
    }
}

/// The orders for one pick, and where it stands.
pub fn pick_lines(p: &api::DayPick, rule: &api::DayRule) -> (String, String) {
    let o = &p.order;
    let orders = format!(
        "Buy {} at about ₹{} ({}) at {} · stop-loss ₹{} (you lose about {} if it is hit) · sell by {} (intraday, MIS). It opened {} from yesterday's ₹{}.",
        o.shares,
        fmt::price(o.entry),
        fmt::money(o.amount, "INR"),
        rule.entry,
        fmt::price(o.stop),
        fmt::money(o.loss_at_stop, "INR"),
        rule.exit,
        fmt::pct(o.gap),
        fmt::price(o.prev_close),
    );
    let now = match &p.progress {
        None => "Waiting for its 09:20 price.".to_string(),
        Some(g) => {
            let money = rs(g.result * o.amount);
            match g.state {
                State::Open => format!(
                    "Now ₹{}: {} after costs ({money}). Lowest since the buy ₹{}.",
                    fmt::price(g.price),
                    fmt::pct(g.result),
                    fmt::price(g.low_since)
                ),
                State::Stopped => format!(
                    "Sold at the stop, ₹{}: {} after costs ({money}).",
                    fmt::price(g.price),
                    fmt::pct(g.result)
                ),
                State::Closed => format!(
                    "Sold at {}, ₹{}: {} after costs ({money}).",
                    rule.exit,
                    fmt::price(g.price),
                    fmt::pct(g.result)
                ),
            }
        }
    };
    (orders, now)
}

/// How the picks are made and what this trade has done, with the study's numbers.
pub fn how(d: &api::DayTrade) -> Vec<String> {
    let r = &d.rule;
    let mut out = vec![format!(
        "How: at {} every one of the {} most traded NSE shares that opened {:.0}% or more below yesterday's close is bought, with a stop-loss {:.0}% under the buy, and sold by {} if the stop isn't hit. Each is sized so the stop loses {:.1}% of {}.",
        r.entry,
        r.universe,
        r.gap * 100.0,
        r.stop * 100.0,
        r.exit,
        r.risk * 100.0,
        fmt::money(r.capital, "INR"),
    )];
    if let Some(s) = &d.study.at_0920 {
        let f = |k: &str| s[k].as_f64().unwrap_or(0.0);
        out.push(format!(
            "What it has done: on Yahoo's 5-minute bars, {} such trades over the last {} sessions made {} on average after {:.3}% costs, and {:.0}% of them made money. That is not a proven edge (t {:.1}; 2 or more would be).",
            f("trades") as u64,
            f("days") as u64,
            fmt::pct(f("mean")),
            r.cost * 100.0,
            f("win") * 100.0,
            f("t"),
        ));
    }
    out.push("Why this one: of 13 day-trade rules tested on NSE's files since 2015, it is the only one that kept a profit at a price you could actually get, and only when much of the market opened lower too: on 24 such days over 2 years it made +0.84% a trade at the first trade with the stop. A share that gaps down on its own kept falling, so it is shown but not picked. Shorting shares that opened higher lost money, so no short is offered.".into());
    out.push(if d.record.picks == 0 {
        "Its record here starts with the first session it runs: every pick is kept and scored after the close.".into()
    } else {
        format!(
            "Its record here since {}: {} picks, {:.0}% made money, {} on average after costs.",
            d.record.since.as_deref().unwrap_or("the start"),
            d.record.picks,
            d.record.won * 100.0,
            fmt::pct(d.record.mean)
        )
    });
    out
}

impl Render for DayTradeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, up, down) = (
            t.muted_foreground,
            crate::tokens::palette(cx).up,
            crate::tokens::palette(cx).down,
        );
        let card = crate::ui::card(cx).mt_4();
        let title = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Day trade today"),
            )
            .child(
                div()
                    .px_2()
                    .rounded_md()
                    .border(crate::tokens::OUTLINE_W)
                    .border_color(muted)
                    .text_xs()
                    .text_color(muted)
                    .child("Experimental: not a proven edge"),
            );
        let d = match &self.answer {
            None => {
                return card.child(title).child(
                    div()
                        .text_color(muted)
                        .child("Looking for today's day trades…"),
                );
            }
            Some(Err(e)) => {
                return card
                    .child(title)
                    .child(div().text_color(muted).child(e.clone()));
            }
            Some(Ok(d)) => d.clone(),
        };
        card.child(title)
            .child(div().child(headline(&d)))
            .children(d.picks.iter().map(|p| {
                let (orders, now) = pick_lines(p, &d.rule);
                let color = match &p.progress {
                    Some(g) if g.result >= 0.0 => up,
                    Some(_) => down,
                    None => muted,
                };
                v_flex()
                    .gap_0p5()
                    .pt_2()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{} ({})", p.name, p.symbol)),
                    )
                    .child(div().text_sm().child(orders))
                    .child(
                        div()
                            .text_sm()
                            .text_color(crate::tokens::ink(color, cx))
                            .child(now),
                    )
            }))
            .children(
                how(&d)
                    .into_iter()
                    .map(|l| div().text_sm().text_color(muted).child(l)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: &str, picks: Vec<api::DayPick>) -> api::DayTrade {
        serde_json::from_value::<api::DayTrade>(serde_json::json!({
            "status": status, "scanned": 150, "picks": [],
            "rule": {"gap": 0.02, "stop": 0.01, "universe": 150, "entry": "09:20", "exit": "15:20",
                     "capital": 1_000_000.0, "risk": 0.006, "cost": 0.00126},
            "study": {"at_0920": {"trades": 270, "days": 55, "win": 0.34, "mean": 0.0017, "t": 0.88}},
            "record": {"since": null, "picks": 0, "won": 0.0, "mean": 0.0},
        }))
        .map(|mut d| {
            d.picks = picks;
            d
        })
        .unwrap()
    }

    fn pick(state: Option<(&str, f64)>) -> api::DayPick {
        serde_json::from_value(serde_json::json!({
            "symbol": "TATAMOTORS", "name": "Tata Motors",
            "order": {"prev_close": 100.0, "first_trade": 97.5, "gap": -0.025, "entry": 98.0,
                      "stop": 97.02, "shares": 6122, "amount": 599_956.0, "loss_at_stop": 6755.0},
            "progress": state.map(|(s, r)| serde_json::json!({"price": 99.0, "low_since": 97.6, "result": r, "state": s})),
        }))
        .unwrap()
    }

    #[test]
    fn a_pick_says_what_to_buy_the_stop_and_when_to_sell() {
        let d = answer("open", vec![pick(Some(("open", 0.0089)))]);
        assert!(
            headline(&d).starts_with("1 of the 150 most traded NSE shares opened 2% or more below")
        );
        let (orders, now) = pick_lines(&d.picks[0], &d.rule);
        assert!(
            orders.starts_with("Buy 6122 at about ₹98.00 (₹5,99,956) at 09:20 · stop-loss ₹97.02"),
            "{orders}"
        );
        assert!(orders.contains("sell by 15:20"), "{orders}");
        assert!(now.starts_with("Now ₹99.00: +0.89% after costs"), "{now}");
        let (_, stopped) = pick_lines(&pick(Some(("stopped", -0.01126))), &d.rule);
        assert!(stopped.starts_with("Sold at the stop"), "{stopped}");
        // The study's numbers and the honest label are always said.
        let h = how(&d).join(" ");
        assert!(
            h.contains("270 such trades over the last 55 sessions made +0.17%"),
            "{h}"
        );
        assert!(h.contains("not a proven edge (t 0.9"), "{h}");
        // No picks today says so plainly.
        assert!(headline(&answer("open", vec![])).contains("so there is no day trade"));
        assert!(headline(&answer("no_session", vec![])).starts_with("NSE is closed today"));
        // Gap-downs on their own are named, not picked.
        let mut alone = answer("open", vec![]);
        alone.breadth = 0.08;
        alone.solo = vec![api::SoloGap {
            symbol: "BEL".into(),
            name: "Bharat Electronics".into(),
            gap: -0.027,
        }];
        let h = headline(&alone);
        assert!(h.starts_with("No day trade today: Bharat Electronics (−2.70%) opened 2% or more lower, but on their own. Only 8% of the 150"), "{h}");
    }
}
