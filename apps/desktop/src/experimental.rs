//! Experimental (0.28, owner decision 10 Dec): ideas that have not passed a test, kept off Today
//! and Instrument. Each keeps a live record; one moves to Today only after about three months of
//! scored picks pass the same bar as everything else.
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    Styled as _, Task, Window, div,
};

use crate::{api, day_trade::DayTradeView, tokens, ui};

pub struct ExperimentalView {
    day: Entity<DayTradeView>,
    calibration: Option<serde_json::Value>,
    potential: Option<serde_json::Value>,
    intraday: Option<serde_json::Value>,
    structure: Option<serde_json::Value>,
    learner: Option<serde_json::Value>,
    flow: Option<serde_json::Value>,
    /// The study's request has answered (or failed); the news record can take longer.
    loaded: bool,
    /// The full test tables are shown (0.30: each card's verdict first, the tables on a click).
    show_tests: bool,
    _tasks: [Task<()>; 6],
}

impl ExperimentalView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            day: cx.new(DayTradeView::new),
            calibration: None,
            potential: None,
            intraday: None,
            structure: None,
            learner: None,
            flow: None,
            loaded: false,
            show_tests: false,
            // Two requests, so the slow news record never holds up the study.
            _tasks: [
                cx.spawn(async move |this, cx| {
                    let p = api::potential().await.ok();
                    this.update(cx, |e, cx| {
                        (e.potential, e.loaded) = (p, true);
                        cx.notify();
                    })
                    .ok();
                }),
                // The structure read moves every 5 minutes: asked again every minute.
                cx.spawn(async move |this, cx| {
                    loop {
                        let v = api::structure().await.ok();
                        if this
                            .update(cx, |e, cx| {
                                e.structure = v;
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
                // Intraday signals move every 5 minutes: asked again every minute.
                cx.spawn(async move |this, cx| {
                    loop {
                        let v = api::intraday_signals().await.ok();
                        if this
                            .update(cx, |e, cx| {
                                e.intraday = v;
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
                // The forward record moves with each trade: asked again every 15 seconds.
                cx.spawn(async move |this, cx| {
                    loop {
                        let v = api::flow().await.ok();
                        if this
                            .update(cx, |e, cx| {
                                e.flow = v;
                                cx.notify();
                            })
                            .is_err()
                        {
                            break;
                        }
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(15))
                            .await;
                    }
                }),
                // The learner predicts each half hour: asked again every minute.
                cx.spawn(async move |this, cx| {
                    loop {
                        let v = api::learner().await.ok();
                        if this
                            .update(cx, |e, cx| {
                                e.learner = v;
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
                cx.spawn(async move |this, cx| {
                    let c = api::calibration().await.ok();
                    this.update(cx, |e, cx| {
                        e.calibration = c;
                        cx.notify();
                    })
                    .ok();
                }),
            ],
        }
    }
}

fn rate_words(r: &serde_json::Value) -> String {
    if r["n"].as_u64() == Some(0) {
        return "— (none yet)".to_string();
    }
    let f = |k: &str| r[k].as_f64().unwrap_or(0.0) * 100.0;
    format!("{:.1}% ({:.1}–{:.1}%, 95%)", f("rate"), f("low"), f("high"))
}

/// The opening-range breakout's forward record in sentences (§28): today's share, each level's
/// trade, and the record so far.
pub fn flow_lines(v: &serde_json::Value) -> Vec<String> {
    let money = |x: f64| format!("{x:.2}");
    let mut out = Vec::new();
    let sym = v["symbol"].as_str().unwrap_or("").trim_end_matches(".NS");
    out.push(match v["status"].as_str().unwrap_or("") {
        "off" => "Turned off.".to_string(),
        "waiting" => "Waiting for 09:20 on an NSE trading day.".to_string(),
        _ if sym.is_empty() => v["note"].as_str().unwrap_or("").to_string(),
        s => {
            let p = &v["pick"];
            let long = p["long"].as_bool().unwrap_or(true);
            format!(
                "Today: {sym}, opening trade {:.1}× its usual. {} if it trades {} {}{}",
                p["multiple"].as_f64().unwrap_or(0.0),
                if long { "Buy" } else { "Sell short" },
                if long { "above" } else { "below" },
                money(p["level"].as_f64().unwrap_or(0.0)),
                match s {
                    "watching" => "; it hasn't yet.",
                    "closed" => ". Its trades have ended for today.",
                    _ => ".",
                }
            )
        }
    });
    for l in v["levels"].as_array().into_iter().flatten() {
        let Some(entry) = l["entry"].as_f64() else {
            continue;
        };
        let result = l["result"].as_f64().map_or(String::new(), crate::fmt::pct);
        let how = match l["exit"][1].as_str() {
            Some("Stop") => format!("stopped at {}", money(l["exit"][0].as_f64().unwrap_or(0.0))),
            Some("Target") => "reached its +10% target".to_string(),
            Some("Close") => format!("closed at {}", money(l["exit"][0].as_f64().unwrap_or(0.0))),
            _ => "open".to_string(),
        };
        out.push(format!(
            "{}: in at {}, stop {}, target {}; {how}. Account {result}.",
            l["level"].as_str().unwrap_or(""),
            money(entry),
            money(l["stop"].as_f64().unwrap_or(0.0)),
            money(l["target"].as_f64().unwrap_or(0.0)),
        ));
    }
    let days = v["record"].as_array().map_or(0, Vec::len);
    if days == 0 {
        out.push("No days recorded yet.".to_string());
    } else {
        for s in v["summary"].as_array().into_iter().flatten() {
            let n = s["trades"].as_u64().unwrap_or(0);
            out.push(format!(
                "{}: {n} {} so far, {} won, {} at +10%, average {} a day, money now {:.2}× what it started with.",
                s["level"].as_str().unwrap_or(""),
                if n == 1 { "trade" } else { "trades" },
                s["wins"],
                s["tens"],
                crate::fmt::pct(s["mean"].as_f64().unwrap_or(0.0)),
                s["growth"].as_f64().unwrap_or(1.0),
            ));
        }
    }
    out
}

/// The self-learner's state in a sentence (§27).
pub fn learner_status(v: &serde_json::Value) -> String {
    match v["status"].as_str().unwrap_or("") {
        "live" => format!(
            "Running in shadow on {} shares; it predicts at each half hour from 10:15 to 14:45 and is scored 30 minutes later.",
            v["shares"]
        ),
        "paused" => format!(
            "Paused since {}: {}. It keeps learning and being scored; its predictions are hidden until it recovers.",
            v["paused_since"].as_str().unwrap_or("today"),
            v["reason"].as_str().unwrap_or("its record turned bad")
        ),
        "off" => "Turned off.".to_string(),
        _ => "Waiting for the next NSE half hour (10:15 to 14:45).".to_string(),
    }
}

/// One of today's predictions in a sentence.
pub fn learner_prediction(r: &serde_json::Value) -> String {
    let sym = r["symbol"].as_str().unwrap_or("").trim_end_matches(".NS");
    let p = r["p_up"]
        .as_f64()
        .map_or(String::new(), |p| format!(", chance up {:.0}%", p * 100.0));
    format!(
        "{sym}: {} from {} to {} ({} expected{p})",
        match r["call"].as_str().unwrap_or("") {
            "up" => "up",
            "down" => "down",
            _ => "too small to trade",
        },
        r["mark"].as_str().unwrap_or(""),
        r["until"].as_str().unwrap_or(""),
        crate::fmt::pct(r["pred"].as_f64().unwrap_or(0.0)),
    )
}

/// A scorecard's key numbers in sentences: the chances, the hit rate against guessing, the
/// forecasts' quality and the trades after costs.
pub fn learner_card_lines(c: &serde_json::Value) -> Vec<String> {
    let f = |k: &str| c[k].as_f64().unwrap_or(0.0);
    vec![
        format!(
            "Out of {} predictions, the share rose {} of the time. After an up call it rose {}; after a down call, {}.",
            crate::fmt::count(c["n"].as_u64().unwrap_or(0) as usize),
            rate_words(&c["up"]),
            rate_words(&c["up_given_called_up"]),
            rate_words(&c["up_given_called_down"]),
        ),
        format!(
            "It called the direction right {}; always guessing the commoner side was right {:.1}%.",
            rate_words(&c["hit"]),
            f("majority") * 100.0
        ),
        format!(
            "Its chances were {} than always saying {:.0}%. Given a rise and a fall, it gave the rise the higher chance {:.1}% of the time (a coin: 50%).",
            if f("brier_skill") < 0.0 {
                "worse"
            } else {
                "better"
            },
            c["up"]["rate"].as_f64().unwrap_or(0.5) * 100.0,
            f("auc") * 100.0,
        ),
        format!(
            "Calls big enough to trade: {}, right {}, averaging {} each after 0.126% costs.",
            crate::fmt::count(c["trades"].as_u64().unwrap_or(0) as usize),
            rate_words(&c["traded_hit"]),
            crate::fmt::pct(f("mean_after_cost")),
        ),
    ]
}

/// The truth table's rows: (label, rose, fell).
pub fn learner_truth(c: &serde_json::Value) -> [(&'static str, u64, u64); 3] {
    let t = &c["truth"];
    let n = |k: &str| t[k].as_u64().unwrap_or(0);
    [
        ("Called up, traded", n("up_up"), n("up_down")),
        ("Called down, traded", n("down_up"), n("down_down")),
        ("No trade", n("none_up"), n("none_down")),
    ]
}

/// A heat-map cell: (hit rate, tint in −1..1), or nothing.
pub type HeatCell = Option<(f64, f64)>;

/// The half hour × year heat map: rows, columns and each cell's (hit rate, tint in −1..1).
/// The tint is the hit rate against always guessing the commoner side, full at 5 points.
pub fn learner_heat(
    cells: &serde_json::Value,
    majority: f64,
) -> (Vec<String>, Vec<String>, Vec<Vec<HeatCell>>) {
    let cells = cells.as_array().cloned().unwrap_or_default();
    let mut rows: Vec<String> = cells
        .iter()
        .filter_map(|c| c["row"].as_str().map(String::from))
        .collect();
    let mut cols: Vec<String> = cells
        .iter()
        .filter_map(|c| c["col"].as_str().map(String::from))
        .collect();
    rows.sort();
    rows.dedup();
    cols.sort();
    cols.dedup();
    let grid = rows
        .iter()
        .map(|r| {
            cols.iter()
                .map(|col| {
                    cells
                        .iter()
                        .find(|c| c["row"] == r.as_str() && c["col"] == col.as_str())
                        .and_then(|c| c["hit"]["rate"].as_f64())
                        .map(|h| (h, (h - majority) / 0.05))
                })
                .collect()
        })
        .collect();
    (rows, cols, grid)
}

/// The news-moved leans' live record in a sentence, from `/api/v1/calibration`'s `news_flips`.
pub fn news_flips_line(c: &serde_json::Value) -> String {
    let f = &c["news_flips"];
    let one = &f["after_1_session"];
    match (one["n"].as_u64(), one["mean"].as_f64(), one["beat_costs"].as_f64()) {
        (Some(n), Some(mean), Some(beat)) if n > 0 => format!(
            "{} leans changed by news so far; {} scored a day later: on average they moved {:+.2}% the way the news pointed, and {:.0}% earned more than a trade's costs. No edge yet.",
            crate::fmt::count(f["recorded"].as_u64().unwrap_or(0) as usize),
            crate::fmt::count(n as usize),
            mean * 100.0,
            beat * 100.0
        ),
        _ => "Leans changed by news are recorded and scored once their day has passed; none scored yet.".to_string(),
    }
}

/// One structure setup in words: "Buy now: Reliance (RELIANCE.NS), 1h→5m: trend up, back from a
/// demand zone and broke its last swing. In at 1412.30, stop 1398.00, targets 1440.90 (1:2) and
/// 1455.20 (1:3); so far +0.31% after costs."
pub fn structure_setup(row: &serde_json::Value, read: &serde_json::Value) -> Option<String> {
    let s = &read["setup"];
    if s.is_null() {
        return None;
    }
    let sym = row["symbol"].as_str().unwrap_or("");
    let long = s["side"] == "long";
    let f = |k: &str| s[k].as_f64().unwrap_or(0.0);
    let state = if s["stopped"] == true {
        "Stopped out"
    } else if long {
        "Buy now"
    } else {
        "Sell short now"
    };
    Some(format!(
        "{state}: {} ({sym}), {}: trend {}, back from a {} zone and broke its last swing. In at {:.2}, stop {:.2}, targets {:.2} (1:2) and {:.2} (1:3); so far {:+.2}% after costs.",
        row["name"].as_str().unwrap_or(sym),
        read["pair"].as_str().unwrap_or(""),
        read["trend"].as_str().unwrap_or(""),
        if long { "demand" } else { "supply" },
        f("entry"),
        f("stop"),
        f("target_2"),
        f("target_3"),
        f("so_far") * 100.0
    ))
}

/// The structure test in plain words: whether any variant beat its random-entry placebo.
pub fn structure_study_lines(study: &serde_json::Value) -> Vec<String> {
    let rows = study["rows"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return vec!["The test of these rules is being run.".to_string()];
    }
    let passed = rows.iter().filter(|r| r["passes"] == true).count();
    let beat = rows
        .iter()
        .filter(|r| r["beats_placebo_t"].as_f64().unwrap_or(0.0) >= 2.0)
        .count();
    vec![if passed == 0 {
        format!(
            "Tested on Yahoo's bars (2 years hourly, 60 days of 5-minute) across {} variants: none showed a clear edge after costs; {} did clearly better than random entries in the same trend.",
            rows.len(),
            beat
        )
    } else {
        format!(
            "Tested on Yahoo's bars: {passed} of {} variants showed a clear edge after costs and beat random entries.",
            rows.len()
        )
    }]
}

/// One live intraday signal in words, with clock times in the market's own hours (NSE opens
/// 09:15 IST, the US 09:30 New York). Never "Buy now": no intraday rule passed its test (0.32).
/// "Signal (not proven): buy Reliance (RELIANCE.NS), opening range, 15 minutes: in at 1412.30 at
/// 09:35, stop 1398.00, out by 15:15; so far +0.31% after costs."
pub fn intraday_signal(r: &serde_json::Value, market: &str) -> String {
    let sym = r["symbol"].as_str().unwrap_or("");
    let long = r["side"] == "long";
    let (open, zone) = if market == "US" {
        (9 * 60 + 30, " New York time")
    } else {
        (9 * 60 + 15, " IST")
    };
    let at = |m: u64| {
        let t = open + m;
        format!("{:02}:{:02}", t / 60, t % 60)
    };
    let side = if long { "buy" } else { "sell short" };
    let state = match (r["done"] == true, r["stopped"] == true) {
        (_, true) => format!("Stopped out ({side})"),
        (true, _) => format!("Closed ({side})"),
        _ => format!("Signal (not proven): {side}"),
    };
    format!(
        "{state} {} ({sym}), {}: in at {:.2} at {}{zone}, stop {:.2}, out by {}; {} {:+.2}% after costs.",
        r["name"].as_str().unwrap_or(sym),
        r["rule"].as_str().unwrap_or("").to_lowercase(),
        r["entry"].as_f64().unwrap_or(0.0),
        at(r["minute"].as_u64().unwrap_or(0)),
        r["stop"].as_f64().unwrap_or(0.0),
        at(r["exit_minute"].as_u64().unwrap_or(0)),
        if r["done"] == true {
            "result"
        } else {
            "so far"
        },
        r["so_far"].as_f64().unwrap_or(0.0) * 100.0
    )
}

/// The 60-session test, one line per market, rule and side; and whether any passed.
pub fn intraday_study_lines(study: &serde_json::Value) -> Vec<String> {
    let rows = study["rows"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return vec!["The 60-session test is being run.".to_string()];
    }
    let passed = rows.iter().filter(|r| r["passes"] == true).count();
    let mut out = vec![if passed == 0 {
        "Tested on the last 60 sessions with each market's costs: none of the rules showed a clear edge holding in both halves, so every signal here is experimental.".to_string()
    } else {
        format!(
            "Tested on the last 60 sessions with each market's costs: {passed} showed a clear edge holding in both halves."
        )
    }];
    out.extend(rows.iter().map(|r| {
        format!(
            "{} · {} · {}: {} trades, {:+.3}% on average after costs, {:.0}% made money; {}.",
            r["market"].as_str().unwrap_or(""),
            r["rule"].as_str().unwrap_or(""),
            if r["side"] == "long" {
                "buy"
            } else {
                "sell short"
            },
            r["trades"],
            r["mean"].as_f64().unwrap_or(0.0) * 100.0,
            r["win"].as_f64().unwrap_or(0.0) * 100.0,
            match (r["passes"] == true, r["t"].as_f64().unwrap_or(0.0)) {
                (true, _) => "a clear edge",
                (false, t) if t <= -2.0 => "lost reliably",
                _ => "within chance",
            }
        )
    }));
    out
}

/// Penny shares with potential (0.29): the test from each start, per market, in sentences.
pub fn penny_study_lines(p: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    let to = p["to"].as_str().unwrap_or("");
    for m in p["markets"].as_array().into_iter().flatten() {
        let market = m["market"].as_str().unwrap_or("");
        for t in m["tests"].as_array().into_iter().flatten() {
            let (all, rule) = (&t["all"], &t["rule"]);
            let pc = |v: &serde_json::Value, k: &str| {
                format!("{:.0}%", v[k].as_f64().unwrap_or(0.0) * 100.0)
            };
            let x = |v: &serde_json::Value| {
                v["median"]
                    .as_f64()
                    .map_or("–".to_string(), |x| format!("{x:.2}×"))
            };
            out.push(match rule["n"].as_u64().unwrap_or(0) {
                0 => format!("{market}, from {}: no penny share passed, so no record yet.", t["start"].as_str().unwrap_or("")),
                n => format!(
                    "{market}, from {} to {to}: the {n} passing ended at a median {} ({} touched 2×, {} touched 10×, {} lost half or more); all {} penny shares with statements: {} ({}, {}, {}).",
                    t["start"].as_str().unwrap_or(""),
                    x(rule), pc(rule, "touched_2x"), pc(rule, "touched_10x"), pc(rule, "lost_half"),
                    all["n"], x(all), pc(all, "touched_2x"), pc(all, "touched_10x"), pc(all, "lost_half"),
                ),
            });
        }
    }
    out
}

/// Today's penny shares passing the rule, per market: "NSE (3): Name (SYM, ₹12.40) · …".
pub fn penny_live_lines(p: &serde_json::Value) -> Vec<String> {
    let Some(markets) = p["markets"].as_object() else {
        return vec!["Today's check is running; it fills in within the hour.".to_string()];
    };
    markets
        .iter()
        .map(|(label, rows)| {
            let rows = rows.as_array().cloned().unwrap_or_default();
            let pass: Vec<String> = rows
                .iter()
                .filter(|r| r["passes"] == true)
                .map(|r| {
                    let sym = r["symbol"].as_str().unwrap_or("");
                    let cur = if label == "NSE" { "₹" } else { "$" };
                    format!(
                        "{} ({sym}, {cur}{:.2})",
                        r["name"].as_str().unwrap_or(sym),
                        r["price"].as_f64().unwrap_or(0.0)
                    )
                })
                .collect();
            format!(
                "{label}: {} of {} penny shares pass{}",
                pass.len(),
                rows.len(),
                if pass.is_empty() {
                    ".".to_string()
                } else {
                    format!(": {}", pass.join(" · "))
                }
            )
        })
        .collect()
}

/// Possible multibaggers (`/api/v1/potential`): the rule, then per market how the companies
/// passing it on the test's start did against every small company, then today's candidates.
pub fn potential_lines(p: &serde_json::Value) -> Vec<String> {
    let mut out = vec![format!(
        "The rule, fixed before testing: {}.",
        p["rule"].as_str().unwrap_or("")
    )];
    let start = p["start"].as_str().unwrap_or("");
    let to = p["to"].as_str().unwrap_or("");
    for m in p["markets"].as_array().into_iter().flatten() {
        let (all, rule) = (&m["all"], &m["rule"]);
        let x = |v: &serde_json::Value| {
            v["median"]
                .as_f64()
                .map_or("–".to_string(), |x| format!("{x:.2}×"))
        };
        let pc = |v: &serde_json::Value, k: &str| {
            format!("{:.0}%", v[k].as_f64().unwrap_or(0.0) * 100.0)
        };
        let market = m["market"].as_str().unwrap_or("");
        out.push(match rule["n"].as_u64().unwrap_or(0) {
            0 => format!("{market}: no small company passed the rule on {start}, so there is no record yet."),
            n => format!(
                "{market}, from {start} to {to}: the {n} passing the rule ended at a median {} ({} doubled, {} lost half or more); every small company with the same data ({}) ended at {} ({} doubled, {} lost half).",
                x(rule),
                pc(rule, "doubled"),
                pc(rule, "lost_half"),
                crate::fmt::count(all["n"].as_u64().unwrap_or(0) as usize),
                x(all),
                pc(all, "doubled"),
                pc(all, "lost_half"),
            ),
        });
    }
    out
}

/// When the live lists were checked, and a plain warning when they are out of date (0.29).
pub fn checked_line(p: &serde_json::Value) -> String {
    let live = &p["live"];
    let when = live["as_of"].as_str().map(crate::fmt::ist);
    match (when, live["stale"] == true) {
        (None, _) => "Today's check hasn't run yet: it starts once prices are loaded.".to_string(),
        (Some(w), false) => format!("Checked {w} from live prices; checked again every 12 hours."),
        (Some(w), true) => format!(
            "Out of date: last checked {w}. The check runs every 12 hours and is being retried."
        ),
    }
}

/// Today's candidates in one market (the live check): "Name (SYMBOL, ₹1,234 crore)", smallest
/// first.
pub fn candidates(rows: &serde_json::Value) -> Vec<String> {
    let mut c: Vec<&serde_json::Value> = rows.as_array().into_iter().flatten().collect();
    c.sort_by(|a, b| {
        a["cap"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b["cap"].as_f64().unwrap_or(0.0))
    });
    c.iter()
        .map(|v| {
            let sym = v["symbol"].as_str().unwrap_or("");
            format!(
                "{} ({sym}, {})",
                v["name"].as_str().unwrap_or(sym),
                crate::fmt::big(
                    v["cap"].as_f64().unwrap_or(0.0),
                    v["currency"].as_str().unwrap_or("")
                )
            )
        })
        .collect()
}

impl ExperimentalView {
    /// §28: the opening-range breakout, recorded on live trades.
    fn flow_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let card = ui::card(cx).mt_3().child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child("The opening-range breakout (live record): not proven yet"),
        );
        let Some(v) = self.flow.as_ref() else {
            return card.child(div().text_sm().child("Loading…"));
        };
        card.child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .child(v["warning"].as_str().unwrap_or("").to_string()),
        )
        .children(flow_lines(v).into_iter().map(|l| div().text_sm().child(l)))
    }

    /// §27: the self-learner's shadow run, its numbers, truth table and heat map.
    fn learner_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let mut card = ui::card(cx).mt_3().child(
            div()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child("The self-learner (every half hour): failed its test"),
        );
        let Some(v) = self.learner.as_ref() else {
            return card.child(div().text_sm().child("Loading…"));
        };
        card = card
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(v["warning"].as_str().unwrap_or("").to_string()),
            )
            .child(div().text_sm().child(learner_status(v)))
            .children(
                v["today"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(12)
                    .map(|r| div().text_sm().child(learner_prediction(r))),
            );
        if let Some(live) = v["live"].as_object() {
            card = card.child(
                div()
                    .mt_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(
                        "Live record ({})",
                        match live.get("sessions").and_then(|n| n.as_u64()).unwrap_or(0) {
                            1 => "1 session".to_string(),
                            n => format!("{n} sessions"),
                        }
                    )),
            );
            card = card.children(
                learner_card_lines(&live["card"])
                    .into_iter()
                    .map(|l| div().text_sm().child(l)),
            );
        }
        let b = &v["backtest"]["all"];
        card = card
            .child(
                div()
                    .mt_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Its test: NSE's 100 most traded shares, 2023–26"),
            )
            .children(
                learner_card_lines(b)
                    .into_iter()
                    .map(|l| div().text_sm().child(l)),
            );
        // The truth table.
        let cell = |s: String| div().w(tokens::HEAT_CELL_W).text_sm().child(s);
        let mut table = v_flex().mt_2().child(
            h_flex()
                .child(
                    div()
                        .w(tokens::RANGE_BAR_W)
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("What followed"),
                )
                .child(cell("Rose".into()))
                .child(cell("Fell".into())),
        );
        for (label, up, down) in learner_truth(b) {
            table = table.child(
                h_flex()
                    .child(div().w(tokens::RANGE_BAR_W).text_sm().child(label))
                    .child(cell(crate::fmt::count(up as usize)))
                    .child(cell(crate::fmt::count(down as usize))),
            );
        }
        card = card.child(table);
        if !self.show_tests {
            return card.child(
                div().text_xs().text_color(muted).child(
                    "The heat map by half hour and year is under \"How these were tested\".",
                ),
            );
        }
        // The heat map: hit rate by half hour × year, tinted against always guessing.
        let (rows, cols, grid) = learner_heat(
            &v["backtest"]["heat_mark_year"],
            b["majority"].as_f64().unwrap_or(0.5),
        );
        let mut heat = v_flex().mt_2().child(
            h_flex()
                .child(div().w(tokens::HEAT_CELL_W).text_xs().child("Half hour"))
                .children(cols.iter().map(|c| {
                    div()
                        .w(tokens::HEAT_CELL_W)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(c.clone())
                })),
        );
        for (r, line) in rows.iter().zip(grid) {
            heat = heat.child(
                h_flex()
                    .child(div().w(tokens::HEAT_CELL_W).text_xs().child(r.clone()))
                    .children(line.into_iter().map(|c| {
                        let d = div().w(tokens::HEAT_CELL_W).text_xs();
                        match c {
                            Some((h, x)) => d
                                .bg(tokens::heat(x, cx))
                                .child(format!("{:.1}%", h * 100.0)),
                            None => d.child("–"),
                        }
                    })),
            );
        }
        card.child(div().mt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child("Right calls by half hour and year (green beats always guessing, red loses to it)"))
            .child(heat)
    }
}

impl Render for ExperimentalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loaded {
            crate::ready(window, cx, "experimental");
        }
        let muted = cx.theme().muted_foreground;
        v_flex()
            .w_full()
            .max_w(tokens::PROSE_MAX)
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Experimental"))
            .child(div().text_color(muted).child(
                "Ideas that have not passed a test yet, kept off Today. Each keeps a live record; one moves to Today only after about three months of scored picks pass the same test as the rest.",
            ))
            .child(
                Button::new("show-tests")
                    .label(if self.show_tests { "Hide how these were tested" } else { "How these were tested" })
                    .ghost()
                    .compact()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_tests = !this.show_tests;
                        cx.notify();
                    })),
            )
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Intraday: NSE, US and currencies"))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(
                        self.intraday.as_ref().and_then(|v| v["warning"].as_str()).unwrap_or("Loading…").to_string(),
                    ))
                    .children(self.intraday.as_ref().map_or_else(Vec::new, |v| {
                        let mut rows = Vec::new();
                        for (market, words) in [("NSE", "NSE (the 30 most traded shares)"), ("US", "US (the 30 most traded S&P 500 shares)"), ("FX", "Currencies (09:00–17:00 IST)")] {
                            let signals = v["markets"][market].as_array().cloned().unwrap_or_default();
                            rows.push(div().mt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{words}: {}", if signals.is_empty() { "no signal now (closed, or nothing has broken out)".to_string() } else { format!("{} signals today", signals.len()) })));
                            rows.extend(signals.iter().take(12).map(|r| div().text_sm().child(intraday_signal(r, market))));
                        }
                        // The verdict line always; the 18 rows only on "How these were tested".
                        let show = self.show_tests;
                        rows.extend(
                            intraday_study_lines(&v["study"])
                                .into_iter()
                                .enumerate()
                                .filter(|(k, _)| *k == 0 || show)
                                .map(|(_, l)| div().mt_1().text_xs().text_color(muted).child(l)),
                        );
                        rows
                    })),
            )
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Structure: higher timeframe trend, lower timeframe entry"))
                    .child(div().text_sm().child(
                        "The higher timeframe (daily, or hourly) gives the trend and the supply and demand zones; the lower timeframe (hourly, or 5-minute) must break its last swing the same way after touching a zone. Stop at that swing, targets 1:2 and 1:3, half out at 1:1. Not a proven edge.",
                    ))
                    .children(self.structure.as_ref().map_or_else(Vec::new, |v| {
                        let mut rows = Vec::new();
                        for market in ["NSE", "US", "FX", "Metals"] {
                            let list = v["markets"][market].as_array().cloned().unwrap_or_default();
                            let setups: Vec<String> = list
                                .iter()
                                .flat_map(|row| {
                                    row["reads"].as_array().cloned().unwrap_or_default().into_iter().filter_map(move |r| structure_setup(row, &r))
                                })
                                .collect();
                            rows.push(div().mt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!(
                                "{market}: {} read, {} setups today",
                                list.len(),
                                setups.len()
                            )));
                            rows.extend(setups.into_iter().take(8).map(|l| div().text_sm().child(l)));
                        }
                        rows.extend(structure_study_lines(&v["study"]).into_iter().map(|l| div().mt_1().text_xs().text_color(muted).child(l)));
                        rows
                    })),
            )
            .child(self.flow_card(cx))
            .child(self.learner_card(cx))
            .child(div().mt_3().text_lg().font_weight(FontWeight::BOLD).child("Day trades"))
            .child(self.day.clone())
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Leans changed by today's news"))
                    .child(div().text_sm().child(
                        self.calibration
                            .as_ref()
                            .map_or_else(|| "Loading the record…".to_string(), news_flips_line),
                    ))
                    .child(div().text_xs().text_color(muted).child(
                        "News can hold a share's lean back on Today (Wait or Avoid), never make it Buy now: on NSE, news showed no edge after its day.",
                    )),
            )
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Penny shares with potential: not proven"))
                    .child(div().text_sm().child(
                        "Penny shares (NSE under ₹50, the US under $5, traded every day) whose business is turning up: sales up 20% or more, profitable over the last year (a turnaround counts), debt at most equity, cash coming in, and the safer list's limits. The rule was written before its test. Explore → Penny shares lists every penny share with why it passes or not.",
                    ))
                    .children(self.potential.as_ref().map(|p| div().mt_1().text_xs().text_color(muted).child(checked_line(p))))
                    .children(self.potential.as_ref().map_or_else(Vec::new, |p| {
                        penny_live_lines(&p["penny_live"])
                            .into_iter()
                            .chain(penny_study_lines(&p["penny_study"]).into_iter().filter(|_| self.show_tests))
                            .map(|l| div().mt_1().text_sm().child(l))
                            .collect()
                    }))
                    .child(div().text_xs().text_color(muted).child(
                        "On NSE 2016–23, of shares under ₹10, 4% reached 10 times their price within 3 years and 37% were wiped out. If at all, a basket, with money you could lose.",
                    )),
            )
            .child(
                ui::card(cx)
                    .mt_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Possible multibaggers: not proven"))
                    .children(self.potential.as_ref().map_or_else(
                        || vec![div().text_sm().child("Loading the study…")],
                        |p| {
                            let mut rows: Vec<_> = potential_lines(p).into_iter().map(|l| div().text_sm().child(l)).collect();
                            rows.push(div().mt_2().text_xs().text_color(muted).child(checked_line(p)));
                            for market in ["NSE", "NYSE", "NASDAQ"] {
                                let c = candidates(&p["multibaggers_live"][market]);
                                rows.push(div().mt_2().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!(
                                    "Passing the rule now, {market} ({})",
                                    crate::fmt::count(c.len()),
                                )));
                                rows.push(div().text_sm().text_color(muted).child(if c.is_empty() { "None.".to_string() } else { c.join(" · ") }));
                            }
                            rows
                        },
                    ))
                    .child(div().text_xs().text_color(muted).child(
                        "A list to research, not a call: one test of about two years is not proof. Companies Yahoo no longer lists are missing from both groups, which flatters them. One small company is a lottery ticket; if at all, spread money across several.",
                    )),
            )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_structure_setup_reads_as_a_sentence() {
        let row = serde_json::json!({"symbol": "RELIANCE.NS", "name": "Reliance"});
        let read = serde_json::json!({"pair": "1h→5m", "trend": "up", "setup": {"side": "long", "entry": 1412.3,
            "stop": 1398.0, "target_2": 1440.9, "target_3": 1455.2, "so_far": 0.0031, "stopped": false}});
        assert_eq!(
            super::structure_setup(&row, &read).unwrap(),
            "Buy now: Reliance (RELIANCE.NS), 1h→5m: trend up, back from a demand zone and broke its last swing. In at 1412.30, stop 1398.00, targets 1440.90 (1:2) and 1455.20 (1:3); so far +0.31% after costs."
        );
        assert!(super::structure_setup(&row, &serde_json::json!({"setup": null})).is_none());
        let study = serde_json::json!({"rows": [{"passes": false, "beats_placebo_t": 0.4}]});
        assert!(super::structure_study_lines(&study)[0].contains("none showed a clear edge"));
    }

    #[test]
    fn intraday_signals_and_the_test_read_as_sentences() {
        let r = serde_json::json!({"symbol": "RELIANCE.NS", "name": "Reliance", "rule": "Opening range, 15 minutes",
            "side": "long", "entry": 1412.3, "minute": 20, "stop": 1398.0, "exit_minute": 360, "so_far": 0.0031, "done": false, "stopped": false});
        assert_eq!(
            super::intraday_signal(&r, "NSE"),
            "Signal (not proven): buy Reliance (RELIANCE.NS), opening range, 15 minutes: in at 1412.30 at 09:35 IST, stop 1398.00, out by 15:15; so far +0.31% after costs."
        );
        assert!(super::intraday_signal(&r, "US").contains("at 09:50 New York time"));
        let study = serde_json::json!({"rows": [{"market": "NSE", "rule": "Opening range, 15 minutes", "side": "short",
            "trades": 900, "mean": -0.0008, "win": 0.41, "t": -1.2, "passes": false}]});
        let l = super::intraday_study_lines(&study);
        assert!(l[0].contains("none of the rules showed a clear edge"));
        assert_eq!(
            l[1],
            "NSE · Opening range, 15 minutes · sell short: 900 trades, -0.080% on average after costs, 41% made money; within chance."
        );
    }

    #[test]
    fn the_penny_card_reads_as_sentences() {
        let study = serde_json::json!({"to": "2026-12-11", "markets": [{"market": "NSE", "tests": [
            {"start": "2024-07-01", "rule": {"n": 4, "median": 1.5, "touched_2x": 0.5, "touched_10x": 0.0, "lost_half": 0.25},
             "all": {"n": 300, "median": 1.1, "touched_2x": 0.2, "touched_10x": 0.01, "lost_half": 0.15}}]}]});
        assert_eq!(
            super::penny_study_lines(&study)[0],
            "NSE, from 2024-07-01 to 2026-12-11: the 4 passing ended at a median 1.50× (50% touched 2×, 0% touched 10×, 25% lost half or more); all 300 penny shares with statements: 1.10× (20%, 1%, 15%)."
        );
        let live = serde_json::json!({"markets": {"NSE": [
            {"symbol": "ABC.NS", "name": "Abc Ltd", "price": 12.4, "passes": true},
            {"symbol": "XYZ.NS", "passes": false}]}});
        assert_eq!(
            super::penny_live_lines(&live)[0],
            "NSE: 1 of 2 penny shares pass: Abc Ltd (ABC.NS, ₹12.40)"
        );
        assert!(
            super::penny_live_lines(&serde_json::json!(null))[0]
                .starts_with("Today's check is running")
        );
    }

    #[test]
    fn the_multibagger_study_reads_as_sentences() {
        let p = serde_json::json!({"start": "2024-07-01", "to": "2026-12-10", "rule": "small, cheap",
            "markets": [
                {"market": "NSE", "all": {"n": 900, "median": 1.1, "doubled": 0.12, "lost_half": 0.08},
                 "rule": {"n": 20, "median": 1.4, "doubled": 0.25, "lost_half": 0.05},
                 "candidates_now": [{"symbol": "B.NS", "name": "Bee", "cap": 4e10, "currency": "INR"},
                                    {"symbol": "A.NS", "name": "Aye", "cap": 1e10, "currency": "INR"}]},
                {"market": "US", "all": {"n": 500}, "rule": {"n": 0}, "candidates_now": []}]});
        let l = super::potential_lines(&p);
        assert_eq!(l[0], "The rule, fixed before testing: small, cheap.");
        assert_eq!(
            l[1],
            "NSE, from 2024-07-01 to 2026-12-10: the 20 passing the rule ended at a median 1.40× (25% doubled, 5% lost half or more); every small company with the same data (900) ended at 1.10× (12% doubled, 8% lost half)."
        );
        assert!(l[2].starts_with("US: no small company passed"));
        let c = super::candidates(&p["markets"][0]["candidates_now"]);
        // The checked line: live time, or a plain out-of-date warning.
        let fresh = serde_json::json!({"live": {"as_of": "2026-12-11T06:30:00Z", "stale": false}});
        assert!(
            super::checked_line(&fresh).starts_with("Checked "),
            "{}",
            super::checked_line(&fresh)
        );
        let old = serde_json::json!({"live": {"as_of": "2026-12-01T06:30:00Z", "stale": true}});
        assert!(super::checked_line(&old).starts_with("Out of date: last checked "));
        assert!(
            super::checked_line(&serde_json::json!({})).starts_with("Today's check hasn't run yet")
        );
        assert_eq!(c[0], "Aye (A.NS, ₹1,000 crore)");
    }

    #[test]
    fn the_news_record_reads_as_a_sentence() {
        let c = serde_json::json!({"news_flips": {"recorded": 2753,
            "after_1_session": {"n": 2412, "mean": -0.00036, "beat_costs": 0.418}}});
        assert_eq!(
            super::news_flips_line(&c),
            "2,753 leans changed by news so far; 2,412 scored a day later: on average they moved -0.04% the way the news pointed, and 42% earned more than a trade's costs. No edge yet."
        );
        let empty = serde_json::json!({"news_flips": {"recorded": 3, "after_1_session": {"n": 0}}});
        assert!(super::news_flips_line(&empty).ends_with("none scored yet."));
    }

    #[test]
    fn the_flow_record_reads_as_sentences() {
        let v = serde_json::json!({
            "status": "in", "symbol": "NETWEB.NS",
            "pick": {"long": true, "level": 4425.2, "multiple": 3.7},
            "levels": [
                {"level": "Safe", "entry": null},
                {"level": "Aggressive", "entry": 4426.0, "stop": 4411.6, "target": 4603.0,
                 "exit": [4411.6, "Stop"], "result": -0.0131}
            ],
            "record": [], "summary": []
        });
        let l = super::flow_lines(&v);
        assert_eq!(
            l[0],
            "Today: NETWEB, opening trade 3.7× its usual. Buy if it trades above 4425.20."
        );
        assert!(l[1].starts_with("Aggressive: in at 4426.00, stop 4411.60, target 4603.00; stopped at 4411.60. Account −1.3"), "{}", l[1]);
        assert_eq!(l[2], "No days recorded yet.");
        let w = super::flow_lines(
            &serde_json::json!({"status": "waiting", "levels": [], "record": []}),
        );
        assert_eq!(
            w,
            [
                "Waiting for 09:20 on an NSE trading day.",
                "No days recorded yet."
            ]
        );
    }

    #[test]
    fn the_learner_reads_as_sentences_with_its_truth_table_and_heat_map() {
        use super::*;
        let v: serde_json::Value = serde_json::json!({
            "status": "paused", "paused_since": "2026-12-23", "shares": 100,
            "reason": "its chances have been worse than always giving the usual share of rises, by more than its alarm allows",
        });
        assert!(learner_status(&v).starts_with("Paused since 2026-12-23: its chances"));
        assert_eq!(
            rate_words(&serde_json::json!({"n": 0, "rate": 0.0})),
            "— (none yet)"
        );
        let r = serde_json::json!({"symbol": "RELIANCE.NS", "mark": "10:15", "until": "10:45", "pred": 0.0015, "p_up": 0.58, "call": "up"});
        assert_eq!(
            learner_prediction(&r),
            "RELIANCE: up from 10:15 to 10:45 (+0.15% expected, chance up 58%)"
        );
        let rate = |x: f64| serde_json::json!({"rate": x, "low": x - 0.001, "high": x + 0.001});
        let c = serde_json::json!({
            "n": 956003, "up": rate(0.468), "up_given_called_up": rate(0.470), "up_given_called_down": rate(0.466),
            "hit": rate(0.5037), "majority": 0.5319, "brier_skill": -0.013, "auc": 0.503,
            "trades": 33642, "traded_hit": rate(0.496), "mean_after_cost": -0.00115, "t_clustered": -17.5,
            "truth": {"up_up": 7957, "up_down": 9269, "down_up": 7689, "down_down": 8727, "none_up": 431824, "none_down": 490537},
        });
        let lines = learner_card_lines(&c);
        assert!(
            lines[0].contains("9,56,003") && lines[0].contains("47.0%"),
            "{lines:?}"
        );
        assert!(
            lines[1].contains("50.4%") && lines[1].contains("53.2%"),
            "{lines:?}"
        );
        assert!(lines[2].starts_with("Its chances were worse"), "{lines:?}");
        assert!(lines[3].contains("−0.11%"), "{lines:?}");
        assert_eq!(learner_truth(&c)[0], ("Called up, traded", 7957, 9269));
        let cells = serde_json::json!([
            {"row": "09:45", "col": "2023", "hit": {"rate": 0.58}},
            {"row": "09:45", "col": "2024", "hit": {"rate": 0.48}},
            {"row": "10:15", "col": "2023", "hit": {"rate": 0.53}},
        ]);
        let (rows, cols, grid) = learner_heat(&cells, 0.53);
        assert_eq!((rows.len(), cols.len()), (2, 2));
        assert!((grid[0][0].unwrap().1 - 1.0).abs() < 1e-9 && grid[0][1].unwrap().1 < -0.99);
        assert_eq!(grid[1][1], None);
    }
}
