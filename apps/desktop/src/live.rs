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
/// The other rules' paper trades are fetched again every this many polls (a minute, as the Day
/// trading screen does; the server scans each share about once a minute).
const TRADE_POLLS: u32 = 30;
/// Private beta (owner, 27 Nov 2026): every buy or sell surface says this.
pub const NOT_ADVICE: &str = "Private beta for the team: not advice from a SEBI-registered adviser, and the app never places orders.";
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

/// What the left pane shows: the 09:20 breakout board, or the other intraday rules' paper trades.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Board {
    Breakout,
    Others,
}

impl Board {
    const ALL: [(Board, &'static str); 2] = [
        (Board::Breakout, "09:20 breakout"),
        (Board::Others, "Other rules today"),
    ];
}

/// The paper trades table's columns.
pub const TRADE_HEAD: [&str; 8] = [
    "Share", "Rule", "Side", "In at", "Stop", "Now", "Result", "State",
];

/// One paper trade of an intraday rule (`/api/v1/daytrading`'s `intraday`). None of these rules
/// passed its test (CHART-TO-QUANT §20–22, §26): they are shown as paper trades with their
/// record, never as signals. There is no target: the exit is the stop or the time exit.
#[derive(Clone, Debug, PartialEq)]
pub struct PaperTrade {
    pub market: String,
    pub symbol: String,
    pub rule: String,
    pub long: bool,
    pub entry: f64,
    pub stop: f64,
    pub minute: u64,
    pub exit_minute: u64,
    pub now: Option<f64>,
    pub so_far: f64,
    pub stopped: bool,
    pub done: bool,
}

/// Today's paper trades, else the last session's; NSE first.
pub fn paper_trades(d: &Value) -> Vec<PaperTrade> {
    let read = |market: &str, r: &Value| PaperTrade {
        market: market.to_string(),
        symbol: r["symbol"].as_str().unwrap_or("").to_string(),
        rule: r["rule"].as_str().unwrap_or("").to_string(),
        long: r["side"] == "long",
        entry: r["entry"].as_f64().unwrap_or(0.0),
        stop: r["stop"].as_f64().unwrap_or(0.0),
        minute: r["minute"].as_u64().unwrap_or(0),
        exit_minute: r["exit_minute"].as_u64().unwrap_or(0),
        now: r["now"].as_f64(),
        so_far: r["so_far"].as_f64().unwrap_or(0.0),
        stopped: r["stopped"] == true,
        // The last session's rows are over whatever they say.
        done: r["done"] == true,
    };
    // Per market: today's trades if it has any, else its last session's (all over). A market
    // that closed hours ago can still be in `live` while another has only its last session.
    let (live, last) = (&d["intraday"]["live"], &d["intraday"]["last_session"]);
    let markets: std::collections::BTreeSet<&String> = [live, last]
        .into_iter()
        .filter_map(|v| v.as_object())
        .flat_map(|o| o.keys())
        .collect();
    let mut out: Vec<PaperTrade> = Vec::new();
    for m in markets {
        let today = live[m.as_str()].as_array().filter(|r| !r.is_empty());
        let (rows, over) = match today {
            Some(r) => (Some(r), false),
            None => (last[m.as_str()]["rows"].as_array(), true),
        };
        out.extend(rows.into_iter().flatten().map(|r| {
            let t = read(m, r);
            PaperTrade {
                done: t.done || over,
                ..t
            }
        }));
    }
    out.sort_by_key(|t| t.market != "NSE");
    out
}

impl PaperTrade {
    /// Identifies the trade across refreshes.
    pub fn key(&self) -> (String, String, bool) {
        (self.symbol.clone(), self.rule.clone(), self.long)
    }

    /// A minute of the session as a clock time in the market's own zone.
    fn clock(&self, m: u64) -> String {
        let open = if self.market == "US" {
            9 * 60 + 30
        } else {
            9 * 60 + 15
        };
        let t = open + m;
        format!("{:02}:{:02}", t / 60, t % 60)
    }

    /// Where it went out: the stop, or the last price once the time exit has passed.
    pub fn exit(&self) -> Option<f64> {
        match (self.stopped, self.done) {
            (true, _) => Some(self.stop),
            (_, true) => self.now,
            _ => None,
        }
    }

    pub fn state(&self) -> &'static str {
        match (self.stopped, self.done) {
            (true, _) => "Stopped",
            (_, true) => "Out at close",
            _ => "Open",
        }
    }

    /// The result in rupees on `money` at `level`, sized from the stop as the shared engine
    /// sizes the breakout (`analysis::flow`): the level's risk over the stop's distance, at most
    /// the level's leverage.
    pub fn rupees(&self, level: Level, money: f64) -> f64 {
        let l = level.limits();
        let d = ((self.entry - self.stop) / self.entry).abs();
        let size = if d > 0.0 {
            (l.risk_share / d).min(l.leverage)
        } else {
            l.leverage
        };
        money * size * self.so_far
    }

    fn result(&self, level: Level, money: f64) -> String {
        format!(
            "{} ({})",
            fmt::money(self.rupees(level, money), "INR"),
            fmt::pct(self.so_far)
        )
    }

    /// The row's cells; `live` is the latest price where one is known (the board's, or the
    /// share's own live feed).
    pub fn cells(&self, level: Level, money: f64, live: Option<f64>) -> [String; 8] {
        [
            self.symbol.trim_end_matches(".NS").to_string(),
            self.rule.clone(),
            if self.long { "Long" } else { "Short" }.to_string(),
            format!("{} at {}", fmt::price(self.entry), self.clock(self.minute)),
            fmt::price(self.stop),
            live.or(self.now).map_or("—".to_string(), fmt::price),
            self.result(level, money),
            self.state().to_string(),
        ]
    }

    /// The chart's lines: in, stop and, once out, where.
    pub fn marks(&self) -> Vec<(f64, &'static str, String)> {
        let mut out = vec![
            (
                self.entry,
                "entry",
                format!("In at {}", fmt::price(self.entry)),
            ),
            (self.stop, "stop", format!("Stop {}", fmt::price(self.stop))),
        ];
        if !self.stopped {
            out.extend(
                self.exit()
                    .map(|p| (p, "exit", format!("Out at {}", fmt::price(p)))),
            );
        }
        out
    }

    /// Three lines under the chart: the trade, its result on the user's money, and the rule's
    /// record from the test (`intraday.study`).
    pub fn lines(&self, level: Level, money: f64, study: &Value) -> [String; 3] {
        let side = if self.long { "long" } else { "short" };
        let out = match self.exit() {
            Some(p) if self.stopped => format!("; stopped at {}.", fmt::price(p)),
            Some(p) => format!(
                "; out at {} at {}.",
                self.clock(self.exit_minute),
                fmt::price(p)
            ),
            None => format!(", out at {} at the latest.", self.clock(self.exit_minute)),
        };
        let trade = format!(
            "Paper trade: {side} at {} at {}, stop {}{out}",
            fmt::price(self.entry),
            self.clock(self.minute),
            fmt::price(self.stop)
        );
        let result = format!(
            "{} on {} at {}: {}.",
            if self.done { "Result" } else { "So far" },
            fmt::money(money, "INR"),
            level.label(),
            self.result(level, money)
        );
        let market = match self.market.as_str() {
            "US" => "US shares",
            "FX" => "currencies",
            m => m,
        };
        let row = study["rows"].as_array().into_iter().flatten().find(|r| {
            r["market"] == self.market.as_str()
                && r["rule"] == self.rule.as_str()
                && r["side"] == side
        });
        let record = match row {
            Some(r) => format!(
                "This rule {} its test on {market}: {} a trade over {} trades after costs. Not a proven edge.",
                if r["passes"] == true {
                    "passed"
                } else {
                    "did not pass"
                },
                fmt::pct(r["mean"].as_f64().unwrap_or(0.0)),
                fmt::count(r["trades"].as_u64().unwrap_or(0) as usize)
            ),
            None => format!("This rule was not tested on {market}. Not a proven edge."),
        };
        [trade, result, record]
    }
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
    board: Board,
    /// `/api/v1/daytrading`, fetched every `TRADE_POLLS` polls.
    trades: Option<Value>,
    /// The paper trade chosen in the table.
    trade: Option<(String, String, bool)>,
    /// The last failed refresh of the board or the trades; the last answer stays, dimmed.
    error: Option<String>,
    /// The latest trade of a chosen share that isn't on the board (from `/api/v1/live`).
    tick: Option<f64>,
    chart: Entity<PriceChart>,
    /// The chosen share's last trade time fed to the chart.
    fed_at: Option<String>,
    polls: u32,
    _poll: Task<()>,
    _load: Option<Task<()>>,
    _tick: Option<Task<()>>,
}

impl gpui_kit::EventEmitter<crate::today::Open> for LiveView {}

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
            board: Board::Breakout,
            trades: None,
            trade: None,
            error: None,
            tick: None,
            chart,
            fed_at: None,
            polls: 0,
            _poll: cx.spawn(async move |this, cx| {
                let mut n = 0u32;
                loop {
                    let v = api::flow().await;
                    let t = if n.is_multiple_of(TRADE_POLLS) {
                        Some(api::daytrading().await)
                    } else {
                        None
                    };
                    n += 1;
                    if this
                        .update(cx, |l, cx| {
                            match t {
                                Some(Ok(t)) => l.trades = Some(t),
                                Some(Err(e)) => l.error = Some(e),
                                None => {}
                            }
                            l.got(v, cx)
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor().timer(EVERY).await;
                }
            }),
            _load: None,
            _tick: None,
        }
    }

    fn chosen_trade(&self) -> Option<PaperTrade> {
        let key = self.trade.as_ref()?;
        paper_trades(self.trades.as_ref()?)
            .into_iter()
            .find(|t| &t.key() == key)
    }

    fn row(&self, sym: &str) -> Option<&Value> {
        self.flow.as_ref()?["board"]
            .as_array()?
            .iter()
            .find(|r| r["symbol"] == sym)
    }

    /// A new answer: the first row is chosen if nothing is, and the chosen share's chart takes
    /// its latest trade and lines.
    fn got(&mut self, v: Result<Value, String>, cx: &mut Context<Self>) {
        match v {
            Ok(v) => {
                self.flow = Some(v);
                self.error = None;
            }
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        }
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
        } else if let Some(sym) = self.selected.clone() {
            // Not one of the board's 100: its own live feed, so its chart still moves.
            let chart = self.chart.clone();
            self._tick = Some(cx.spawn(async move |this, cx| {
                let Ok(mut ticks) = api::live(std::slice::from_ref(&sym)).await else {
                    return;
                };
                let Some(t) = ticks.remove(&sym) else { return };
                let _ = this.update(cx, |l, cx| {
                    if l.selected.as_deref() != Some(sym.as_str()) {
                        return;
                    }
                    l.tick = Some(t.price);
                    if l.fed_at.as_deref() != Some(t.at.as_str())
                        && let Ok(at) = chrono::DateTime::parse_from_rfc3339(&t.at)
                    {
                        l.fed_at = Some(t.at.clone());
                        chart.update(cx, |c, cx| c.live(t.price, at.timestamp(), cx));
                    }
                    cx.notify();
                });
            }));
        }
        self.refresh_marks(cx);
        cx.notify();
    }

    /// The chart's lines: the chosen paper trade's in, stop and out on the other rules' table,
    /// else the chosen share's breakout lines at the chosen level.
    fn refresh_marks(&mut self, cx: &mut Context<Self>) {
        let level = settings::get(cx).level;
        let found = match self.board {
            Board::Others => self.chosen_trade().map(|t| t.marks()),
            Board::Breakout => self
                .selected
                .as_deref()
                .and_then(|s| self.row(s))
                .map(|r| marks(&at_level(r, level))),
        }
        .unwrap_or_default();
        let pal = crate::tokens::palette(cx);
        let lines = found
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

    fn select(&mut self, sym: String, cx: &mut Context<Self>) {
        self.selected = Some(sym.clone());
        self.fed_at = None;
        self.tick = None;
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
        // A fixed-height line, so the page never jumps when a refresh fails.
        // One line: a browser's fetch error carries its whole stack.
        let status = div()
            .h(crate::tokens::STATUS_LINE_H)
            .w_full()
            .truncate()
            .text_sm()
            .text_color(muted)
            .children(self.error.as_ref().map(|e| {
                format!(
                    "Couldn't refresh ({}); trying again.",
                    e.lines().next().unwrap_or("").trim()
                )
            }));
        let Some(v) = self.flow.as_ref() else {
            return page
                .child(status)
                .child(div().text_sm().child(match &self.error {
                    Some(_) => "The board hasn't loaded yet.",
                    None => "Loading…",
                }));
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
        let segments = h_flex()
            .gap_1()
            .children(Board::ALL.iter().map(|&(b, name)| {
                Button::new(("live-segment", b as usize))
                    .label(name)
                    .when(b == self.board, |x| x.primary())
                    .when(b != self.board, |x| x.outline())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.board = b;
                        this.refresh_marks(cx);
                        cx.notify();
                    }))
            }));
        let shown = sorted(&board, self.sort);
        let breakout = v_flex()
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
        let border = cx.theme().border;
        let (up, down) = {
            let p = crate::tokens::palette(cx);
            (p.up, p.down)
        };
        let widths = [
            // Wide enough for NSE's longest symbols (ULTRACEMCO, BAJAJFINSV) on one line.
            crate::tokens::COL_NUM_L,
            crate::tokens::COL_ACTION,
            crate::tokens::COL_NUM_S,
            crate::tokens::COL_MONEY,
            crate::tokens::COL_NUM_S,
            crate::tokens::COL_NUM_S,
            crate::tokens::COL_MONEY,
            crate::tokens::COL_NUM_L,
        ];
        let all = self.trades.as_ref().map(paper_trades).unwrap_or_default();
        let chosen = self.trade.clone();
        let tick = self.tick;
        let price_of = |t: &PaperTrade| {
            board
                .iter()
                .find(|b| b["symbol"] == t.symbol.as_str())
                .and_then(|b| b["price"].as_f64())
                .or(if selected.as_deref() == Some(t.symbol.as_str()) {
                    tick
                } else {
                    None
                })
        };
        let header = h_flex()
            .py_1()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .text_color(muted)
            .children(
                TRADE_HEAD
                    .iter()
                    .zip(widths)
                    .map(|(h, w)| div().w(w).pr_2().child(*h)),
            );
        let others = v_flex()
            .id("live-others")
            .w_full()
            .h(crate::tokens::LIVE_TRADES_H)
            .overflow_y_scroll()
            .child(div().pb_1().text_xs().text_color(muted).child(
                "Paper trades of rules that failed their tests. Each exits at its stop or at the time exit; none has a target.",
            ))
            .child(header)
            .when(all.is_empty(), |d| {
                d.child(div().py_1().text_sm().text_color(muted).child(if self.trades.is_none() {
                    "Loading…"
                } else {
                    "No paper trades yet: they appear while NSE, the US or currencies trade."
                }))
            })
            .children(all.iter().enumerate().map(|(i, t)| {
                let key = t.key();
                let on = chosen.as_ref() == Some(&key);
                let ink = crate::tokens::ink(if t.long { up } else { down }, cx);
                h_flex()
                    .id(("live-trade", i))
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .text_sm()
                    .cursor_pointer()
                    .when(on, |d| d.bg(cx.theme().secondary).font_weight(FontWeight::SEMIBOLD))
                    .hover(|d| d.bg(cx.theme().secondary))
                    .children(t.cells(level, money, price_of(t)).into_iter().zip(widths).enumerate().map(
                        |(c, (text, w))| {
                            let cell = div().w(w).pr_2();
                            if c == 2 {
                                // Outlined: a paper trade, never a call.
                                cell.child(
                                    div()
                                        .px_1()
                                        .rounded_md()
                                        .border(crate::tokens::OUTLINE_W)
                                        .border_color(ink)
                                        .text_color(ink)
                                        .child(text),
                                )
                            } else {
                                cell.child(text)
                            }
                        },
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trade = Some(key.clone());
                        this.select(key.0.clone(), cx);
                        this.refresh_marks(cx);
                    }))
            }));
        let title = selected
            .as_deref()
            .and_then(|s| self.row(s))
            .map(|r| board_line(&at_level(r, level)))
            .or(selected
                .clone()
                .map(|s| s.trim_end_matches(".NS").to_string()))
            .unwrap_or_default();
        let on_breakout = self.board == Board::Breakout;
        let picked = if on_breakout {
            None
        } else {
            self.chosen_trade()
        };
        let chart = v_flex()
            .flex_1()
            .gap_1()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(self.chart.clone())
            .when_some(picked, |d, t| {
                let study = &self.trades.as_ref().unwrap_or(&Value::Null)["intraday"]["study"];
                let sym = t.symbol.clone();
                d.children(
                    t.lines(level, money, study)
                        .map(|l| div().text_sm().child(l)),
                )
                .child(
                    h_flex().child(
                        Button::new("live-open")
                            .label("Open the whole answer")
                            .outline()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(crate::today::Open(sym.clone()))
                            })),
                    ),
                )
            });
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
            .child(div().text_sm().text_color(muted).child(NOT_ADVICE))
            .children(
                crate::experimental::flow_lines(v)
                    .into_iter()
                    .map(|l| div().text_sm().child(l)),
            );
        let warning = self
            .trades
            .as_ref()
            .and_then(|s| s["warning"].as_str())
            .unwrap_or("")
            .to_string();
        page.child(session)
            .child(h_flex().gap_3().child(segments).child(levels))
            .child(status)
            // The breakout board beside the chart; the wider trades table above it.
            .child(
                if on_breakout {
                    h_flex().gap_3().items_start().child(breakout).child(chart)
                } else {
                    v_flex().gap_3().child(others).child(chart)
                }
                .when(self.error.is_some(), |d| {
                    d.opacity(crate::tokens::STALE_OPACITY)
                }),
            )
            .when(on_breakout, |d| d.child(trades))
            .when(!on_breakout, |d| {
                d.child(div().text_sm().text_color(muted).child(warning))
                    .child(div().text_sm().text_color(muted).child(NOT_ADVICE))
            })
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
    fn paper_trades_read_as_rows_with_marks_lines_and_rupees() {
        let d = serde_json::json!({"intraday": {"live": {
            "US": [{"symbol": "DIS", "rule": "Opening range, 15 minutes", "side": "short", "minute": 30,
                    "exit_minute": 375, "entry": 134.6, "stop": 135.6, "now": 134.0, "so_far": 0.004,
                    "stopped": false, "done": true}],
            "NSE": [{"symbol": "TCS.NS", "rule": "Opening range, 15 minutes", "side": "long", "minute": 70,
                     "exit_minute": 360, "entry": 3500.0, "stop": 3465.0, "now": 3510.0, "so_far": 0.002,
                     "stopped": false, "done": false},
                    {"symbol": "INFY.NS", "rule": "VWAP pullback", "side": "long", "minute": 5,
                     "exit_minute": 360, "entry": 1500.0, "stop": 1490.0, "so_far": -0.0071,
                     "stopped": true, "done": true}]},
            "study": {"rows": [{"market": "NSE", "rule": "Opening range, 15 minutes", "side": "long",
                                "trades": 6700, "mean": -0.001, "passes": false}]}}});
        let t = paper_trades(&d);
        assert_eq!(
            t.iter().map(|t| t.symbol.as_str()).collect::<Vec<_>>(),
            ["TCS.NS", "INFY.NS", "DIS"]
        );
        // 1% stop at Medium: risk over the stop's distance, at most the level's leverage.
        let l = Level::Medium.limits();
        let size = (l.risk_share / 0.01).min(l.leverage);
        assert!((t[0].rupees(Level::Medium, 10_000.0) - 10_000.0 * size * 0.002).abs() < 1e-9);
        let cells = t[0].cells(Level::Medium, 10_000.0, Some(3520.5));
        assert_eq!(
            cells[..6],
            [
                "TCS",
                "Opening range, 15 minutes",
                "Long",
                "3,500.00 at 10:25",
                "3,465.00",
                "3,520.50"
            ]
        );
        assert_eq!(cells[7], "Open");
        assert_eq!(t[1].cells(Level::Safe, 1.0, None)[5], "—");
        assert_eq!((t[1].state(), t[2].state()), ("Stopped", "Out at close"));
        assert_eq!(t[2].cells(Level::Safe, 1.0, None)[3], "134.60 at 10:00");
        let kinds = |t: &PaperTrade| t.marks().iter().map(|m| m.1).collect::<Vec<_>>();
        assert_eq!(kinds(&t[0]), ["entry", "stop"]);
        assert_eq!(kinds(&t[1]), ["entry", "stop"]);
        assert_eq!(kinds(&t[2]), ["entry", "stop", "exit"]);
        let [trade, result, record] = t[0].lines(Level::Medium, 10_000.0, &d["intraday"]["study"]);
        assert_eq!(
            trade,
            "Paper trade: long at 3,500.00 at 10:25, stop 3,465.00, out at 15:15 at the latest."
        );
        assert!(
            result.starts_with("So far on ₹10,000 at Medium: "),
            "{result}"
        );
        assert_eq!(
            record,
            "This rule did not pass its test on NSE: −0.10% a trade over 6,700 trades after costs. Not a proven edge."
        );
        assert!(
            t[2].lines(Level::Safe, 1.0, &d["intraday"]["study"])[2]
                .contains("not tested on US shares")
        );
        assert!(t[1].lines(Level::Safe, 1.0, &Value::Null)[0].ends_with("; stopped at 1,490.00."));
        // Markets closed: the last session's rows, all over.
        let closed = serde_json::json!({"intraday": {"live": {}, "last_session": {"NSE": {"date": "2026-12-23",
            "rows": [{"symbol": "A.NS", "rule": "R", "side": "short", "entry": 10.0, "stop": 10.1, "now": 9.9, "so_far": 0.01}]}}}});
        let c = paper_trades(&closed);
        assert_eq!(
            (c.len(), c[0].state(), c[0].long),
            (1, "Out at close", false)
        );
        assert!(paper_trades(&serde_json::json!({})).is_empty());
        // Before NSE opens, the US session that just closed is still "live": NSE's last session
        // still shows, first (seen on 24 Dec, 03:45 IST).
        let mut mixed = closed.clone();
        mixed["intraday"]["live"] = serde_json::json!({"US": [{"symbol": "NVDA", "rule": "R",
            "side": "long", "entry": 1.0, "stop": 0.9, "so_far": 0.0, "done": true}]});
        let m = paper_trades(&mixed);
        assert_eq!(
            m.iter().map(|t| t.symbol.as_str()).collect::<Vec<_>>(),
            ["A.NS", "NVDA"]
        );
    }

    /// FAILURES 2f: a failed refresh keeps the last board (shown dimmed) and says why, instead of
    /// "Loading…" for ever.
    #[gpui_kit::test]
    async fn a_failed_refresh_keeps_the_last_board(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext as _;
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::settings::init(cx);
        });
        let live = cx.update(|cx| cx.new(super::LiveView::new));
        cx.update(|cx| {
            live.update(cx, |l, cx| {
                l.got(Ok(serde_json::json!({"board": []})), cx);
                l.got(Err("timed out".to_string()), cx);
                assert!(l.flow.is_some(), "the last board stays");
                assert_eq!(l.error.as_deref(), Some("timed out"));
                l.got(Ok(serde_json::json!({"board": []})), cx);
                assert!(
                    l.error.is_none(),
                    "and the warning goes when a refresh works"
                );
            })
        });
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
