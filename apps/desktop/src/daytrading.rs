//! Day trading (0.31): every short-term rule in one screen, by timeframe, always with something
//! true to show. While a market trades: today's signals. When it is closed: the last session's
//! signals and how each ended. Always: what the tests found and the live record. Nothing here is
//! a proven edge; the screen opens with SEBI's figures (`/api/v1/daytrading`).
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div, prelude::FluentBuilder as _,
};

use crate::{api, day_trade::DayTradeView, tokens, ui};

/// The tabs: label and what they draw from.
pub const TABS: [(&str, &str); 7] = [
    ("m5", "5 minutes"),
    ("m15", "15 minutes"),
    ("m30", "30 minutes"),
    ("h1", "1 hour"),
    ("h4", "4 hours"),
    ("day", "Open to close"),
    ("m1", "1 minute"),
];

pub struct DayTradingView {
    data: Option<serde_json::Value>,
    tab: &'static str,
    day: Entity<DayTradeView>,
    _task: Task<()>,
}

impl DayTradingView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            data: None,
            tab: "m5",
            day: cx.new(DayTradeView::new),
            // Signals move every 5 minutes: asked again every minute.
            _task: cx.spawn(async move |this, cx| {
                loop {
                    let v = api::daytrading().await.ok();
                    if this
                        .update(cx, |e, cx| {
                            e.data = v;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(60))
                        .await;
                }
            }),
        }
    }
}

/// The verdict of one tested row, in words.
fn verdict(r: &serde_json::Value) -> &'static str {
    match (r["passes"] == true, r["t"].as_f64().unwrap_or(0.0)) {
        (true, _) => "a clear edge",
        (false, t) if t <= -2.0 => "lost reliably",
        _ => "within chance",
    }
}

/// Against random entries, in a word.
fn placebo_word(r: &serde_json::Value) -> String {
    let vs = r["beats_placebo_t"].as_f64().unwrap_or(0.0);
    if vs >= 2.0 {
        "better"
    } else if vs <= -2.0 {
        "worse"
    } else {
        "the same"
    }
    .to_string()
}

/// Today's structure setups for one pair of timeframes.
fn structure_live(d: &serde_json::Value, pair: &str) -> Vec<String> {
    d["structure"]["live"]
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(_, rows)| rows.as_array().cloned().unwrap_or_default())
        .flat_map(|row| {
            row["reads"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r["pair"] == pair)
                .filter_map(move |r| crate::experimental::structure_setup(&row, &r))
        })
        .collect()
}

/// The tests for a tab as table rows: market, rule, trades, average after costs, made money,
/// verdict, against random entries.
pub fn test_rows(d: &serde_json::Value, tab: &str) -> Vec<[String; 7]> {
    let pct = |x: f64| format!("{:+.3}%", x * 100.0);
    let mut out = Vec::new();
    for r in d["intraday"]["study"]["rows"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let rule = r["rule"].as_str().unwrap_or("");
        let mine = match tab {
            "m30" => rule.contains("30 minutes"),
            "m5" => !rule.contains("30 minutes"),
            _ => false,
        };
        if mine {
            out.push([
                r["market"].as_str().unwrap_or("").to_string(),
                format!(
                    "{rule}, {}",
                    if r["side"] == "long" {
                        "buy"
                    } else {
                        "sell short"
                    }
                ),
                r["trades"].to_string(),
                pct(r["mean"].as_f64().unwrap_or(0.0)),
                format!("{:.0}%", r["win"].as_f64().unwrap_or(0.0) * 100.0),
                verdict(r).to_string(),
                "–".to_string(),
            ]);
        }
    }
    let bars = match tab {
        "m5" => "5m",
        "m15" => "15m",
        "m30" => "30m",
        "h1" => "1h",
        "h4" => "4h",
        "m1" => "1m",
        _ => "",
    };
    for r in d["indicators"]["study"]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["bars"] == bars)
    {
        out.push([
            r["market"].as_str().unwrap_or("").to_string(),
            format!(
                "{}, {}",
                r["rule"].as_str().unwrap_or(""),
                r["side"].as_str().unwrap_or("")
            ),
            r["trades"].to_string(),
            pct(r["mean"].as_f64().unwrap_or(0.0)),
            format!("{:.0}%", r["win"].as_f64().unwrap_or(0.0) * 100.0),
            verdict(r).to_string(),
            placebo_word(r),
        ]);
    }
    let pair = match tab {
        "m5" => "1h→5m",
        "m15" => "4h→15m",
        "h1" => "daily→1h",
        _ => "",
    };
    for r in d["structure"]["study"]["rows"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if pair.is_empty() || r["pair"] != pair {
            continue;
        }
        out.push([
            r["market"].as_str().unwrap_or("").to_string(),
            format!(
                "Structure {pair}, 1:{}, {}",
                r["target"],
                r["management"].as_str().unwrap_or("")
            ),
            r["trades"].to_string(),
            pct(r["mean"].as_f64().unwrap_or(0.0)),
            format!("{:.0}%", r["win"].as_f64().unwrap_or(0.0) * 100.0),
            verdict(r).to_string(),
            placebo_word(r),
        ]);
    }
    out
}

/// The signals for a tab: today's while a market trades, otherwise the last session's with
/// results. (heading, lines)
pub fn signal_lines(d: &serde_json::Value, tab: &str) -> (String, Vec<String>) {
    let sign = |x: f64| format!("{:+.2}%", x * 100.0);
    match tab {
        "m5" | "m30" => {
            let want = |rule: &str| if tab == "m30" { rule.contains("30 minutes") } else { !rule.contains("30 minutes") };
            let mut live: Vec<String> = d["intraday"]["live"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(m, rows)| {
                    rows.as_array().cloned().unwrap_or_default().into_iter().map(move |r| (m.clone(), r))
                })
                .filter(|(_, r)| want(r["rule"].as_str().unwrap_or("")))
                .map(|(m, r)| crate::experimental::intraday_signal(&r, &m))
                .collect();
            if tab == "m5" {
                live.extend(structure_live(d, "1h→5m"));
            }
            if !live.is_empty() {
                return ("Today's signals".to_string(), live);
            }
            let mut lines = Vec::new();
            let mut date = String::new();
            for (market, s) in d["intraday"]["last_session"].as_object().into_iter().flatten() {
                date = s["date"].as_str().unwrap_or("").to_string();
                for r in s["rows"].as_array().into_iter().flatten().filter(|r| want(r["rule"].as_str().unwrap_or(""))) {
                    lines.push(format!(
                        "{market} · {} · {} · {}: in at {:.2}, stop {:.2}; ended {} after costs{}.",
                        r["name"].as_str().or(r["symbol"].as_str()).unwrap_or(""),
                        r["rule"].as_str().unwrap_or(""),
                        if r["side"] == "long" { "buy" } else { "sell short" },
                        r["entry"].as_f64().unwrap_or(0.0),
                        r["stop"].as_f64().unwrap_or(0.0),
                        sign(r["so_far"].as_f64().unwrap_or(0.0)),
                        if r["stopped"] == true { ", stopped out" } else { "" }
                    ));
                }
            }
            if lines.is_empty() {
                ("No session yet: signals appear here while NSE, the US or currencies trade.".to_string(), lines)
            } else {
                (format!("Markets closed. The last session ({date}):"), lines)
            }
        }
        "h1" => {
            let live = structure_live(d, "daily→1h");
            if !live.is_empty() {
                return ("Today's setups".to_string(), live);
            }
            let lines: Vec<String> = d["structure"]["last_session"]
                .as_object()
                .into_iter()
                .flatten()
                .flat_map(|(market, s)| {
                    let date = s["date"].as_str().unwrap_or("").to_string();
                    s["rows"].as_array().cloned().unwrap_or_default().into_iter().map(move |r| {
                        format!(
                            "{market} · {} ({date}): ended {} after costs, 1:2 target with half at 1:1.",
                            r["symbol"].as_str().unwrap_or(""),
                            sign(r["ret"].as_f64().unwrap_or(0.0))
                        )
                    })
                })
                .collect();
            if lines.is_empty() {
                ("No setup today; scored setups appear here after each session.".to_string(), lines)
            } else {
                ("Markets closed. The last scored setups:".to_string(), lines)
            }
        }
        "m15" | "h4" => (
            "No live signals on these bars: none of the rules tested on them beat chance after costs (below).".to_string(),
            Vec::new(),
        ),
        "m1" => (
            "No live signals on 1-minute bars: tested on five years of NSE minutes from Upstox, no rule beat costs at a price you can get (below). The one near miss, fading a gap at 09:15, only worked at the opening auction's price; a minute later it lost.".to_string(),
            Vec::new(),
        ),
        _ => (String::new(), Vec::new()),
    }
}

/// The owner's +10%-a-day question, answered from `bin/daily_target` (CHART-TO-QUANT §23):
/// a headline and one line per rule at 5× leverage on 5-minute bars, stopping the day at +10%
/// or -5%.
pub fn target_lines(d: &serde_json::Value) -> Option<(String, Vec<String>)> {
    let rows: Vec<&serde_json::Value> = d["daily_target"]["rows"]
        .as_array()?
        .iter()
        .filter(|r| r["leverage"] == 5 && r["down"] == 5 && r["bars"] == "5m")
        .collect();
    if rows.is_empty() {
        return None;
    }
    let lines = rows
        .iter()
        .map(|r| {
            let f = |k: &str| r[k].as_f64().unwrap_or(0.0);
            format!(
                "{}: +10% on {:.1}% of days; the average day {:+.2}% after costs; ₹1 lakh became {} after a typical year; it fell to half within a year in {:.0}% of years.",
                r["rule"].as_str().unwrap_or(""),
                f("hit_10") * 100.0,
                f("mean_day") * 100.0,
                crate::fmt::money(f("year_median_from_1l"), "INR"),
                f("chance_halved_in_a_year") * 100.0
            )
        })
        .collect();
    Some((
        "Can day trading make +10% a day? Not on five years of NSE data. Each of NSE's 100 most traded shares, traded all day with each rule at 5× (the most brokers allow), stopping at +10% or −5%:".to_string(),
        lines,
    ))
}

/// The live record for a tab, in one line.
pub fn record_line(d: &serde_json::Value, tab: &str) -> Option<String> {
    let rows = match tab {
        "m5" | "m30" => d["intraday"]["record"].as_array()?.clone(),
        "h1" => d["structure"]["record"].as_array()?.clone(),
        _ => return None,
    };
    let (n, sum, wins) = rows.iter().fold((0.0, 0.0, 0.0), |(n, s, w), r| {
        let k = r["trades"].as_f64().or(r["setups"].as_f64()).unwrap_or(0.0);
        (
            n + k,
            s + k * r["mean"].as_f64().unwrap_or(0.0),
            w + k * r["win"].as_f64().unwrap_or(0.0),
        )
    });
    // Judged by sessions, not trades (0.34): a rule is hidden once its own record lost reliably
    // over 10 sessions or more.
    let sessions = rows
        .iter()
        .filter_map(|r| r["sessions"].as_u64())
        .max()
        .unwrap_or(0);
    let hidden = rows
        .iter()
        .filter(|r| {
            r["sessions"].as_u64().unwrap_or(0) >= 10 && r["t"].as_f64().is_some_and(|t| t <= -2.0)
        })
        .count();
    let judged = if tab == "h1" || sessions == 0 {
        String::new()
    } else if sessions < 10 {
        format!(
            " {sessions} sessions so far: each rule is judged after 10, by its sessions, not its trades."
        )
    } else if hidden > 0 {
        format!(
            " Over {sessions} sessions, {hidden} rule{} lost reliably and {} hidden.",
            if hidden == 1 { "" } else { "s" },
            if hidden == 1 { "is" } else { "are" }
        )
    } else {
        format!(" Over {sessions} sessions, none lost reliably.")
    };
    (n > 0.0).then(|| {
        format!(
            "Live record so far: {} trades scored, {:+.2}% on average after costs, {:.0}% made money.{judged}",
            n as u64,
            sum / n * 100.0,
            wins / n * 100.0
        )
    })
}

impl Render for DayTradingView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.data.is_some() {
            crate::ready(window, cx, "daytrading");
        }
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let tab = self.tab;
        let mut page = v_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Day trading"),
            )
            .child(
                div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                    self.data
                        .as_ref()
                        .and_then(|d| d["warning"].as_str())
                        .unwrap_or("Loading…")
                        .to_string(),
                ),
            )
            .children(self.data.as_ref().and_then(target_lines).map(|(head, lines)| {
                ui::card(cx)
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(head))
                    .children(lines.into_iter().map(|l| div().text_sm().child(l)))
                    .child(div().text_xs().text_color(muted).child(
                        "The days that reach +10% come from rules that lose on average: stopping when ahead doesn't change the average, and leverage makes the losses arrive sooner. Large studies agree: under 1% of Taiwan's day traders earned reliably after fees (Barber et al. 2014); 97% of Brazil's who kept at it lost (Chague et al. 2019); 91% of India's F&O traders lost in FY25 (SEBI).",
                    ))
            }))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .children(TABS.iter().map(|(id, label)| {
                        let on = tab == *id;
                        Button::new(*id)
                            .label(*label)
                            .when(on, |b| b.primary())
                            .when(!on, |b| b.ghost())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.tab = id;
                                cx.notify();
                            }))
                    })),
            );
        if tab == "day" {
            return page.child(self.day.clone());
        }
        let Some(d) = &self.data else { return page };
        let (heading, lines) = signal_lines(d, tab);
        page = page
            .child(
                ui::card(cx)
                    .mt_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(heading))
                    .children(lines.into_iter().take(20).map(|l| div().text_sm().child(l))),
            )
            .children(record_line(d, tab).map(|l| div().text_sm().child(l)));
        let rows = test_rows(d, tab);
        if !rows.is_empty() {
            let head = [
                "Market",
                "Rule",
                "Trades",
                "Average after costs",
                "Made money",
                "Verdict",
                "Against random entries",
            ];
            let widths = [
                tokens::COL_NUM_S,
                tokens::COL_WIDE,
                tokens::COL_NUM_S,
                tokens::COL_NUM_L,
                tokens::COL_NUM,
                tokens::COL_NUM_L,
                tokens::COL_NUM_L,
            ];
            let row = |cells: [String; 7], bold: bool| {
                h_flex()
                    .w_full()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .when(bold, |d| d.text_xs().text_color(muted))
                    .children(
                        cells
                            .into_iter()
                            .zip(widths)
                            .map(|(c, w)| div().w(w).pr_2().child(c)),
                    )
            };
            page = page
                .child(div().mt_3().font_weight(FontWeight::SEMIBOLD).child("What the tests found"))
                .child(div().text_xs().text_color(muted).child(
                    "Each rule with each market's trading costs, on Yahoo's bars (the last 60 days, or 2 years for 1 and 4 hours) and, for \"NSE 2022–26\", five years of Upstox minutes for NSE's 100 most traded shares. A clear edge only if it holds in both halves of the data, beats random entries in the same trend, and beats chance by a wide margin.",
                ))
                .child(row(head.map(String::from), true))
                .children(rows.into_iter().map(|r| row(r, false)));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn closed_markets_show_the_last_session_and_the_tests() {
        let d = serde_json::json!({
            "intraday": {"live": {}, "last_session": {"NSE": {"date": "2026-12-11", "rows": [
                {"symbol": "A.NS", "name": "Aye", "rule": "Opening range, 15 minutes", "side": "long", "entry": 100.0, "stop": 99.0, "so_far": 0.004, "stopped": false},
                {"symbol": "B.NS", "rule": "Opening range, 30 minutes", "side": "short", "entry": 50.0, "stop": 51.0, "so_far": -0.01, "stopped": true}]}},
                "record": [{"trades": 10, "mean": 0.001, "win": 0.5}],
                "study": {"rows": [{"market": "NSE", "rule": "Opening range, 15 minutes", "side": "long", "trades": 100, "mean": -0.001, "win": 0.4, "t": -2.5, "passes": false}]}},
            "structure": {"live": {}, "last_session": {}, "record": [], "study": {"rows": [
                {"market": "US", "pair": "4h→15m", "target": 3, "management": "half at 1:1", "trades": 50, "mean": 0.0002, "win": 0.47, "t": 1.2, "passes": false, "beats_placebo_t": 2.4}]}},
        });
        let (head, lines) = super::signal_lines(&d, "m5");
        assert_eq!(head, "Markets closed. The last session (2026-12-11):");
        assert_eq!(
            lines,
            [
                "NSE · Aye · Opening range, 15 minutes · buy: in at 100.00, stop 99.00; ended +0.40% after costs."
            ]
        );
        let (_, thirty) = super::signal_lines(&d, "m30");
        assert!(
            thirty[0].contains("sell short") && thirty[0].ends_with("stopped out."),
            "{thirty:?}"
        );
        let rows = super::test_rows(&d, "m5");
        assert_eq!(rows[0][5], "lost reliably");
        let mut d = d;
        d["indicators"] = serde_json::json!({"study": {"rows": [{"market": "US", "bars": "4h",
            "rule": "RSI back from 30 or 70", "side": "buy", "trades": 1323, "mean": 0.0026, "win": 0.55,
            "t": 2.2, "passes": false, "beats_placebo_t": 2.1}]}});
        assert_eq!(
            super::test_rows(&d, "h4")[0],
            [
                "US",
                "RSI back from 30 or 70, buy",
                "1323",
                "+0.260%",
                "55%",
                "within chance",
                "better"
            ]
            .map(String::from)
        );
        assert!(super::signal_lines(&d, "h4").1.is_empty());
        let rows = super::test_rows(&d, "m15");
        assert_eq!(
            (rows[0][5].as_str(), rows[0][6].as_str()),
            ("within chance", "better")
        );
        assert_eq!(
            super::record_line(&d, "m5").unwrap(),
            "Live record so far: 10 trades scored, +0.10% on average after costs, 50% made money."
        );
        // 0.34: judged by sessions, after ten of them.
        let judged = |sessions: u64, t: f64| {
            let mut x = d.clone();
            x["intraday"]["record"] = serde_json::json!([{"trades": 60, "mean": -0.004, "win": 0.4, "sessions": sessions, "t": t}]);
            super::record_line(&x, "m5").unwrap()
        };
        assert!(judged(5, -3.0).ends_with(
            "5 sessions so far: each rule is judged after 10, by its sessions, not its trades."
        ));
        assert!(
            judged(12, -2.4).ends_with("Over 12 sessions, 1 rule lost reliably and is hidden.")
        );
        assert!(judged(12, -1.0).ends_with("Over 12 sessions, none lost reliably."));
        assert!(super::signal_lines(&d, "m1").0.contains("Upstox"));
        assert!(super::test_rows(&d, "m1").is_empty());
        assert!(super::target_lines(&d).is_none());
        let t = serde_json::json!({"daily_target": {"rows": [
            {"rule": "MACD cross", "bars": "5m", "leverage": 5, "down": 5, "hit_10": 0.057, "mean_day": -0.0144,
             "year_median_from_1l": 2174.0, "chance_halved_in_a_year": 1.0},
            {"rule": "MACD cross", "bars": "1m", "leverage": 5, "down": 5, "hit_10": 0.01}]}});
        let (head, lines) = super::target_lines(&t).unwrap();
        assert!(head.starts_with("Can day trading make +10% a day? Not"));
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with(
                "MACD cross: +10% on 5.7% of days; the average day -1.44% after costs;"
            ),
            "{}",
            lines[0]
        );
        assert!(lines[0].ends_with("100% of years."), "{}", lines[0]);
    }
}
