//! Live (§28): the 100 most traded NSE shares as they trade, the share chosen drawn in real time
//! with its opening range, breakout level, stop and target, and the paper trades of the rule
//! under test. Nothing here is a proven edge: the trades are outlined as paper until a rule
//! passes (`/api/v1/flow`).
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    prelude::FluentBuilder as _,
};
use serde_json::Value;

use crate::{api, chart::PriceChart, fmt, settings, trades::Level, ui};

/// The board and the chosen share's trade are asked for this often.
const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// The chosen share's minutes are fetched again every this many polls (a minute).
const REFETCH_POLLS: u32 = 30;
/// Board rows shown.
const ROWS: usize = 40;

/// How the board is ordered.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort {
    /// In play first, by opening volume (the server's order).
    InPlay,
    /// The biggest moves today.
    Movers,
    /// Only shares whose breakout has filled.
    Broke,
}

impl Sort {
    const ALL: [(Sort, &'static str); 3] = [
        (Sort::InPlay, "In play"),
        (Sort::Movers, "Biggest moves"),
        (Sort::Broke, "Broke out"),
    ];
}

/// The board in the order asked for.
pub fn sorted(board: &[Value], sort: Sort) -> Vec<&Value> {
    let mut v: Vec<&Value> = board.iter().collect();
    match sort {
        Sort::InPlay => {}
        Sort::Movers => v.sort_by(|a, b| {
            let m = |r: &Value| r["change_pct"].as_f64().unwrap_or(0.0).abs();
            m(b).total_cmp(&m(a))
        }),
        Sort::Broke => v.retain(|r| r["entry"].is_number()),
    }
    v
}

/// A board row with one level's trade in place of the Medium one (the stop, target, entry,
/// exit and result the chart draws).
pub fn at_level(r: &Value, level: Level) -> Value {
    let mut out = r.clone();
    if let Some(l) = r["levels"]
        .as_array()
        .and_then(|a| a.iter().find(|l| l["level"] == level.label()))
    {
        for k in ["stop", "target", "entry", "exit", "result"] {
            out[k] = l[k].clone();
        }
    }
    out
}

/// The day's paper trade at the chosen level against that level's day loss limit, in rupees on
/// the trading money from Settings.
pub fn day_line(levels: &Value, level: Level, money: f64) -> String {
    let limit = level.limits().day_loss;
    let head = format!(
        "{} on {}: stop for the day at {} ({})",
        level.label(),
        fmt::money(money, "INR"),
        fmt::money(-money * limit, "INR"),
        fmt::pct(-limit)
    );
    let l = levels
        .as_array()
        .and_then(|a| a.iter().find(|l| l["level"] == level.label()));
    match l.map(|l| (l["entry"].is_number(), l["result"].as_f64())) {
        Some((true, Some(r))) => {
            let used = (-r / limit).max(0.0);
            format!(
                "{head}. Paper result now {} ({}), {:.0}% of the limit used.",
                fmt::money(money * r, "INR"),
                fmt::pct(r),
                used.min(1.0) * 100.0
            )
        }
        Some((false, _)) => format!("{head}. Not in yet: nothing at risk."),
        _ => format!("{head}. No trade today."),
    }
}

/// The session's stages, with the minute (IST) each starts.
pub const STAGES: [(&str, u32); 4] = [
    ("Before the open", 0),
    ("Opening range 09:15–09:19", 555),
    ("Breakouts 09:20–15:14", 560),
    ("Squared off 15:14", 915),
];

/// Which stage an IST minute is in.
pub fn stage(minute: u32) -> usize {
    STAGES.iter().rposition(|(_, m)| minute >= *m).unwrap_or(0)
}

pub struct LiveView {
    flow: Option<Value>,
    selected: Option<String>,
    sort: Sort,
    chart: Entity<PriceChart>,
    /// The chosen share's last trade time fed to the chart.
    fed_at: Option<String>,
    polls: u32,
    _poll: Task<()>,
    _load: Option<Task<()>>,
}

/// One board row in a line: name, price, the day's move, the opening volume against usual, and
/// where its breakout stands.
pub fn board_line(r: &Value) -> String {
    let sym = r["symbol"].as_str().unwrap_or("").trim_end_matches(".NS");
    let price = r["price"].as_f64().map_or("—".to_string(), fmt::price);
    let change = r["change_pct"]
        .as_f64()
        .map_or(String::new(), |c| format!(" {}", fmt::pct(c / 100.0)));
    let opening = r["multiple"]
        .as_f64()
        .map_or(String::new(), |m| format!(" · opening trade {m:.1}× usual"));
    let state = match (
        r["level"].as_f64(),
        r["entry"].as_f64(),
        r["exit"][1].as_str(),
    ) {
        (None, _, _) => String::new(),
        (Some(l), None, _) => format!(
            " · waits {} {}",
            if r["long"].as_bool() == Some(true) {
                "above"
            } else {
                "below"
            },
            fmt::price(l)
        ),
        (Some(_), Some(_), None) => " · in".to_string(),
        (Some(_), Some(_), Some("Stop")) => " · stopped".to_string(),
        (Some(_), Some(_), Some("Target")) => " · target reached".to_string(),
        (Some(_), Some(_), Some(_)) => " · closed".to_string(),
    };
    format!("{sym} {price}{change}{opening}{state}")
}

/// What to draw on the chosen share's chart: (price, kind, label). Kinds: "range", "level",
/// "stop", "target", "entry".
pub fn marks(r: &Value) -> Vec<(f64, &'static str, String)> {
    let mut out = Vec::new();
    if let Some([hi, lo]) = r["range"]
        .as_array()
        .map(|a| [a[0].as_f64(), a[1].as_f64()])
    {
        out.extend(hi.map(|p| {
            (
                p,
                "range",
                format!("First five minutes' high {}", fmt::price(p)),
            )
        }));
        out.extend(lo.map(|p| {
            (
                p,
                "range",
                format!("First five minutes' low {}", fmt::price(p)),
            )
        }));
    }
    let f = |k: &str| r[k].as_f64();
    if let Some(p) = f("entry") {
        out.push((p, "entry", format!("In at {}", fmt::price(p))));
    } else if let Some(p) = f("level") {
        out.push((p, "level", format!("Breakout at {}", fmt::price(p))));
    }
    if f("level").is_some() {
        out.extend(f("stop").map(|p| (p, "stop", format!("Stop {}", fmt::price(p)))));
        out.extend(f("target").map(|p| (p, "target", format!("Target {}", fmt::price(p)))));
    }
    out
}

impl LiveView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let chart = cx.new(|_| PriceChart::new());
        cx.subscribe(&chart, |this, _, want: &crate::chart::WantIntraday, cx| {
            this.fetch_intraday(want.0, cx);
        })
        .detach();
        Self {
            flow: None,
            selected: None,
            sort: Sort::InPlay,
            chart,
            fed_at: None,
            polls: 0,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    let v = api::flow().await.ok();
                    if this.update(cx, |l, cx| l.got(v, cx)).is_err() {
                        break;
                    }
                    cx.background_executor().timer(EVERY).await;
                }
            }),
            _load: None,
        }
    }

    fn row(&self, sym: &str) -> Option<&Value> {
        self.flow.as_ref()?["board"]
            .as_array()?
            .iter()
            .find(|r| r["symbol"] == sym)
    }

    /// A new answer: the first row is chosen if nothing is, and the chosen share's chart takes
    /// its latest trade and lines.
    fn got(&mut self, v: Option<Value>, cx: &mut Context<Self>) {
        let Some(v) = v else { return };
        self.flow = Some(v);
        if self.selected.is_none() {
            let first = self
                .flow
                .as_ref()
                .and_then(|f| f["board"][0]["symbol"].as_str());
            if let Some(s) = first.map(str::to_string) {
                self.select(s, cx);
            }
        }
        self.polls += 1;
        if self.polls >= REFETCH_POLLS {
            self.polls = 0;
            self.fetch_intraday("1d", cx);
        }
        if let Some(r) = self.selected.as_deref().and_then(|s| self.row(s)).cloned() {
            let at = r["at"].as_str().map(str::to_string);
            if at != self.fed_at
                && let (Some(p), Some(t)) = (
                    r["price"].as_f64(),
                    at.as_deref()
                        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()),
                )
            {
                self.fed_at = at;
                self.chart.update(cx, |c, cx| c.live(p, t.timestamp(), cx));
            }
            let pal = crate::tokens::palette(cx);
            let lines = marks(&at_level(&r, settings::get(cx).level))
                .into_iter()
                .map(|(p, kind, label)| {
                    let color = match kind {
                        "stop" => pal.down,
                        "target" | "entry" => pal.up,
                        _ => pal.mid,
                    };
                    (p, color, label)
                })
                .collect();
            self.chart.update(cx, |c, cx| c.set_marks(lines, cx));
        }
        cx.notify();
    }

    fn select(&mut self, sym: String, cx: &mut Context<Self>) {
        self.selected = Some(sym.clone());
        self.fed_at = None;
        let chart = self.chart.clone();
        self._load = Some(cx.spawn(async move |_, cx| {
            if let Ok(bars) = api::bars(&sym, "1y").await {
                chart.update(cx, |c, cx| c.set(bars, 60, cx));
            }
            if let Ok(points) = api::intraday(&sym, "1d").await {
                chart.update(cx, |c, cx| c.set_intraday("1d", &points, cx));
            }
        }));
        cx.notify();
    }

    fn fetch_intraday(&mut self, range: &'static str, cx: &mut Context<Self>) {
        let Some(sym) = self.selected.clone() else {
            return;
        };
        let chart = self.chart.clone();
        self._load = Some(cx.spawn(async move |_, cx| {
            if let Ok(points) = api::intraday(&sym, range).await {
                chart.update(cx, |c, cx| c.set_intraday(range, &points, cx));
            }
        }));
    }
}

impl Render for LiveView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.flow.is_some() {
            crate::ready(window, cx, "live");
        }
        let muted = cx.theme().muted_foreground;
        let page = v_flex()
            .w_full()
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Live"))
            .child(div().text_sm().text_color(muted).child(
                "NSE's 100 most traded shares as they trade, and the opening-range breakout tried on paper.",
            ));
        let Some(v) = self.flow.as_ref() else {
            return page.child(div().text_sm().child("Loading…"));
        };
        let selected = self.selected.clone();
        let (level, money) = (settings::get(cx).level, settings::get(cx).money);
        let board = v["board"].as_array().cloned().unwrap_or_default();
        // The session line: where the day is, from this computer's clock in India time.
        let now = fmt::now().timestamp() + 19_800;
        let weekend = matches!(
            chrono::DateTime::from_timestamp(now, 0).map(|d| chrono::Datelike::weekday(&d)),
            Some(chrono::Weekday::Sat | chrono::Weekday::Sun)
        );
        let at = stage(((now % 86_400) / 60) as u32);
        let session = h_flex()
            .gap_2()
            .flex_wrap()
            .text_sm()
            .when(weekend, |d| d.child("Market closed today (weekend)."))
            .when(!weekend, |d| {
                d.children(STAGES.iter().enumerate().map(|(i, (name, _))| {
                    div()
                        .when(i == at, |d| d.font_weight(FontWeight::BOLD))
                        .when(i != at, |d| d.text_color(muted))
                        .child(name.to_string())
                }))
            })
            .child(div().text_color(muted).child(format!(
                "· live trades from Upstox today: {}",
                v["fed"]["feed"].as_u64().unwrap_or(0)
            )));
        let levels = h_flex()
            .gap_1()
            .child(div().text_sm().child("Level:"))
            .children(Level::ALL.iter().map(|&l| {
                Button::new(("live-level", l as usize))
                    .label(l.label())
                    .when(l == level, |b| b.primary())
                    .when(l != level, |b| b.ghost())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        settings::update(cx, |p| p.level = l);
                    }))
            }));
        let sorts = h_flex()
            .gap_1()
            .children(Sort::ALL.iter().map(|&(s, name)| {
                Button::new(("live-sort", s as usize))
                    .label(name)
                    .when(s == self.sort, |b| b.primary())
                    .when(s != self.sort, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sort = s;
                        cx.notify();
                    }))
            }));
        let shown = sorted(&board, self.sort);
        let list = v_flex()
            .id("live-board")
            .w(crate::tokens::LIVE_BOARD_W)
            .h(crate::tokens::LIVE_PANE_H)
            .overflow_y_scroll()
            .gap_1()
            .child(sorts)
            .when(shown.is_empty(), |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("No breakout has filled yet today."),
                )
            })
            .children(shown.into_iter().take(ROWS).enumerate().map(|(i, r)| {
                let sym = r["symbol"].as_str().unwrap_or("").to_string();
                let on = selected.as_deref() == Some(sym.as_str());
                Button::new(("live-row", i))
                    .label(board_line(r))
                    .when(on, |b| b.primary())
                    .when(!on, |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| this.select(sym.clone(), cx)))
            }));
        let title = selected
            .as_deref()
            .and_then(|s| self.row(s))
            .map(|r| board_line(&at_level(r, level)))
            .unwrap_or_default();
        let chart = v_flex()
            .flex_1()
            .gap_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(self.chart.clone());
        let mut trades = ui::card(cx).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Paper trades today (not proven)"),
        );
        trades = trades
            .child(div().text_sm().child(day_line(&v["levels"], level, money)))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(v["warning"].as_str().unwrap_or("").to_string()),
            )
            .children(
                crate::experimental::flow_lines(v)
                    .into_iter()
                    .map(|l| div().text_sm().child(l)),
            );
        page.child(session)
            .child(levels)
            .child(h_flex().gap_3().items_start().child(list).child(chart))
            .child(trades)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_board_row_reads_as_a_line_at_each_stage() {
        let quiet =
            serde_json::json!({"symbol": "RELIANCE.NS", "price": 1227.5, "change_pct": -0.61});
        assert_eq!(board_line(&quiet), "RELIANCE 1,227.50 −0.61%");
        let waiting = serde_json::json!({"symbol": "NETWEB.NS", "price": 4361.1, "change_pct": -0.6,
            "multiple": 3.7, "long": true, "level": 4425.2, "exit": null});
        assert!(
            board_line(&waiting).ends_with("· opening trade 3.7× usual · waits above 4,425.20"),
            "{}",
            board_line(&waiting)
        );
        let stopped = serde_json::json!({"symbol": "WAAREEENER.NS", "price": 1948.0, "multiple": 4.5,
            "long": true, "level": 1960.0, "entry": 1960.0, "exit": [1951.9, "Stop"]});
        assert!(board_line(&stopped).ends_with("· stopped"));
    }

    #[test]
    fn the_board_sorts_by_play_by_move_and_by_breakout() {
        let b = vec![
            serde_json::json!({"symbol": "A", "change_pct": 0.5, "entry": null}),
            serde_json::json!({"symbol": "B", "change_pct": -3.0, "entry": 10.0}),
            serde_json::json!({"symbol": "C", "change_pct": 1.0}),
        ];
        let names = |v: Vec<&Value>| {
            v.iter()
                .map(|r| r["symbol"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(sorted(&b, Sort::InPlay)), ["A", "B", "C"]);
        assert_eq!(names(sorted(&b, Sort::Movers)), ["B", "C", "A"]);
        assert_eq!(names(sorted(&b, Sort::Broke)), ["B"]);
    }

    #[test]
    fn the_chosen_level_sets_the_lines_and_the_day_limit() {
        let r = serde_json::json!({"level": 100.0, "stop": 99.0, "target": 120.0, "levels": [
            {"level": "Safe", "stop": 99.0, "target": 140.0, "entry": null},
            {"level": "Medium", "stop": 99.0, "target": 120.0, "entry": null},
            {"level": "Aggressive", "stop": 99.0, "target": 110.0, "entry": null}]});
        assert_eq!(at_level(&r, Level::Aggressive)["target"], 110.0);
        assert_eq!(at_level(&r, Level::Safe)["target"], 140.0);
        // An older answer without levels keeps its Medium lines.
        let old = serde_json::json!({"target": 120.0});
        assert_eq!(at_level(&old, Level::Safe)["target"], 120.0);
        let lv = serde_json::json!([{"level": "Medium", "entry": 100.0, "result": -0.006},
                                    {"level": "Safe", "entry": null, "result": null}]);
        assert_eq!(
            day_line(&lv, Level::Medium, 10_000.0),
            "Medium on ₹10,000: stop for the day at −₹150 (−1.50%). Paper result now −₹60 (−0.60%), 40% of the limit used."
        );
        assert!(day_line(&lv, Level::Safe, 10_000.0).ends_with("Not in yet: nothing at risk."));
        assert!(day_line(&serde_json::json!([]), Level::Safe, 1.0).ends_with("No trade today."));
    }

    #[test]
    fn the_session_stage_follows_the_clock() {
        assert_eq!(stage(540), 0);
        assert_eq!(stage(557), 1);
        assert_eq!(stage(600), 2);
        assert_eq!(stage(930), 3);
    }

    #[test]
    fn the_chart_lines_follow_the_trade() {
        let waiting = serde_json::json!({"range": [4425.2, 4390.0], "level": 4425.2, "stop": 4410.8, "target": 4600.0});
        let kinds: Vec<&str> = marks(&waiting).iter().map(|m| m.1).collect();
        assert_eq!(kinds, ["range", "range", "level", "stop", "target"]);
        let filled = serde_json::json!({"range": [100.0, 98.0], "level": 100.0, "entry": 100.2, "stop": 99.0, "target": 105.0});
        assert_eq!(marks(&filled)[2].2, "In at 100.20");
        // A share not in play: only its range.
        let plain = serde_json::json!({"range": [10.0, 9.0], "level": null, "stop": null});
        assert_eq!(marks(&plain).len(), 2);
    }
}
