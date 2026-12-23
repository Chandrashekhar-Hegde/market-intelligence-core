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

use crate::{api, chart::PriceChart, fmt, ui};

/// The board and the chosen share's trade are asked for this often.
const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// The chosen share's minutes are fetched again every this many polls (a minute).
const REFETCH_POLLS: u32 = 30;
/// Board rows shown.
const ROWS: usize = 40;

pub struct LiveView {
    flow: Option<Value>,
    selected: Option<String>,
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
            let lines = marks(&r)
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
        let board = v["board"].as_array().cloned().unwrap_or_default();
        let list = v_flex()
            .id("live-board")
            .w(crate::tokens::LIVE_BOARD_W)
            .h(crate::tokens::LIVE_PANE_H)
            .overflow_y_scroll()
            .gap_1()
            .children(board.iter().take(ROWS).enumerate().map(|(i, r)| {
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
            .map(board_line)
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
            .child(
                div()
                    .text_sm()
                    .child(v["warning"].as_str().unwrap_or("").to_string()),
            )
            .children(
                crate::experimental::flow_lines(v)
                    .into_iter()
                    .map(|l| div().text_sm().child(l)),
            );
        page.child(h_flex().gap_3().items_start().child(list).child(chart))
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
