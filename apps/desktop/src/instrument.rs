//! One instrument: what to do (from `gm_domain::analysis::plain`), where ₹10,000 could be, the
//! candles, and the maths behind it on request.
use gm_domain::analysis::{
    DEPOSIT_RATE,
    plain::{Bin, Pnl, RangeRow, Verdict, mountain, pct_of, pnl},
    warnings::StudyRow,
};
use gpui_kit::component::{
    ActiveTheme, Selectable as _,
    button::{Button, ButtonVariants as _},
    chart::BarChart,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    Window, div, relative,
};

use crate::{api, chart::PriceChart, fmt};

const AMOUNT: f64 = 10_000.0;
/// After typing in the amount, goal or limit, wait this long before asking for the odds.
const TYPING_PAUSE: std::time::Duration = std::time::Duration::from_millis(600);
/// The live price is asked for this often while the market is open: the server answers with
/// the stream's latest tick (about 2 s behind on NSE), so a faster poll would show nothing new.
const LIVE_POLL: std::time::Duration = std::time::Duration::from_secs(2);
/// While the market is closed the price is still checked, this often, so a screen opened
/// before the open (or left open overnight) starts moving within half a minute of it.
const CLOSED_POLL: std::time::Duration = std::time::Duration::from_secs(30);
/// The futures are recomputed from the live price once it has moved this much (0.1%)...
const REANCHOR_MOVE: f64 = 0.001;
/// ...and at most every this many polls (about 15 s), so a busy tape doesn't restart the
/// simulation every poll. Polls are counted, not timed: the browser has no `Instant`.
const REANCHOR_EVERY_POLLS: usize = 8;
/// The chart's intraday bars and today's bar are fetched again every this many polls (a minute).
const REFETCH_POLLS: usize = 30;

enum Load {
    /// Nothing open yet: the search, and where to find things.
    Empty,
    Loading(String),
    Failed(String),
    Ready(Box<api::Instrument>),
}

pub struct InstrumentView {
    search: Entity<InputState>,
    range: &'static str,
    chart: Entity<PriceChart>,
    /// "Compare with…": another symbol drawn over the price chart (0.23).
    versus_in: Entity<InputState>,
    versus_note: Option<String>,
    _versus_task: Option<Task<()>>,
    futures: Entity<crate::futures::FuturesView>,
    /// The screen the Back button returns to ("Explore"), when Instrument was opened from one.
    back: Option<&'static str>,
    amount: Entity<InputState>,
    /// "I want to make ₹" and "the most I'd lose ₹", and the odds for them.
    goal_in: Entity<InputState>,
    limit_in: Entity<InputState>,
    goals: Option<Result<Vec<gm_domain::analysis::goal::GoalRow>, String>>,
    _goal_task: Option<Task<()>>,
    /// Today's cautions for the listing shown (NSE and BSE only): (symbol, flags, the study).
    warned: Option<(String, api::Warned, Vec<StudyRow>)>,
    /// The company's statements and yearly ratios (`/api/v1/fundamentals`): (symbol, answer).
    company: Option<(String, Result<serde_json::Value, String>)>,
    _company_task: Option<Task<()>>,
    /// What the company says: numbers, announcements, reasons (0.26).
    story: Option<(String, Result<serde_json::Value, String>)>,
    _story_task: Option<Task<()>>,
    /// The business in plain words (0.27).
    business_brief: Option<(String, String)>,
    /// Suggestions while typing (0.27).
    hits: Vec<api::Hit>,
    _hits_task: Option<Task<()>>,
    /// Why, from four sides (0.26).
    why: Option<(String, Result<serde_json::Value, String>)>,
    _why_task: Option<Task<()>>,
    /// Charts vs maths (0.26).
    signals: Option<(String, Result<serde_json::Value, String>)>,
    _signals_task: Option<Task<()>>,
    /// The partner's 5-Star Setup check for the instrument shown: (symbol, answer).
    setup: Option<(String, Result<serde_json::Value, String>)>,
    _setup_task: Option<Task<()>>,
    /// Gemini's plain words for the answer shown: (symbol, text, who worded it).
    explained: Option<(String, String, String)>,
    _explain_task: Option<Task<()>>,
    _warn_task: Option<Task<()>>,
    /// The holding period whose mountain is shown (click a row to change it).
    selected: usize,
    state: Load,
    /// Set while showing the last copy from disk: its time.
    stale: Option<String>,
    show_maths: bool,
    /// The latest trade for the instrument shown, refreshed while its market is open.
    live: Option<(String, api::Quote)>,
    /// Live polls since the futures were last re-anchored to a live price.
    polls_since_reanchor: usize,
    /// Live polls since the intraday and today's bars were last fetched.
    polls_since_refetch: usize,
    _chart_task: Option<Task<()>>,
    _today_task: Option<Task<()>>,
    /// Search results to pick from, and the exchange they are filtered to.
    found: Option<Result<api::Found, String>>,
    filter: Option<String>,
    _task: Option<Task<()>>,
    _search: Option<Task<()>>,
    _poll: Task<()>,
}

/// Suggestions shown while typing, the pause before asking (coalesces fast typing), and the
/// longer pause before Yahoo's wider search is added.
const SUGGESTIONS: usize = 8;
const QUICK_PAUSE: std::time::Duration = std::time::Duration::from_millis(60);
const WIDE_PAUSE: std::time::Duration = std::time::Duration::from_millis(350);

/// The Back button was pressed: the shell opens the screen this was opened from.
pub struct Back;

impl gpui_kit::EventEmitter<Back> for InstrumentView {}

impl InstrumentView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Type a name or symbol (e.g. Reliance, ^NSEI, gold, Apple)")
        });
        cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
            let text = state.read(cx).value().to_string();
            match event {
                InputEvent::Change => this.suggest(text, cx),
                // Enter opens the top suggestion, or searches everywhere when there is none.
                InputEvent::PressEnter { .. } => {
                    let top = this.hits.first().map(|h| h.symbol.clone());
                    this.hits.clear();
                    this._hits_task = None;
                    this.find(top.unwrap_or(text), None, cx);
                }
                _ => {}
            }
        })
        .detach();
        let prefs = crate::settings::get(cx).clone();
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("10000"));
        let goal_in = cx.new(|cx| {
            let s = InputState::new(window, cx).placeholder("say ₹1,000");
            if prefs.goal > 0.0 {
                s.default_value(format!("{}", prefs.goal))
            } else {
                s
            }
        });
        let limit_in =
            cx.new(|cx| InputState::new(window, cx).default_value(format!("{}", prefs.max_loss)));
        for input in [&amount, &goal_in, &limit_in] {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.ask_goal(true, cx);
                }
                cx.notify();
            })
            .detach();
        }
        // Opens empty unless a symbol is given (screenshots).
        let symbol = std::env::var("GM_DESKTOP_SYMBOL").ok();
        let chart = cx.new(|_| PriceChart::new());
        // A short range (1D, 3D, 1W, 1M) asks for intraday bars.
        cx.subscribe(&chart, |this, _, want: &crate::chart::WantIntraday, cx| {
            this.fetch_intraday(want.0, cx)
        })
        .detach();
        let versus_in = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Compare with… (NIFTY 50, a share, gold), Enter")
        });
        cx.subscribe(&versus_in, |this, state, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let text = state.read(cx).value().trim().to_string();
                this.compare_with(text, cx);
            }
        })
        .detach();
        let mut view = Self {
            search,
            versus_in,
            versus_note: None,
            _versus_task: None,
            range: "1y",
            chart: chart.clone(),
            futures: cx.new(|_| crate::futures::FuturesView::new()),
            amount,
            goal_in,
            limit_in,
            goals: None,
            warned: None,
            _warn_task: None,
            explained: None,
            _explain_task: None,
            setup: None,
            _setup_task: None,
            company: None,
            _company_task: None,
            story: None,
            _story_task: None,
            business_brief: None,
            hits: Vec::new(),
            _hits_task: None,
            signals: None,
            _signals_task: None,
            why: None,
            _why_task: None,
            _goal_task: None,
            selected: 3,
            state: Load::Empty,
            back: None,
            stale: None,
            show_maths: std::env::var("GM_DESKTOP_MATHS").is_ok(),
            live: None,
            polls_since_reanchor: REANCHOR_EVERY_POLLS,
            polls_since_refetch: REFETCH_POLLS,
            _chart_task: None,
            _today_task: None,
            found: None,
            filter: None,
            _task: None,
            _search: None,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    let Ok(symbol) = this.update(cx, |v, _| v.wants_quote()) else {
                        break;
                    };
                    if let Some(symbol) = symbol
                        && let Ok(q) = api::quote(&symbol).await
                    {
                        let _ = this.update(cx, |v, cx| {
                            v.live_chart(&q, cx);
                            v.live = Some((symbol, q));
                            v.reanchor(cx);
                            cx.notify();
                        });
                    }
                    let wait = this.update(cx, |v, _| v.poll_wait()).unwrap_or(LIVE_POLL);
                    cx.background_executor().timer(wait).await;
                }
            }),
        };
        if let Some(symbol) = symbol {
            view.load(symbol, cx);
        }
        // Screenshots: GM_DESKTOP_QUERY=reli shows the suggestions for that text, as if typed.
        if let Ok(q) = std::env::var("GM_DESKTOP_QUERY") {
            view.suggest(q, cx);
        }
        // Screenshots: GM_DESKTOP_VERSUS=^NSEI draws it over the chart.
        if let Ok(v) = std::env::var("GM_DESKTOP_VERSUS") {
            view.compare_with(v, cx);
        }
        view
    }

    /// The symbol whose price to check now: the one shown, open market or not (a closed market
    /// is only checked less often, so the screen wakes up when it opens).
    fn wants_quote(&self) -> Option<String> {
        let Load::Ready(i) = &self.state else {
            return None;
        };
        Some(i.symbol.clone())
    }

    /// How long to wait before the next price check.
    fn poll_wait(&self) -> std::time::Duration {
        match &self.state {
            Load::Ready(i) => poll_wait(&self.live, &i.symbol),
            _ => LIVE_POLL,
        }
    }

    /// Suggestions as the user types (0.27): the server's own lists at once, then Yahoo's
    /// matches added after a short pause.
    fn suggest(&mut self, text: String, cx: &mut Context<Self>) {
        let t = text.trim().to_string();
        if t.is_empty() {
            self.hits.clear();
            self._hits_task = None;
            return cx.notify();
        }
        self._hits_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(QUICK_PAUSE).await;
            if let Ok(f) = api::quick_search(&t).await {
                this.update(cx, |v, cx| {
                    v.hits = f.results.into_iter().take(SUGGESTIONS).collect();
                    cx.notify();
                })
                .ok();
            }
            if t.chars().count() < 2 {
                return;
            }
            cx.background_executor().timer(WIDE_PAUSE).await;
            if let Ok(f) = api::search(&t, None).await {
                this.update(cx, |v, cx| {
                    for h in f.results {
                        if v.hits.len() < SUGGESTIONS
                            && !v.hits.iter().any(|x| x.symbol == h.symbol)
                        {
                            v.hits.push(h);
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// A typed symbol opens at once; a name shows the matches to pick from (one match opens).
    fn find(&mut self, text: String, exchange: Option<String>, cx: &mut Context<Self>) {
        let t = text.trim().to_string();
        if t.is_empty() {
            return self.clear(cx);
        }
        if exchange.is_none()
            && (t.contains(['.', '^', '='])
                || t.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
        {
            self.found = None;
            return self.load(t, cx);
        }
        self.filter = exchange.clone();
        self._search = Some(cx.spawn(async move |this, cx| {
            let result = api::search(&t, exchange.as_deref()).await;
            this.update(cx, |v, cx| {
                match &result {
                    Ok(f) if f.results.len() == 1 && v.filter.is_none() => {
                        let s = f.results[0].symbol.clone();
                        v.found = None;
                        v.load(s, cx);
                    }
                    _ => v.found = Some(result),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn number(input: &Entity<InputState>, cx: &App) -> f64 {
        input
            .read(cx)
            .value()
            .replace([',', '₹', ' '], "")
            .parse()
            .unwrap_or(0.0)
    }

    /// The 5-Star Setup check, for shares only (indices, FX, gold and crypto have no base to
    /// break out of in the book's sense).
    /// The instrument shown is one company's shares: the company and 5-Star cards are for those
    /// only (not ETFs such as GOLDBEES, indices, currencies, futures or coins).
    fn is_share(&self) -> bool {
        let Load::Ready(i) = &self.state else {
            return false;
        };
        match i.class() {
            Some(c) => c == gm_domain::asset::AssetClass::Share,
            // An answer saved before 0.18 has no class: judge by the symbol, as before.
            None => !(i.symbol.starts_with('^') || i.symbol.contains('=')),
        }
    }

    fn ask_setup(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let symbol = i.symbol.clone();
        // Why, from its sides: for every instrument, each by its own logic (0.27).
        if !self.why.as_ref().is_some_and(|(s, _)| *s == symbol) {
            let s4 = symbol.clone();
            self._why_task = Some(cx.spawn(async move |this, cx| {
                let got = api::why(&s4).await;
                this.update(cx, |v, cx| {
                    v.why = Some((s4, got));
                    cx.notify();
                })
                .ok();
            }));
        }
        if !self.is_share() {
            self.setup = None;
            return;
        }
        if self.setup.as_ref().is_some_and(|(s, _)| *s == symbol) {
            return;
        }
        let s = symbol.clone();
        let s2 = s.clone();
        let s3 = s.clone();
        self._signals_task = Some(cx.spawn(async move |this, cx| {
            let got = api::chart_signals(&s3).await;
            this.update(cx, |v, cx| {
                v.signals = Some((s3, got));
                cx.notify();
            })
            .ok();
        }));
        self._story_task = Some(cx.spawn(async move |this, cx| {
            let got = api::company(&s2).await;
            let facts = got.as_ref().ok().map(business_facts);
            this.update(cx, |v, cx| {
                v.story = Some((s2.clone(), got));
                cx.notify();
            })
            .ok();
            // What it does and what drives its demand, in plain words (Gemini, numbers checked).
            if let Some(facts) = facts
                && let Ok(Some((text, _))) = api::explain(
                    "what this company does, who buys from it and what drives its demand",
                    &facts,
                )
                .await
            {
                this.update(cx, |v, cx| {
                    v.business_brief = Some((s2, text));
                    cx.notify();
                })
                .ok();
            }
        }));
        self._company_task = Some(cx.spawn(async move |this, cx| {
            let got = api::fundamentals(&s).await;
            this.update(cx, |v, cx| {
                v.company = Some((s, got));
                cx.notify();
            })
            .ok();
        }));
        self._setup_task = Some(cx.spawn(async move |this, cx| {
            let got = api::setup(&symbol, SETUP_CAPITAL).await;
            this.update(cx, |v, cx| {
                v.setup = Some((symbol, got));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks Gemini to put the answer shown in plain words, from the very numbers on screen
    /// (once per instrument: the server keeps the reply for the same facts).
    fn ask_explanation(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        if self
            .explained
            .as_ref()
            .is_some_and(|(s, _, _)| *s == i.symbol)
        {
            return;
        }
        let symbol = i.symbol.clone();
        let facts = explain_facts(i);
        self._explain_task = Some(cx.spawn(async move |this, cx| {
            let Ok(Some((text, writer))) =
                api::explain("the answer for one instrument", &facts).await
            else {
                return;
            };
            this.update(cx, |v, cx| {
                v.explained = Some((symbol, text, writer));
                cx.notify();
            })
            .ok();
        }));
    }

    /// Asks for the goal odds of the instrument shown, after a pause when typing.
    /// Today's cautions for an NSE or BSE listing, from NSE's daily file.
    fn ask_warnings(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let symbol = i.symbol.clone();
        self.warned = None;
        if !(symbol.ends_with(".NS") || symbol.ends_with(".BO")) {
            return;
        }
        self._warn_task = Some(cx.spawn(async move |this, cx| {
            let found = api::warnings(Some(&symbol))
                .await
                .ok()
                .and_then(|w| w.listings.into_iter().next().map(|l| (l, w.study)));
            this.update(cx, |v, cx| {
                v.warned = found.map(|(w, study)| (symbol, w, study));
                cx.notify();
            })
            .ok();
        }));
    }

    fn ask_goal(&mut self, after_typing: bool, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let symbol = i.symbol.clone();
        let amount = Self::number(&self.amount, cx).max(1.0);
        let goal = Self::number(&self.goal_in, cx).max(0.0);
        let limit = Self::number(&self.limit_in, cx).max(0.0);
        self._goal_task = Some(cx.spawn(async move |this, cx| {
            if after_typing {
                cx.background_executor().timer(TYPING_PAUSE).await;
            }
            let rows = api::goal(&symbol, amount, goal, limit).await;
            this.update(cx, |v, cx| {
                v.goals = Some(rows);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Nothing open (the address `#/instrument`). Drops a search still running, so it can't
    /// open something a moment later.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.state = Load::Empty;
        self.found = None;
        self.stale = None;
        self._task = None;
        self._search = None;
        cx.notify();
    }

    /// Where the Back button goes, named; None hides it.
    pub fn set_back(&mut self, to: Option<&'static str>) {
        self.back = to;
    }

    /// A name or symbol is still being looked up or loaded.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    pub fn is_loading(&self) -> bool {
        matches!(self.state, Load::Loading(_))
    }

    pub fn load(&mut self, text: String, cx: &mut Context<Self>) {
        // A search still running would replace this a moment later.
        self._search = None;
        self.found = None;
        self.hits.clear();
        self._hits_task = None;
        self.state = Load::Loading(text.clone());
        self.stale = None;
        // The last copy at once, if this instrument was opened before.
        let t = text.clone();
        if let Some((i, at)) = api::from_disk(|| async {
            let s = api::resolve(&t).await?;
            api::instrument(&s, "10y", DEPOSIT_RATE).await
        }) {
            let bars = i.bars.clone();
            let n = sessions(self.range);
            self.chart.update(cx, |c, cx| c.set(bars, n, cx));
            // Today's bar at the next live poll, not a minute later: new bars drop it.
            self.polls_since_refetch = REFETCH_POLLS;
            let (sym, price, bars) = (i.symbol.clone(), i.price, i.bars.clone());
            let tested = tested_ranges(&i.plain.ranges);
            self.futures
                .update(cx, |f, cx| f.set(sym, price, bars, tested, cx));
            self.state = Load::Ready(Box::new(i));
            self.stale = Some(at);
            self.ask_goal(false, cx);
            self.ask_warnings(cx);
            self.ask_explanation(cx);
            self.ask_setup(cx);
        }
        self._task = Some(cx.spawn(async move |this, cx| {
            // Ten years once; the range tabs only move the chart's window.
            let result = async {
                let s = api::resolve(&text).await?;
                api::instrument(&s, "10y", DEPOSIT_RATE).await
            }
            .await;
            this.update(cx, |view, cx| {
                if let (Err(e), Load::Ready(_)) = (&result, &view.state) {
                    // Keep the copy on screen; say it couldn't be refreshed, and why.
                    eprintln!("instrument refresh failed: {e}");
                    view.stale = view
                        .stale
                        .take()
                        .map(|at| format!("{at} IST · couldn't refresh: {e}"));
                    return cx.notify();
                }
                view.stale = None;
                view.state = match result {
                    Ok(i) => {
                        let sessions = sessions(view.range);
                        let bars = i.bars.clone();
                        view.chart.update(cx, |c, cx| c.set(bars, sessions, cx));
                        view.polls_since_refetch = REFETCH_POLLS;
                        // Screenshots of a short range: GM_DESKTOP_RANGE=1d|3d|1w|1mo.
                        let short = match std::env::var("GM_DESKTOP_RANGE").as_deref() {
                            Ok("1d") => Some("1d"),
                            Ok("3d") => Some("3d"),
                            Ok("1w") => Some("5d"),
                            Ok("1mo") => Some("1mo"),
                            _ => None,
                        };
                        if let Some(r) = short {
                            view.fetch_intraday(r, cx);
                        }
                        let (sym, price, bars) = (i.symbol.clone(), i.price, i.bars.clone());
                        let tested = tested_ranges(&i.plain.ranges);
                        view.futures
                            .update(cx, |f, cx| f.set(sym, price, bars, tested, cx));
                        crate::settings::remember(cx, &i.symbol);
                        view.goals = None;
                        view.state = Load::Ready(Box::new(i));
                        view.ask_goal(false, cx);
                        view.ask_warnings(cx);
                        view.ask_explanation(cx);
                        view.ask_setup(cx);
                        return cx.notify();
                    }
                    Err(e) => Load::Failed(e),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

impl InstrumentView {
    /// Every live quote moves the chart: the last intraday bar, or today's daily bar. Once a
    /// minute (`REFETCH_POLLS`) the intraday bars and today's bar are fetched again, so ticks
    /// missed between polls are filled in.
    fn live_chart(&mut self, q: &api::Quote, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let symbol = i.symbol.clone();
        if !q.market_open {
            return;
        }
        let at = q
            .last_trade_at
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp());
        self.polls_since_refetch += 1;
        if self.polls_since_refetch >= REFETCH_POLLS {
            self.polls_since_refetch = 0;
            if let Some(range) = self.chart.read(cx).intraday_range() {
                self.fetch_intraday(range, cx);
            }
            self.fetch_today(symbol, cx);
        }
        if let Some(at) = at {
            let price = q.last_price;
            self.chart.update(cx, |c, cx| c.live(price, at, cx));
        }
    }

    /// Intraday bars for a short range of the instrument shown.
    /// Looks the text up and draws its 10 years of daily closes over the price chart, rebased.
    fn compare_with(&mut self, text: String, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        self.versus_note = Some(format!("Looking up “{text}”…"));
        let chart = self.chart.clone();
        self._versus_task = Some(cx.spawn(async move |this, cx| {
            let got = match api::resolve(&text).await {
                Ok(s) => api::bars(&s, "10y").await.map(|b| (s, b)),
                Err(e) => Err(e),
            };
            this.update(cx, |v, cx| {
                v.versus_note = match got {
                    Ok((s, bars)) => {
                        let note = format!("{s} drawn from the same starting price");
                        chart.update(cx, |c, cx| c.set_versus(Some((s, bars)), cx));
                        Some(note)
                    }
                    Err(e) => Some(e),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn fetch_intraday(&mut self, range: &'static str, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let symbol = i.symbol.clone();
        let chart = self.chart.clone();
        self._chart_task = Some(cx.spawn(async move |_, cx| {
            if let Ok(points) = api::intraday(&symbol, range).await {
                chart.update(cx, |c, cx| c.set_intraday(range, &points, cx));
            }
        }));
    }

    /// Today's session so far as the last daily bar (from today's 1-minute bars).
    fn fetch_today(&mut self, symbol: String, cx: &mut Context<Self>) {
        let chart = self.chart.clone();
        self._today_task = Some(cx.spawn(async move |_, cx| {
            let Ok(points) = api::intraday(&symbol, "1d").await else {
                return;
            };
            if let Some(bar) = crate::chart::today_bar(&points) {
                chart.update(cx, |c, cx| c.set_today(bar, cx));
            }
        }));
    }

    /// Recomputes the futures from the live price once it has moved `REANCHOR_MOVE` from the
    /// price they start at, at most every `REANCHOR_EVERY`: the fan, the chance of ending higher
    /// and the most likely area then follow the market during the session.
    fn reanchor(&mut self, cx: &mut Context<Self>) {
        let Load::Ready(i) = &self.state else { return };
        let Some((symbol, q)) = &self.live else {
            return;
        };
        if *symbol != i.symbol || !q.market_open {
            return;
        }
        let live = q.last_price;
        self.futures.update(cx, |f, cx| f.set_live(live, cx));
        let from = self.futures.read(cx).anchored_at();
        self.polls_since_reanchor += 1;
        if should_reanchor(from, q.last_price, self.polls_since_reanchor) {
            self.polls_since_reanchor = 0;
            let (sym, price, bars) = (i.symbol.clone(), q.last_price, i.bars.clone());
            let tested = tested_ranges(&i.plain.ranges);
            self.futures
                .update(cx, |f, cx| f.set(sym, price, bars, tested, cx));
        }
    }

    /// The symbol shown or being opened, for the web address; None when nothing is open.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
    pub fn symbol(&self) -> Option<String> {
        match &self.state {
            Load::Ready(i) => Some(i.symbol.clone()),
            Load::Loading(t) => Some(t.clone()),
            Load::Empty | Load::Failed(_) => None,
        }
    }

    /// Matches to pick from, with a chip per exchange they came from.
    fn results(&self, found: &Result<api::Found, String>, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = cx.theme();
        let (muted, danger, hover) = (t.muted_foreground, t.danger, t.list_hover);
        let f = match found {
            Err(e) => {
                return div()
                    .mt_2()
                    .text_color(danger)
                    .child(SharedString::from(e.clone()));
            }
            Ok(f) if f.results.is_empty() => {
                return div()
                    .mt_2()
                    .text_color(muted)
                    .child("Nothing found. Try a symbol (RELIANCE.NS) or another spelling.");
            }
            Ok(f) => f,
        };
        let q = self.search.read(cx).value().to_string();
        let chips = h_flex().flex_wrap().gap_1().children(
            std::iter::once(("All".to_string(), None))
                .chain(f.markets.iter().map(|m| {
                    (
                        format!("{} · {} ({})", m.exchange, m.country, m.count),
                        Some(m.exchange.clone()),
                    )
                }))
                .enumerate()
                .map(|(ix, (label, ex))| {
                    let q = q.clone();
                    Button::new(("market", ix))
                        .label(label)
                        .ghost()
                        .compact()
                        .selected(self.filter == ex)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.find(q.clone(), ex.clone(), cx)),
                        )
                }),
        );
        let rows = f.results.iter().enumerate().map(|(ix, h)| {
            let symbol = h.symbol.clone();
            h_flex()
                .id(("hit", ix))
                .gap_3()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(|s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| this.load(symbol.clone(), cx)))
                .child(
                    div()
                        .w(crate::tokens::COL_LABEL)
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(h.symbol.clone()),
                )
                .child(div().flex_1().min_w_0().child(h.name.clone()))
                .child(
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(format!("{} · {} · {}", h.exchange, h.country, h.quote_type)),
                )
        });
        let source = (f.sources.first().map(String::as_str) != Some("Yahoo")
            && !f.sources.is_empty())
        .then(|| {
            format!(
                "Yahoo found nothing; these came from {}.",
                f.sources.join(" and ")
            )
        });
        v_flex()
            .mt_2()
            .gap_1()
            .child(chips)
            .children(source.map(|s| div().text_xs().text_color(muted).child(s)))
            .children(rows)
    }
}

impl InstrumentView {
    /// "I want to make ₹X": the odds for each period from the instrument's own past stretches,
    /// next to the loss limit, and what goal was realistic.
    fn goal_block(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = cx.theme();
        let (muted, danger) = (t.muted_foreground, t.danger);
        let goal = Self::number(&self.goal_in, cx);
        let limit = Self::number(&self.limit_in, cx);
        let rs = |v: f64| fmt::money(v, "INR");
        let pct = |c: f64| format!("{:.0}%", c * 100.0);
        let inputs = h_flex()
            .gap_3()
            .items_center()
            .child(div().child("I want to make ₹"))
            .child(
                div()
                    .w(crate::tokens::INPUT_S)
                    .child(Input::new(&self.goal_in)),
            )
            .child(div().child("Most I'd lose ₹"))
            .child(
                div()
                    .w(crate::tokens::INPUT_S)
                    .child(Input::new(&self.limit_in)),
            );
        let rows = match &self.goals {
            None => div().text_color(muted).child("Working out the odds…"),
            Some(Err(e)) => div().text_color(danger).child(SharedString::from(e.clone())),
            Some(Ok(rows)) => v_flex().gap_2().children(rows.iter().map(|r| {
                let realistic = format!(
                    "Realistic, after costs: at their best, 50% of past stretches got to {} and 67% to {}; 50% ended above {}.",
                    rs(r.realistic_touch_half),
                    rs(r.realistic_touch_two_in_three),
                    rs(r.realistic_end_half)
                );
                let mut cell = v_flex().flex_1().min_w_0();
                if goal > 0.0 {
                    cell = cell
                        .child(div().child(format!(
                            "Ended at {}+ after costs in {} of past stretches · reached it on the way in {}{}",
                            rs(goal),
                            pct(r.ends_at_goal),
                            pct(r.touches_goal),
                            r.median_days_to_goal
                                .map_or(String::new(), |d| format!(", typically by day {d:.0}"))
                        )))
                        .child(div().text_sm().child(format!(
                            "Came first: your goal {} · your {} limit {} · neither {}",
                            pct(r.goal_first),
                            rs(limit),
                            pct(r.limit_first),
                            pct(r.neither)
                        )));
                }
                h_flex()
                    .gap_4()
                    .items_start()
                    .child(
                        div()
                            .w(crate::tokens::COL_NUM_S)
                            .flex_none()
                            .font_weight(FontWeight::BOLD)
                            .child(period_label(r.horizon_days)),
                    )
                    .child(cell.child(div().text_sm().text_color(muted).child(realistic)))
            })),
        };
        v_flex()
            .mt_6()
            .gap_2()
            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Your goal"))
            .child(inputs)
            .child(div().text_sm().text_color(muted).child(if goal > 0.0 {
                "From every past stretch of each length in its ten years, after costs. \"Reached on the way\" is if you sell the moment you hit the goal; \"came first\" is a take-profit against a stop-loss. Past stretches, not a promise."
            } else {
                "Type the profit you want to see how often it was reached. Until then: what was realistic, from every past stretch of each length, after costs."
            }))
            .child(rows)
    }
}

fn period_label(days: usize) -> &'static str {
    match days {
        1 => "1 day",
        3 => "3 days",
        5 => "1 week",
        21 => "1 month",
        63 => "3 months",
        _ => "",
    }
}

/// What the data checks found on the price history, in a line or a short list.
/// Today's cautions for this listing: what stood out, with its facts. Never buy or sell.
/// What the study found, in one sentence for the warnings: how much more often a big move
/// followed, and that its direction was a coin flip.
pub(crate) fn study_line(study: &[StudyRow]) -> String {
    let lifts: Vec<f64> = study
        .iter()
        .filter(|r| r.proven && r.base_test > 0.0)
        .map(|r| r.hit_test / r.base_test)
        .collect();
    if lifts.is_empty() {
        return "Cautions, never buy or sell: no sign has yet been shown to come before big moves more often than an ordinary day.".into();
    }
    let (lo, hi) = lifts
        .iter()
        .fold((f64::MAX, 0.0f64), |(a, b), &x| (a.min(x), b.max(x)));
    format!(
        "Tested on a year the signs weren't tuned on: after {} of these {} signs a big move within a week came {lo:.1} to {hi:.1} times as often as on an ordinary day. Which way it went was close to a coin flip, so these signs warn of big swings and never say buy or sell.",
        lifts.len(),
        study.len()
    )
}

fn warning_banner(w: &api::Warned, study: &[StudyRow], cx: &App) -> gpui_kit::Div {
    use gm_domain::analysis::warnings::Risk;
    let t = cx.theme();
    let (title, color) = match w.risk {
        Risk::Manipulation => ("Manipulation risk today: don't chase this", t.danger),
        Risk::Unusual => ("Unusual activity today", t.warning),
    };
    crate::ui::card(cx)
        .mt_3()
        .gap_1()
        .border_color(color)
        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(color).child(title))
        .children(w.flags.iter().map(|f| {
            // Each sign with what followed it in the test year.
            let record = study
                .iter()
                .find(|r| r.detector == f.detector && r.proven)
                .map(|r| {
                    format!(
                        " After this sign last year, a big move followed within a week {:.0}% of the time, against {:.0}% after an ordinary day.",
                        r.hit_test * 100.0,
                        r.base_test * 100.0
                    )
                })
                .unwrap_or_default();
            div().text_sm().child(format!("• {}{record}", f.fact))
        }))
        .child(div().text_xs().text_color(t.muted_foreground).child(
            "From NSE's daily file, against this share's own last 60 sessions. A caution, not a call: it says something unusual happened, not which way the price goes next.",
        ))
}

fn quality_note(q: &serde_json::Value, cx: &App) -> gpui_kit::Div {
    let t = cx.theme();
    let warnings: Vec<String> = q["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w.as_str().map(str::to_string))
        .collect();
    if q["passed"].as_bool() == Some(true) && warnings.is_empty() {
        return div().mt_1().text_xs().text_color(t.muted_foreground).child(format!(
            "Data checks passed: {} days from {} to {}, no impossible prices, gaps or stale data.",
            q["n_bars"], q["first_date"].as_str().unwrap_or("?"), q["last_date"].as_str().unwrap_or("?")
        ));
    }
    v_flex()
        .mt_1()
        .text_xs()
        .text_color(t.warning)
        .child("Checks on the price data found:")
        .children(warnings.into_iter().map(|w| div().child(format!("• {w}"))))
}

/// How the instrument's 9-in-10 ranges held on unseen past periods: (days, held, tested).
/// Whether the futures should start again from the live price: it moved at least
/// `REANCHOR_MOVE` from where they start, and `REANCHOR_EVERY_POLLS` polls have passed.
fn should_reanchor(from: f64, live: f64, polls: usize) -> bool {
    from > 0.0 && (live / from - 1.0).abs() >= REANCHOR_MOVE && polls >= REANCHOR_EVERY_POLLS
}

/// ponytail: one capital for the check, said on the card; sizes scale with it. Add a saved
/// capital setting when someone sizes real trades here.
const SETUP_CAPITAL: f64 = 1_000_000.0;
/// Above this share of the capital in one stock, the card says so.
const CONCENTRATED: f64 = 0.25;

impl InstrumentView {
    /// The company's last four years in plain rows; nothing for indices, currencies and coins.
    /// Fixed minimum height while it loads, so the page doesn't move.
    fn company_card(&self, symbol: &str, cx: &App) -> Option<gpui_kit::Div> {
        if !self.is_share() {
            return None;
        }
        let t = cx.theme();
        let got = self.company.as_ref().filter(|(s, _)| s == symbol);
        let card = crate::ui::card(cx)
            .mt_6()
            .gap_1()
            .min_h(crate::tokens::COMPANY_MIN_H)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child("The company's figures"),
            );
        let v = match got {
            Some((_, Ok(v))) => v,
            Some((_, Err(e))) => {
                return Some(
                    card.child(
                        div()
                            .text_sm()
                            .child(format!("The company's figures aren't available: {e}")),
                    ),
                );
            }
            None => {
                return Some(card.child(div().text_sm().child("Reading the company's reports…")));
            }
        };
        let (lead, years, rows) = company_rows(v);
        let head = h_flex()
            .text_xs()
            .text_color(t.muted_foreground)
            .child(div().w(crate::tokens::COL_WIDE))
            .children(
                years
                    .into_iter()
                    .map(|y| div().w(crate::tokens::COL_MONEY).text_right().child(y)),
            );
        let table = v_flex()
            .child(head)
            .children(rows.into_iter().map(|(label, cells)| {
                h_flex()
                    .text_sm()
                    .py_0p5()
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().w(crate::tokens::COL_WIDE).child(label))
                    .children(
                        cells
                            .into_iter()
                            .map(|c| div().w(crate::tokens::COL_MONEY).text_right().child(c)),
                    )
            }));
        Some(
            card.child(div().text_sm().child(lead))
                .child(crate::tokens::wide_table("company-table", table))
                .child(div().text_xs().text_color(t.muted_foreground).child(
                    "As the company reported, from Yahoo's statements. Balance-sheet figures are averaged over each year's start and end. Owner earnings take all capital spending off, so they err low.",
                )),
        )
    }

    /// The card: the checklist with its numbers, the size, the odds and the tested record.
    /// Drawn at a fixed minimum height from the start, so the page doesn't move when it arrives.
    fn setup_card(&self, symbol: &str, cx: &App) -> Option<gpui_kit::Div> {
        if !self.is_share() {
            return None;
        }
        let t = cx.theme();
        let lines = match self.setup.as_ref().filter(|(s, _)| s == symbol) {
            None => vec!["Checking the setup…".to_string()],
            Some((_, Err(e))) => vec![format!("The setup check isn't available: {e}")],
            Some((_, Ok(v))) => setup_lines(v),
        };
        Some(
            crate::ui::card(cx)
                .mt_6()
                .gap_1()
                .min_h(crate::tokens::SETUP_MIN_H)
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child("The partner's 5-Star Setup, checked"),
                )
                .children(lines.into_iter().enumerate().map(|(k, l)| {
                    let d = div().text_sm().child(l);
                    if k == 0 {
                        d
                    } else {
                        d.text_color(t.muted_foreground)
                    }
                })),
        )
    }
}

/// The company card: a lead sentence, the year headings, and (label, one cell a year) rows.
/// (lead sentence, year headings, rows of a label and one cell a year).
type CompanyTable = (String, Vec<String>, Vec<(String, Vec<String>)>);

pub fn company_rows(v: &serde_json::Value) -> CompanyTable {
    let cur = v["currency"].as_str().unwrap_or("INR");
    let annual = v["annual"].as_array().cloned().unwrap_or_default();
    let quality = v["quality"].as_array().cloned().unwrap_or_default();
    if annual.is_empty() {
        let note = v["note"]
            .as_str()
            .unwrap_or("No statements for this instrument.");
        return (note.to_string(), Vec::new(), Vec::new());
    }
    let years: Vec<String> = annual
        .iter()
        .map(|p| {
            format!(
                "Year to {}",
                p["end"].as_str().unwrap_or("").get(..7).unwrap_or("")
            )
        })
        .collect();
    let line = |k: &str| -> Vec<String> {
        annual
            .iter()
            .map(|p| {
                p["values"][k]
                    .as_f64()
                    .map_or("–".into(), |x| fmt::big(x, cur))
            })
            .collect()
    };
    let ratio = |k: &str, f: &dyn Fn(f64) -> String| -> Vec<String> {
        quality
            .iter()
            .map(|q| q["ratios"][k].as_f64().map_or("–".into(), f))
            .collect()
    };
    let pc = |x: f64| format!("{:.1}%", x * 100.0);
    // Amounts per unit in the company's own reporting currency (0.36: Infosys and US companies
    // report in dollars, and these rows said ₹).
    let inr = matches!(cur, "INR" | "");
    let per = |x: f64| {
        if inr {
            format!("₹{x:.2}")
        } else {
            format!("{x:.2} {cur}")
        }
    };
    let one = if inr {
        "₹1".to_string()
    } else {
        format!("1 {cur}")
    };
    let rows = vec![
        ("Sales".to_string(), line("TotalRevenue")),
        ("Profit after tax".to_string(), line("NetIncome")),
        (
            "Profit on shareholders' money a year".to_string(),
            ratio("roe", &pc),
        ),
        (
            "Profit on all the money invested, after tax".to_string(),
            ratio("roic", &pc),
        ),
        (
            "Operating profit, as a share of sales".to_string(),
            ratio("operating_margin", &pc),
        ),
        (
            format!("Debt for each {one} of shareholders' money"),
            ratio("debt_to_equity", &per),
        ),
        (
            "Times operating profit covers the interest".to_string(),
            ratio("interest_cover", &|x| format!("{x:.1} times")),
        ),
        (
            format!("Cash from the business for each {one} of profit"),
            ratio("cash_conversion", &per),
        ),
        (
            "Owner earnings: profit + depreciation − capital spending".to_string(),
            ratio("owner_earnings", &|x| fmt::big(x, cur)),
        ),
    ];
    let last = quality.last().map(|q| &q["ratios"]);
    let hundred = if inr {
        "₹100".to_string()
    } else {
        format!("100 {cur}")
    };
    let lead = match last.and_then(|r| r["roe"].as_f64()) {
        Some(roe) => format!(
            "In its latest year it made {} on each {hundred} of shareholders' money{}.",
            if inr {
                format!("₹{:.1}", roe * 100.0)
            } else {
                format!("{:.1} {cur}", roe * 100.0)
            },
            last.and_then(|r| r["debt_to_equity"].as_f64())
                .map_or(String::new(), |d| format!(
                    ", and owed {} of debt for each {one} of it",
                    per(d)
                ))
        ),
        None => "Its latest year's figures are incomplete.".to_string(),
    };
    // Say the currency when it isn't rupees: Infosys trades in rupees but reports in dollars.
    let lead = if inr {
        lead
    } else {
        format!("{lead} Its figures are in {cur}, as it reports them.")
    };
    (lead, years, rows)
}

/// The card's sentences: the verdict first, then each checklist item with its number, the size,
/// the odds and the record. Plain words (docs/WRITING.md).
pub fn setup_lines(v: &serde_json::Value) -> Vec<String> {
    let pct = |x: &serde_json::Value| {
        x.as_f64()
            .map_or("–".into(), |x| format!("{:.0}%", x * 100.0))
    };
    let pct1 = |x: &serde_json::Value| {
        x.as_f64()
            .map_or("–".into(), |x| format!("{:.1}%", x * 100.0))
    };
    let rs = |x: &serde_json::Value| x.as_f64().map_or("–".into(), |x| fmt::money(x, "INR"));
    let tick = |ok: bool| if ok { "✓" } else { "✗" };
    let signed = |x: &serde_json::Value| {
        x.as_f64()
            .map_or("–".into(), |x| format!("{x:+.2}").replace('-', "−"))
    };
    let mut out = vec![v["verdict"].as_str().unwrap_or("No call.").to_string()];
    let c = &v["check"];
    out.push(if c["passes"] == true {
        "It matches the checklist today.".to_string()
    } else {
        "It doesn't match the checklist today (✗ below).".to_string()
    });
    if c.is_null() {
        out.push("✗ No base: its highest price of the last 8 months was made less than 4 months ago, so there is nothing to break out of yet.".into());
    } else {
        let f = |k: &str| c[k].as_f64().unwrap_or(f64::NAN);
        out.push(format!(
            "{} Trend: above its 50- and 200-day averages",
            tick(c["above_trend"] == true)
        ));
        out.push(format!(
            "✓ Base: {} weeks under its high of {}; now {} {} it",
            (f("base_days") / 5.0).round(),
            fmt::price(f("resistance")),
            pct(&serde_json::json!(f("from_resistance").abs())),
            if f("from_resistance") > 0.0 {
                "above (a breakout)"
            } else {
                "below"
            }
        ));
        out.push(format!(
            "{} Shallow: fell {} from the high at most (the rule: 25% or less)",
            tick(f("depth") <= 0.25),
            pct(&c["depth"])
        ));
        out.push(format!(
            "{} Tight: the last two weeks moved {:.2} times as much a day as the whole base (the rule: no more than 1)",
            tick(f("tightness") <= 1.0),
            f("tightness")
        ));
        out.push(match c["mother_low"].as_f64() {
            Some(low) => format!("✓ A big green candle with a smaller one inside it (its low {})", fmt::price(low)),
            None => format!(
                "{} No big candle with an inside one; the high was touched {} times (the rule: twice)",
                tick(c["touches"].as_u64().unwrap_or(0) >= 2),
                c["touches"]
            ),
        });
        out.push(format!(
            "{} Quiet selling: {:.1} times as much volume on up days as on down days (the rule: more than 1)",
            tick(f("volume_ratio") > 1.0),
            f("volume_ratio")
        ));
    }
    if let Some(m) = v["market"].as_object() {
        out.push(format!(
            "{} Market: {} is {} its 10-day average",
            tick(m["above_10ema"] == true),
            m["index"].as_str().unwrap_or("the index"),
            if m["above_10ema"] == true {
                "above"
            } else {
                "below"
            }
        ));
    }
    let r = v["target_r"].as_f64().unwrap_or(3.0);
    match v["position"].as_object() {
        Some(p) => out.push(format!(
            "Size for ₹10 lakh at {} risk ({}): buy {} shares ({}). If the stop at {} ({}) is hit, you lose {}, costs included.{}",
            pct1(&v["risk"]),
            v["risk_from"].as_str().unwrap_or(""),
            p["shares"],
            rs(&p["notional"]),
            fmt::price(v["stop"].as_f64().unwrap_or(f64::NAN)),
            v["stop_from"].as_str().unwrap_or(""),
            rs(&p["loss_at_stop"]),
            v["impact"].as_f64().map_or(String::new(), |m| format!(
                " Buying that much moves the price by about {:.2}% ({}).",
                m * 100.0,
                fmt::money(m * p["notional"].as_f64().unwrap_or(0.0), "INR")
            ))
        )),
        None => out.push("Size: not even one share fits that risk.".into()),
    }
    if let Some(share) = v["position"]["notional"]
        .as_f64()
        .map(|n| n / SETUP_CAPITAL)
        && share > CONCENTRATED
    {
        out.push(format!(
            "That is {:.0}% of the money in one stock, because the stop is only {:.1}% under the price: one bad gap past the stop costs far more than planned.",
            share * 100.0,
            (1.0 - v["stop"].as_f64().unwrap_or(0.0) / v["price"].as_f64().unwrap_or(1.0)) * 100.0
        ));
    }
    out.push(format!(
        "Odds: a trade aiming for {r} times its risk reaches the target before the stop {} of the time when there is no edge; after costs it needs {} to break even.",
        pct(&v["no_edge_win"]),
        pct(&v["breakeven_win"])
    ));
    if let Some(rec) = v["record"].as_object() {
        out.push(format!(
            "Tested on NSE ({} to {}): of {} breakouts, {} passed this checklist. With the same market and a {} target, it won {} of {} trades and made {} times the risk a trade after costs; random stocks bought the same days with the same stop made {}.",
            v["record_summary"]["first"].as_str().unwrap_or(""),
            v["record_summary"]["last"].as_str().unwrap_or(""),
            v["record_summary"]["breakouts"],
            v["record_summary"]["passing"],
            rec["exit"].as_str().unwrap_or(""),
            pct(&rec["win_rate"]),
            rec["trades"],
            signed(&rec["mean_r"]),
            signed(&rec["random_mean_r"])
        ));
    }
    out.push(format!(
        "At {} risk a trade, the chance your account is down 10% from its best at some point in the next {} trades: {}. The most the record would justify (Kelly's rule): {} a trade, but that record is {} trades and its edge came from the market, not the setup, so treat it as a ceiling, not a target.",
        pct1(&v["risk"]),
        v["next_trades"],
        pct(&v["chance_of_10pct_fall"]),
        pct1(&v["kelly"]),
        v["record"]["trades"]
    ));
    out
}

/// What Gemini may use to explain the answer: exactly the words and numbers the screen shows
/// (the profit-or-loss rows on ₹10,000 as the rows word them), nothing live, so the same day's
/// answer is the same request.
fn explain_facts(i: &api::Instrument) -> serde_json::Value {
    let p = &i.plain;
    let money = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    serde_json::json!({
        "instrument": i.name,
        "what_to_do": p.headline,
        "answers": p.answers.iter().map(|a| serde_json::json!({
            "question": a.question, "answer": a.verdict, "why": a.why,
        })).collect::<Vec<_>>(),
        "profit_or_loss_on_10000_after_costs": p.ranges.iter().map(|r| {
            let x = pnl(r, AMOUNT, i.costs());
            serde_json::json!({
                "period": r.label,
                "range_90_percent_of_past_cases": format!("{} to {}", money(x.low), money(x.high)),
                "ended_in_profit": pct_of(x.profit_chance),
            })
        }).collect::<Vec<_>>(),
        "can_the_direction_be_told": p.direction,
    })
}

/// Every 2 s, or every 30 s once the last quote for the symbol shown said its market is closed.
/// Closed never means stopped: a screen opened before 09:15 must wake up when the market opens.
fn poll_wait(live: &Option<(String, api::Quote)>, shown: &str) -> std::time::Duration {
    match live {
        Some((s, q)) if s == shown && !q.market_open => CLOSED_POLL,
        _ => LIVE_POLL,
    }
}

fn tested_ranges(ranges: &[RangeRow]) -> Vec<(usize, f64, usize)> {
    ranges
        .iter()
        .map(|r| (r.horizon_days, r.held, r.n_tested))
        .collect()
}

fn sessions(range: &str) -> usize {
    match range {
        "1y" => 250,
        "5y" => 1250,
        _ => usize::MAX,
    }
}

fn heading(text: &'static str) -> gpui_kit::Div {
    div()
        .mt_6()
        .mb_2()
        .text_lg()
        .font_weight(FontWeight::BOLD)
        .child(text)
}

/// Profit or loss on `amount` after costs, one row per holding period, on a shared scale:
/// red for the losing side, green for the profit side, the darker band the middle half.
fn pnl_rows(
    rows: &[RangeRow],
    amount: f64,
    costs: gm_domain::asset::Costs,
    selected: usize,
    cx: &mut Context<InstrumentView>,
) -> gpui_kit::Div {
    let t = cx.theme().clone();
    let pal = crate::tokens::palette(cx);
    let all: Vec<Pnl> = rows.iter().map(|r| pnl(r, amount, costs)).collect();
    let lo = all
        .iter()
        .map(|p| p.low.min(p.dip_1_in_20))
        .fold(0.0_f64, f64::min);
    let hi = all.iter().map(|p| p.high).fold(0.0_f64, f64::max);
    let x = |v: f64| (((v - lo) / (hi - lo).max(1e-9)) as f32).clamp(0.0, 1.0);
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    v_flex().gap_3().children(rows.iter().zip(&all).map(|(row, p)| {
        let zero = x(0.0);
        h_flex()
            .id(SharedString::from(format!("pnl-{}", row.horizon_days)))
            .gap_4()
            .items_center()
            .p_1()
            .rounded_md()
            .when(row.horizon_days == selected, |d| d.bg(t.accent))
            .hover(|s| s.bg(t.list_hover))
            .cursor_pointer()
            .on_click({
                let h = row.horizon_days;
                cx.listener(move |this, _, _, cx| {
                    this.selected = h;
                    cx.notify();
                })
            })
            .child(
                v_flex()
                    .w(crate::tokens::COL_NUM_S)
                    .flex_none()
                    .child(div().font_weight(FontWeight::BOLD).child(row.label.clone()))
                    .when(row.model == "jump-diffusion", |d| d.child(div().text_xs().text_color(t.muted_foreground).child("allows for sudden jumps"))),
            )
            .child(
                div()
                    .relative()
                    .w(crate::tokens::RANGE_BAR_W)
                    .flex_none()
                    .h(crate::tokens::RANGE_BAR_H)
                    .rounded_sm()
                    .bg(pal.track)
                    // Loss side of the 9-in-10 range, then the profit side.
                    .child(div().absolute().top_0().bottom_0().left(relative(x(p.low))).w(relative((zero - x(p.low)).max(0.0))).bg(pal.down_soft))
                    .child(div().absolute().top_0().bottom_0().left(relative(zero)).w(relative((x(p.high) - zero).max(0.0))).bg(pal.up_soft))
                    .child(div().absolute().top(crate::tokens::RANGE_MID_INSET).bottom(crate::tokens::RANGE_MID_INSET).left(relative(x(p.mid_low))).w(relative(x(p.mid_high) - x(p.mid_low))).bg(pal.mid))
                    .child(div().absolute().top(-crate::tokens::ZERO_LINE_OVERHANG).bottom(-crate::tokens::ZERO_LINE_OVERHANG).left(relative(zero)).w(crate::tokens::ZERO_LINE_W).bg(pal.zero))
                    // The most probable result.
                    .child(div().absolute().top_0().bottom_0().left(relative(x(p.most_likely))).w(crate::tokens::ZERO_LINE_W).bg(t.foreground)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().child(pnl_headline(p, row)))
                    .child(div().text_sm().text_color(t.muted_foreground).child(format!(
                        "Worst 5% of cases: {} or worse at the end, and down {} at some point on the way.{} Costs {}. Checked on past periods it hadn't seen, this range held {} of the time (the aim is 90%).",
                        rs(p.worst_1_in_20),
                        fmt::money(-p.dip_1_in_20, "INR"),
                        // The mirror of the dip: how high the best 5% rose on the way.
                        row.peak_percentiles
                            .get(95)
                            .map_or(String::new(), |r| format!(
                                " Best 5%: up {} at some point.",
                                fmt::money(amount * r, "INR")
                            )),
                        fmt::money(p.costs, "INR"),
                        pct_of(row.held)
                    ))),
            )
    }))
}

/// One period's answer in a line (0.27): the most probable result, the typical one, the 90%
/// range and the chance of a profit, all after costs, and how many separate past periods it rests
/// on (the stretches overlap).
pub fn pnl_headline(p: &Pnl, row: &RangeRow) -> String {
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    let separate = row.n_stretches / row.horizon_days.max(1);
    format!(
        "Most likely about {} · typical {} · 90% between {} and {} · {} chance of a profit after costs{}",
        rs(p.most_likely),
        rs(p.median),
        rs(p.low),
        rs(p.high),
        pct_of(p.profit_chance),
        if row.model == "jump-diffusion" || separate == 0 {
            String::new()
        } else {
            format!(" (from {} separate past periods)", fmt::count(separate))
        }
    )
}

/// The live line's first words: live only when the last trade is under a minute old. BSE comes
/// about 15 minutes late and CME futures about 10, and a share nobody is trading has no fresh
/// price either; both are said as they are.
pub fn live_words(open: bool, behind_secs: Option<i64>, session: Option<&str>) -> String {
    // A US share trades 23 hours on weekdays (0.28): say which session.
    let session = match session {
        Some("overnight") => " (overnight session: limit orders only)",
        Some("pre-market") => " (pre-market)",
        Some("after-hours") => " (after-hours)",
        _ => "",
    };
    match (open, behind_secs) {
        (false, _) => "Market closed".into(),
        // Yahoo carries no overnight trades (checked 11 Dec 2026): the price is the day's last.
        (true, Some(s)) if s > 60 && session.starts_with(" (overnight") => format!(
            "Market open{session}, but our price source has no overnight trades: this is the day session's last price"
        ),
        (true, Some(s)) if s > 60 => format!(
            "Market open{session}, but this price is {} min old (a delayed feed, or no trades since)",
            (s + 30) / 60
        ),
        (true, _) => format!("Market open{session}, live (checked every 2 s)"),
    }
}

/// The probability mountain for one period: how many futures in 100 land in each rupee band
/// after costs; red loses, green makes money, the darker bar is the most likely band.
fn mountain_view(
    row: &RangeRow,
    amount: f64,
    costs: gm_domain::asset::Costs,
    cx: &App,
) -> gpui_kit::Div {
    let t = cx.theme();
    let bins = mountain(row, amount, 25, costs);
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    // The same count as the row above (all 101 percentiles), so the two never disagree.
    let p = pnl(row, amount, costs);
    let profit = p.profit_chance;
    let pal = crate::tokens::palette(cx);
    let (red, green, red_l, green_l, muted) = (
        pal.down,
        pal.up,
        pal.down_soft,
        pal.up_soft,
        t.muted_foreground,
    );
    v_flex()
        .mt_3()
        .gap_1()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
            "{}: {}% of possible futures make money after costs and {}% lose. The most likely result is about {}; the typical one {}.",
            row.label,
            (profit * 100.0).round(),
            ((1.0 - profit) * 100.0).round(),
            rs(p.most_likely),
            rs(p.median)
        )))
        .child(div().text_sm().text_color(muted).child("Click another period above to see its mountain. Hover a bar for its band. The outer 1% at each end is left off."))
        .child(
            div().h(crate::tokens::MOUNTAIN_H).child(
                BarChart::new(bins)
                    .band(move |b: &Bin| SharedString::from(rs((b.lo + b.hi) / 2.0)))
                    .value(|b: &Bin| b.share * 100.0)
                    .fill(move |b: &Bin, _, _, _| {
                        let profit = (b.lo + b.hi) / 2.0 >= 0.0;
                        match (profit, b.peak) {
                            (true, true) => green,
                            (true, false) => green_l,
                            (false, true) => red,
                            (false, false) => red_l,
                        }
                    })
                    .tick_margin(5)
                    .appear(false)
                    .tooltip_title(move |b: &Bin| SharedString::from(format!("{} to {}", rs(b.lo), rs(b.hi))))
                    .tooltip_value(|_, v| SharedString::from(format!("{:.1}% of futures", v))),
            ),
        )
}

impl Render for InstrumentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Screenshots can start at a section further down the page.
        let section = std::env::var("GM_DESKTOP_SECTION");
        let muted = cx.theme().muted_foreground;
        // The search row, then the suggestions under it.
        let top = v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .children(self.back.map(|to| {
                        Button::new("back")
                            .label(format!("← {to}"))
                            .ghost()
                            .compact()
                            .tooltip(format!("Back to {to}"))
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Back)))
                    }))
                    .child(
                        div()
                            .w(crate::tokens::INPUT_SEARCH)
                            .child(Input::new(&self.search)),
                    ),
            )
            .children((!self.hits.is_empty()).then(|| {
                let hover = cx.theme().list_hover;
                crate::ui::card(cx)
                    .w(crate::tokens::INPUT_SEARCH)
                    .gap_0()
                    .p_1()
                    .children(self.hits.iter().enumerate().map(|(i, h)| {
                        let sym = h.symbol.clone();
                        h_flex()
                            .id(("suggestion", i))
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |st| st.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.hits.clear();
                                this._hits_task = None;
                                this.find(sym.clone(), None, cx);
                            }))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(h.symbol.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(format!("{} · {}", h.name, h.exchange)),
                            )
                    }))
            }));
        let body = match &self.state {
            Load::Empty => {
                crate::ready(window, cx, "instrument");
                div().mt_6().text_color(muted).child(
                    "Type a company, index, fund, coin or currency above. Or pick one on Markets, Today or Explore.",
                )
            }
            Load::Loading(what) => div().mt_6().child(SharedString::from(format!(
                "Loading {what}… (ten years of prices, tested)"
            ))),
            Load::Failed(e) => {
                eprintln!("instrument failed: {e}");
                crate::ready(window, cx, "instrument");
                div()
                    .mt_6()
                    .text_color(cx.theme().danger)
                    .child(SharedString::from(e.clone()))
            }
            Load::Ready(i) => {
                // The futures section signals itself once its fan has arrived.
                // So do the goal odds.
                let waits = match section.as_deref() {
                    Ok("futures") => true,
                    Ok("goal") => self.goals.is_none(),
                    Ok("setup") => !self.setup.as_ref().is_some_and(|(s, _)| *s == i.symbol),
                    // Why comes for every instrument; charts vs maths for shares only.
                    Ok("company") => {
                        !self.why.as_ref().is_some_and(|(s, _)| *s == i.symbol)
                            || (self.is_share()
                                && !self.signals.as_ref().is_some_and(|(s, _)| *s == i.symbol))
                    }
                    // A short range asked for by GM_DESKTOP_RANGE: wait for its bars.
                    Ok("chart") => {
                        std::env::var("GM_DESKTOP_RANGE").is_ok()
                            && self.chart.read(cx).intraday_range().is_none()
                    }
                    _ => false,
                };
                if !waits {
                    crate::ready(window, cx, "instrument");
                }
                let p = &i.plain;
                let live = self
                    .live
                    .as_ref()
                    .filter(|(s, _)| *s == i.symbol)
                    .map(|(_, q)| q);
                let price = live.map_or(i.price, |q| q.last_price);
                let change = live
                    .and_then(|q| q.change_pct)
                    .or(i.change_pct)
                    .map(|c| fmt::pct(c / 100.0))
                    .unwrap_or_default();
                let when = live.map(|q| {
                    format!(
                        "{} · last trade {}{}",
                        live_words(q.market_open, q.behind_secs, q.session.as_deref()),
                        q.last_trade_at.as_deref().map(fmt::ist).unwrap_or_default(),
                        q.close_range.map_or(String::new(), |[lo, hi]| format!(
                            " · today's close: 90% chance between {} and {}",
                            fmt::price(lo),
                            fmt::price(hi)
                        ))
                    )
                });
                let spark: Vec<f64> =
                    serde_json::from_value(i.analysis["spark"].clone()).unwrap_or_default();
                let mut body = v_flex()
                    .child(
                        h_flex()
                            .mt_4()
                            .gap_x_3()
                            .flex_wrap()
                            .items_baseline()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(FontWeight::BOLD)
                                    .child(i.name.clone()),
                            )
                            .child(div().text_color(muted).child(i.symbol.clone()))
                            .child(div().text_2xl().child(format!(
                                "{} {}",
                                fmt::price(price),
                                i.currency
                            )))
                            .child(div().text_color(muted).child(change))
                            .child(crate::ui::sparkline(&spark, false, cx)),
                    )
                    .children(when.map(|w| div().text_xs().text_color(muted).child(w)))
                    // 0.28: prices checked against NSE's own file; NSE's files used when Yahoo fails.
                    .children(
                        i.analysis["price_check"]
                            .as_object()
                            .filter(|c| c["verified"] == false)
                            .and_then(|c| c["note"].as_str())
                            .map(|n| {
                                div()
                                    .text_sm()
                                    .text_color(crate::tokens::palette(cx).down)
                                    .child(n.to_string())
                            }),
                    )
                    .children(
                        i.analysis["fallback_note"]
                            .as_str()
                            .map(|n| div().text_sm().text_color(muted).child(n.to_string())),
                    )
                    .children(
                        self.warned
                            .as_ref()
                            .filter(|(s, _, _)| *s == i.symbol)
                            .map(|(_, w, study)| warning_banner(w, study, cx)),
                    )
                    .children(
                        crate::decision::decision_card(i, cx)
                            .or_else(|| crate::decision::no_lean_note(i, cx)),
                    );
                // GM_DESKTOP_SECTION=company starts at "What the company says".
                if section.as_deref() == Ok("company") {
                    body = v_flex();
                }
                body = body
                    .children(
                        self.why
                            .as_ref()
                            .filter(|(s, _)| *s == i.symbol)
                            .and_then(|(_, r)| r.as_ref().ok())
                            .filter(|v| v["available"] == true)
                            .map(|v| why_card(v, cx)),
                    )
                    .children(self.story.as_ref().filter(|(s, _)| *s == i.symbol && self.is_share()).and_then(|(_, r)| r.as_ref().ok()).map(|v| {
                        let brief = self.business_brief.as_ref().filter(|(s, _)| *s == i.symbol).map(|(_, t)| t.as_str());
                        business_card(v, brief, cx)
                    }))
                    .children(self.story.as_ref().filter(|(s, _)| *s == i.symbol && self.is_share()).and_then(|(_, r)| r.as_ref().ok()).map(|v| company_says(v, cx)))
                    .children(self.signals.as_ref().filter(|(s, _)| *s == i.symbol).and_then(|(_, r)| r.as_ref().ok()).map(|v| charts_vs_maths(v, cx)))
                    // The trade above answers "should I buy now?"; this is the slower question.
                    .child(
                        div()
                            .mt_6()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Investing for 3+ years, or already own it"),
                    )
                    .child(
                        h_flex()
                            .mt_1()
                            .gap_3()
                            .items_center()
                            .child(crate::action_chip(p.action, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(p.headline.clone()),
                            ),
                    )
                    .child({
                        // Always drawn, at a fixed minimum height: Gemini's words replace the
                        // app's own when they arrive, without moving the page.
                        let (text, by) = match self.explained.as_ref().filter(|(s, _, _)| *s == i.symbol) {
                            Some((_, text, writer)) => (text.clone(), format!("In plain words · worded by {writer} from the numbers on this page")),
                            None => (
                                p.answers.iter().map(|a| format!("{}: {}.", a.question, a.verdict)).collect::<Vec<_>>().join(" "),
                                "In plain words".to_string(),
                            ),
                        };
                        v_flex()
                            .mt_3()
                            .p_3()
                            .gap_1()
                            .min_h(crate::tokens::EXPLAIN_MIN_H)
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .child(div().text_xs().text_color(muted).child(by))
                            .child(div().child(text))
                    })
                    .children(i.route().map(|r| {
                        div()
                            .mt_2()
                            .text_sm()
                            .child(format!("How to hold this in India: {r}"))
                    }))
                    .child(v_flex().mt_3().gap_2().children(p.answers.iter().map(|a| {
                        // The verdict and its first sentence; the full reasoning is under the maths.
                        let first = a
                            .why
                            .split(". ")
                            .next()
                            .unwrap_or_default()
                            .trim_end_matches('.');
                        h_flex()
                            .gap_3()
                            .items_start()
                            .child(
                                div()
                                    .w(crate::tokens::COL_NAME)
                                    .flex_none()
                                    .text_sm()
                                    .text_color(muted)
                                    .child(a.question.clone()),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .child(a.verdict.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(muted)
                                            .child(format!("{first}.")),
                                    ),
                            )
                    })));
                // Screenshots of the profit-or-loss section: GM_DESKTOP_SECTION=pnl starts there.
                if section.as_deref() == Ok("pnl") {
                    body = v_flex();
                }
                if !p.ranges.is_empty() {
                    let amount: f64 = self
                        .amount
                        .read(cx)
                        .value()
                        .replace([',', '₹', ' '], "")
                        .parse()
                        .unwrap_or(AMOUNT);
                    body = body
                        .child(
                            h_flex()
                                .mt_6()
                                .mb_2()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .text_lg()
                                        .font_weight(FontWeight::BOLD)
                                        .child("Profit or loss after costs, if you put in ₹"),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::INPUT_S)
                                        .child(Input::new(&self.amount)),
                                ),
                        )
                        .children(i.analysis["rupees"]["note"].as_str().map(|n| {
                            div()
                                .mb_2()
                                .text_sm()
                                .text_color(muted)
                                .child(n.to_string())
                        }))
                        // A few days, a month or 3 years, in rupees (0.27).
                        .children(
                            self.is_share()
                                .then(|| horizons_card(i, amount.max(1.0), cx)),
                        )
                        .child(pnl_rows(
                            &p.ranges,
                            amount.max(1.0),
                            i.costs(),
                            self.selected,
                            cx,
                        ))
                        .children(
                            p.ranges
                                .iter()
                                .find(|r| r.horizon_days == self.selected)
                                .map(|row| mountain_view(row, amount.max(1.0), i.costs(), cx)),
                        )
                        .children(
                            p.drag
                                .clone()
                                .map(|d| div().mt_2().text_sm().text_color(muted).child(d)),
                        );
                    // GM_DESKTOP_SECTION=goal starts at "Your goal".
                    if section.as_deref() == Ok("goal") {
                        body = v_flex();
                    }
                    body = body.child(self.goal_block(cx));
                }
                // GM_DESKTOP_SECTION=moves starts at "How far it can go".
                if section.as_deref() == Ok("moves") {
                    body = v_flex();
                }
                body = body.children(crate::decision::how_it_moves(i, cx));
                // GM_DESKTOP_SECTION=chart starts at the price chart.
                if section.as_deref() == Ok("chart") {
                    body = v_flex();
                }
                body = body
                    .child(heading("Price history"))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(crate::tokens::INPUT_L)
                                    .child(Input::new(&self.versus_in)),
                            )
                            .children(self.versus_note.clone().map(|n| {
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(n)
                            })),
                    )
                    .child(self.chart.clone())
                    .child(quality_note(&i.quality, cx));
                // GM_DESKTOP_SECTION=futures starts at the futures chart.
                if section.as_deref() == Ok("futures") {
                    body = v_flex();
                }
                body = body
                    .child(heading("Possible futures"))
                    .child(self.futures.clone());
                if let Some(tr) = &p.track_record {
                    body = body
                        .child(heading("Has this advice paid off here?"))
                        .child(div().child(tr.clone()));
                }
                if let Some(d) = &p.direction {
                    body = body.child(
                        div()
                            .mt_3()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(d.clone()),
                    );
                }
                if let Some(h) = &p.how {
                    body = body.child(div().mt_1().text_sm().text_color(muted).child(h.clone()));
                }
                // GM_DESKTOP_SECTION=setup starts at the 5-Star Setup card.
                if section.as_deref() == Ok("setup") {
                    body = v_flex();
                }
                if let Some(card) = self.company_card(&i.symbol, cx) {
                    body = body.child(card);
                }
                if let Some(card) = self.setup_card(&i.symbol, cx) {
                    body = body.child(card);
                }
                // GM_DESKTOP_SECTION=maths starts at "Is the maths real?".
                if section.as_deref() == Ok("maths") {
                    body = v_flex();
                }
                let real = i
                    .scoreboard
                    .iter()
                    .filter(|c| c.verdict == Verdict::Real)
                    .count();
                body.child(
                    Button::new("maths")
                        .label(format!(
                            "Is the maths real? {real} of {} checks passed on this instrument {}",
                            i.scoreboard.len(),
                            if self.show_maths {
                                "· hide"
                            } else {
                                "· show"
                            }
                        ))
                        .outline()
                        .mt_6()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_maths = !this.show_maths;
                            cx.notify();
                        })),
                )
                .when(self.show_maths, |b| {
                    // Readable verdict colours in both themes (raw green fails contrast in light).
                    let (green, red) = (
                        crate::tokens::ink(cx.theme().success, cx),
                        crate::tokens::ink(cx.theme().danger, cx),
                    );
                    b.child(
                        v_flex()
                            .mt_2()
                            .gap_2()
                            .children(i.scoreboard.iter().map(|c| {
                                let (mark, color) = match c.verdict {
                                    Verdict::Real => ("✔ Real", green),
                                    Verdict::NotReal => ("✘ Not real", red),
                                    Verdict::TooLittleData => ("– Too little data", muted),
                                };
                                h_flex()
                                    .gap_3()
                                    .items_start()
                                    .child(
                                        div()
                                            .w(crate::tokens::COL_MONEY)
                                            .flex_none()
                                            .text_color(color)
                                            .font_weight(FontWeight::BOLD)
                                            .child(mark),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(div().child(c.claim.clone()))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .text_color(muted)
                                                    .child(c.result.clone()),
                                            ),
                                    )
                            }))
                            .child(
                                div()
                                    .mt_3()
                                    .font_weight(FontWeight::BOLD)
                                    .child("The full reasoning"),
                            )
                            .children(p.answers.iter().map(|a| {
                                div()
                                    .text_sm()
                                    .child(format!("{}: {}. {}", a.question, a.verdict, a.why))
                            }))
                            .children(i.findings.iter().map(|f| div().text_sm().child(f.clone())))
                            .child(
                                div()
                                    .mt_3()
                                    .font_weight(FontWeight::BOLD)
                                    .child("Every number behind it"),
                            )
                            .child(crate::numbers::view(&i.analysis, cx)),
                    )
                })
            }
        };
        let stale = self.stale.as_ref().map(|at| {
            div()
                .mt_1()
                .text_xs()
                .text_color(muted)
                .child(if at.contains("couldn't") {
                    format!("Showing the copy from {at}")
                } else {
                    format!("Showing the copy from {at} IST · refreshing…")
                })
        });
        let results = self.found.as_ref().map(|f| self.results(f, cx));
        v_flex()
            .child(top)
            .children(results)
            .children(stale)
            .child(body)
    }
}

use gpui_kit::prelude::FluentBuilder as _;

/// The headline and rows of "What the company says" (0.26): red flags first, then reasons for
/// and against, each with its link when it is an announcement. Direction: +1 up, −1 down, 0 note.
/// One line of the company card: direction, words, link.
pub type CompanyRow = (i8, String, Option<String>);

pub fn company_lines(v: &serde_json::Value) -> (String, String, Vec<CompanyRow>) {
    let view = &v["view"];
    let row = |r: &serde_json::Value| {
        (
            r["direction"].as_i64().unwrap_or(0) as i8,
            r["text"].as_str().unwrap_or("").to_string(),
            r["url"].as_str().map(String::from),
        )
    };
    let red: Vec<_> = view["red_flags"]
        .as_array()
        .into_iter()
        .flatten()
        .map(row)
        .collect();
    let reasons: Vec<_> = view["reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .map(row)
        .collect();
    let head = match view["direction"].as_i64().unwrap_or(0) {
        _ if !red.is_empty() => format!("Red flag: {}", red[0].1),
        1 => format!(
            "The company points up: {}",
            reasons
                .iter()
                .filter(|r| r.0 > 0)
                .take(2)
                .map(|r| r.1.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        -1 => format!(
            "The company points down: {}",
            reasons
                .iter()
                .filter(|r| r.0 < 0)
                .take(2)
                .map(|r| r.1.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ if reasons.is_empty() => "Nothing notable from the company yet.".to_string(),
        _ => "The company's news is mixed.".to_string(),
    };
    let f = &v["facts"];
    let p = &v["profile"];
    let mut facts = Vec::new();
    if let Some(x) = p["industry"].as_str() {
        facts.push(format!("What it does: {x}"));
    }
    if let Some(x) = f["profit_margin"].as_f64() {
        facts.push(format!("keeps {:.0}% of sales as profit", x * 100.0));
    }
    if let Some(x) = f["debt_to_equity"].as_f64() {
        facts.push(format!("debt {x:.1} times its equity"));
    }
    if let Some(x) = f["insiders_held"].as_f64() {
        facts.push(format!("insiders hold {:.0}%", x * 100.0));
    }
    let facts = if facts.is_empty() {
        String::new()
    } else {
        facts.join(" · ") + "."
    };
    (head, facts, red.into_iter().chain(reasons).collect())
}

/// What Gemini may use to describe the business: its own summary and its numbers' reasons.
fn business_facts(v: &serde_json::Value) -> serde_json::Value {
    let summary: String = v["profile"]["summary"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(1500)
        .collect();
    serde_json::json!({
        "company": v["symbol"],
        "industry": v["business"]["industry"],
        "what_the_company_says_it_does": summary,
        "its_numbers_against_its_industry": v["business"]["view"]["reasons"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["text"].as_str())
            .collect::<Vec<_>>(),
    })
}

/// "The business" (0.27): what it does (Gemini's words, else the summary's first two sentences),
/// then its numbers against its industry, each a reason with its yardstick.
pub fn business_lines(
    v: &serde_json::Value,
    brief: Option<&str>,
) -> (String, Vec<(i64, String)>, String) {
    let what = brief.map(str::to_string).unwrap_or_else(|| {
        let s = v["profile"]["summary"].as_str().unwrap_or("");
        let two: Vec<&str> = s.split_inclusive(". ").take(2).collect();
        let t = two.concat().trim().to_string();
        if t.is_empty() {
            "Yahoo has no description of this company.".to_string()
        } else {
            t
        }
    });
    let b = &v["business"];
    let rows = b["view"]["reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            (
                r["direction"].as_i64().unwrap_or(0),
                r["text"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let n = b["peers"]["n"].as_u64().unwrap_or(0);
    let note = if n >= gm_domain::analysis::business::MIN_PEERS as u64 {
        format!(
            "Against {} other companies in {} on NSE, from Yahoo's latest figures. Reasons, not a tested edge: they can hold a share back, never make it Buy now on their own.",
            n,
            b["industry"].as_str().unwrap_or("its industry")
        )
    } else {
        "Too few companies in its industry read yet to compare with, so these are its own numbers. From Yahoo's latest figures; reasons, not a tested edge.".to_string()
    };
    (what, rows, note)
}

fn business_card(v: &serde_json::Value, brief: Option<&str>, cx: &App) -> gpui_kit::Div {
    let t = cx.theme();
    let pal = crate::tokens::palette(cx);
    let (what, rows, note) = business_lines(v, brief);
    crate::ui::card(cx)
        .mt_4()
        .gap_1()
        .child(div().font_weight(FontWeight::BOLD).child("The business"))
        .child(div().text_sm().child(what))
        .children(rows.into_iter().map(|(d, text)| {
            let (mark, color) = match d {
                1 => ("↑ ", pal.up),
                -1 => ("↓ ", pal.down),
                _ => ("· ", t.muted_foreground),
            };
            h_flex()
                .gap_1()
                .text_sm()
                .child(div().text_color(color).child(mark))
                .child(div().flex_1().min_w_0().child(text))
        }))
        .child(div().text_xs().text_color(t.muted_foreground).child(note))
}

/// One side of "Why": its mark, its words and its rung on the evidence ladder.
pub fn why_rows(v: &serde_json::Value) -> Vec<(i64, String)> {
    v["sides"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let rung = match s["rung"].as_str() {
                Some("lean") => "tested on NSE, a lean",
                Some("context") => "",
                Some("tested-none") => "tested here: no edge found",
                Some("untested-here") => "not tested on this market",
                // Said once under the list, not on every line (0.30 UI walk).
                _ => "",
            };
            let mark = match s["direction"].as_i64() {
                Some(1) => "↑",
                Some(-1) => "↓",
                _ => "–",
            };
            (
                s["direction"].as_i64().unwrap_or(0),
                format!(
                    "{} {mark} {}{}",
                    s["side"].as_str().unwrap_or(""),
                    s["text"].as_str().unwrap_or(""),
                    if rung.is_empty() {
                        String::new()
                    } else {
                        format!(" ({rung})")
                    }
                ),
            )
        })
        .collect()
}

/// "Why, from five sides" (0.26; the business added in 0.27): the maths, the news, the market, the company and its business.
fn why_card(v: &serde_json::Value, cx: &App) -> gpui_kit::Div {
    let t = cx.theme();
    let pal = crate::tokens::palette(cx);
    crate::ui::card(cx)
        .mt_4()
        .gap_1()
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child(v["title"].as_str().unwrap_or("Why").to_string()),
        )
        .children(
            v["verdict"]
                .as_str()
                .map(|s| div().font_weight(FontWeight::SEMIBOLD).child(s.to_string())),
        )
        .children(why_rows(v).into_iter().map(|(d, line)| {
            div()
                .text_sm()
                .when(d > 0, |x| x.text_color(pal.up))
                .when(d < 0, |x| x.text_color(pal.down))
                .child(line)
        }))
        .child(
            div()
                .text_xs()
                .text_color(t.muted_foreground)
                .child(format!(
                    "{}{}",
                    v["how"].as_str().unwrap_or(""),
                    if v["sides"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|s| s["rung"] == "untested")
                    {
                        " News, Company and Business are reasons, not tested signals."
                    } else {
                        ""
                    }
                )),
        )
}

/// "A few days, a month or 3 years?" (0.27): each horizon's plain answer and its numbers, for
/// the amount entered under "Profit or loss".
fn horizons_card(i: &crate::api::Instrument, amount: f64, cx: &App) -> gpui_kit::Div {
    let muted = cx.theme().muted_foreground;
    let lean = serde_json::from_value(i.analysis["lean"]["action"].clone()).ok();
    let nse = i.symbol.ends_with(".NS") || i.symbol.ends_with(".BO");
    let rows = gm_domain::analysis::plain::horizons(&i.plain.ranges, amount, i.costs(), lean, nse);
    crate::ui::card(cx)
        .mt_4()
        .gap_2()
        .child(div().font_weight(FontWeight::BOLD).child(format!(
            "A few days, a month or 3 years? For ₹{}",
            fmt::count(amount.round() as usize)
        )))
        .children(rows.into_iter().map(|h| {
            v_flex()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("{}: {}", h.label, h.verdict)),
                )
                .child(div().text_sm().text_color(muted).child(h.line))
        }))
}

/// "Charts vs maths" (0.26): this share's chart signals of the last week, each with what it did
/// across NSE, then the maths and which has been more accurate.
fn charts_vs_maths(v: &serde_json::Value, cx: &App) -> gpui_kit::Div {
    let muted = cx.theme().muted_foreground;
    let lines: Vec<String> = v["signals"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["line"].as_str().map(str::to_string))
        .chain(v["none"].as_str().map(str::to_string))
        .collect();
    crate::ui::card(cx)
        .mt_4()
        .gap_1()
        .child(div().font_weight(FontWeight::BOLD).child("Charts vs maths"))
        .children(lines.into_iter().map(|l| div().text_sm().child(l)))
        .children(v["maths"].as_str().map(|m| div().text_sm().child(m.to_string())))
        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child(v["which"].as_str().unwrap_or("").to_string()))
        .child(div().text_xs().text_color(muted).child(format!(
            "How: 29 common chart signals tested on every liquid NSE share, {} to {}, against the average share bought the same day; a signal passes only with a t of {:.1} or more across all {} tests, the same sign in both halves of the decade, and an edge above the 0.25% cost of a trade.",
            v["study"]["from"].as_str().unwrap_or(""),
            v["study"]["to"].as_str().unwrap_or(""),
            v["study"]["bar_t"].as_f64().unwrap_or(0.0),
            v["study"]["tests"].as_u64().unwrap_or(0)
        )))
}

fn company_says(v: &serde_json::Value, cx: &App) -> gpui_kit::Div {
    let t = cx.theme();
    let (head, facts, rows) = company_lines(v);
    let pal = crate::tokens::palette(cx);
    crate::ui::card(cx)
        .mt_4()
        .gap_1()
        .child(div().font_weight(FontWeight::BOLD).child("What the company says"))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(head))
        .when(!facts.is_empty(), |d| d.child(div().text_sm().text_color(t.muted_foreground).child(facts)))
        .children(rows.into_iter().take(10).enumerate().map(|(k, (d, text, url))| {
            let mark = match d {
                1 => "↑ ",
                -1 => "↓ ",
                _ => "· ",
            };
            let color = match d {
                1 => crate::tokens::ink(pal.up, cx),
                -1 => crate::tokens::ink(pal.down, cx),
                _ => t.muted_foreground,
            };
            h_flex()
                .gap_1()
                .text_sm()
                .child(div().text_color(color).child(mark))
                .child(match url {
                    Some(u) => crate::ui::link(SharedString::from(format!("company-{k}")), text, &u, cx).into_any_element(),
                    None => div().child(text).into_any_element(),
                })
        }))
        .child(div().text_xs().text_color(t.muted_foreground).child(
            "From the company's own announcements to NSE and Yahoo's figures. These are reasons, not a tested edge: they can hold a share back, never make it Buy now on their own.",
        ))
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_business_says_what_it_does_and_how_it_compares() {
        let v = serde_json::json!({
            "symbol": "CUPID.NS",
            "profile": {"summary": "Cupid Limited makes male and female condoms. It sells to governments and NGOs. It was founded in 1993."},
            "business": {"industry": "Household & Personal Products", "peers": {"n": 9},
                "view": {"reasons": [{"direction": 1, "text": "keeps more of its sales than its peers: EBITDA margin 33%, its industry's 14%"}]}},
        });
        let (what, rows, note) = super::business_lines(&v, None);
        assert_eq!(
            what,
            "Cupid Limited makes male and female condoms. It sells to governments and NGOs."
        );
        assert_eq!(rows[0].0, 1);
        assert!(
            note.starts_with("Against 9 other companies in Household & Personal Products"),
            "{note}"
        );
        let (what, _, _) = super::business_lines(&v, Some("Gemini's words."));
        assert_eq!(what, "Gemini's words.");
    }

    #[test]
    fn a_period_says_its_most_likely_and_typical_result() {
        let p = gm_domain::analysis::plain::Pnl {
            amount: 10_000.0,
            costs: 30.0,
            low: -1_200.0,
            high: 1_500.0,
            mid_low: -400.0,
            mid_high: 600.0,
            profit_chance: 0.54,
            worst_1_in_20: -1_200.0,
            dip_1_in_20: -0.15,
            most_likely: 40.0,
            median: 90.0,
        };
        let row: RangeRow = serde_json::from_value(serde_json::json!({
            "horizon_days": 21, "label": "1 month", "returns": [0.0, 0.0, 0.0, 0.0, 0.0], "held": 0.9,
            "n_tested": 100, "n_stretches": 2_400, "percentiles": [], "dip_percentiles": [], "model": "past stretches",
        }))
        .unwrap();
        let line = super::pnl_headline(&p, &row);
        assert!(line.starts_with("Most likely about +₹40 · typical +₹90 · 90% between −₹1,200 and +₹1,500 · 54% chance"), "{line}");
        assert!(line.ends_with("(from 114 separate past periods)"), "{line}");
    }

    #[test]
    fn why_names_each_side_its_direction_and_its_rung() {
        let v = serde_json::json!({"sides": [
            {"side": "Maths", "direction": 0, "rung": "lean", "text": "Leans Wait: no clear trend."},
            {"side": "Company", "direction": -1, "rung": "untested", "text": "debt is 3.1 times its equity"},
            {"side": "Market", "direction": 1, "rung": "context", "text": "NIFTY 50 is 8.0% above its 200-day average."},
        ]});
        assert_eq!(
            super::why_rows(&v),
            vec![
                (
                    0,
                    "Maths – Leans Wait: no clear trend. (tested on NSE, a lean)".to_string()
                ),
                (-1, "Company ↓ debt is 3.1 times its equity".to_string()),
                (
                    1,
                    "Market ↑ NIFTY 50 is 8.0% above its 200-day average.".to_string()
                ),
            ]
        );
    }

    #[test]
    fn the_company_card_leads_with_red_flags_then_reasons() {
        let v = serde_json::json!({
            "profile": {"industry": "Oil & Gas Refining & Marketing"},
            "facts": {"profit_margin": 0.068, "debt_to_equity": 0.44, "insiders_held": 0.52},
            "view": {"direction": 1, "red_flags": [], "reasons": [
                {"direction": 1, "text": "profit +41% on a year"},
                {"direction": 1, "text": "sales +30% on a year"},
                {"direction": 1, "text": "Bagging/Receiving of orders: an order", "url": "https://x/a.pdf"}]},
        });
        let (head, facts, rows) = company_lines(&v);
        assert_eq!(
            head,
            "The company points up: profit +41% on a year, sales +30% on a year"
        );
        assert_eq!(
            facts,
            "What it does: Oil & Gas Refining & Marketing · keeps 7% of sales as profit · debt 0.4 times its equity · insiders hold 52%."
        );
        assert_eq!(rows[2].2.as_deref(), Some("https://x/a.pdf"));
        let mut red = v.clone();
        red["view"]["red_flags"] =
            serde_json::json!([{"direction": -1, "text": "Change in Auditors: resignation"}]);
        red["view"]["direction"] = serde_json::json!(-1);
        let (head, _, rows) = company_lines(&red);
        assert_eq!(head, "Red flag: Change in Auditors: resignation");
        assert_eq!(rows[0].0, -1, "red flags first");
    }

    #[test]
    fn a_price_minutes_old_is_never_called_live() {
        use super::live_words;
        assert_eq!(
            live_words(true, Some(2), None),
            "Market open, live (checked every 2 s)"
        );
        assert_eq!(
            live_words(true, None, None),
            "Market open, live (checked every 2 s)"
        );
        // BSE: 15 minutes behind.
        assert!(live_words(true, Some(15 * 60 + 4), None).contains("this price is 15 min old"));
        assert_eq!(live_words(false, Some(900), None), "Market closed");
        assert_eq!(
            live_words(true, Some(30), Some("overnight")),
            "Market open (overnight session: limit orders only), live (checked every 2 s)"
        );
        assert!(
            live_words(true, Some(7 * 3600), Some("overnight"))
                .ends_with("this is the day session's last price")
        );
    }

    #[test]
    fn the_company_card_reads_in_crores_and_plain_words() {
        let v = serde_json::json!({
            "currency": "INR",
            "annual": [
                { "end": "2025-03-31", "values": { "TotalRevenue": 9.64693e12, "NetIncome": 6.9648e11 } },
                { "end": "2026-03-31", "values": { "TotalRevenue": 1.057219e13, "NetIncome": 8.0775e11 } },
            ],
            "quality": [
                { "end": "2025-03-31", "ratios": { "roe": 0.085, "debt_to_equity": 0.44 } },
                { "end": "2026-03-31", "ratios": { "roe": 0.09246, "debt_to_equity": 0.4403, "roic": null } },
            ],
        });
        let (lead, years, rows) = super::company_rows(&v);
        assert_eq!(years, ["Year to 2025-03", "Year to 2026-03"]);
        assert_eq!(rows[0].1[1], "₹10,57,219 crore");
        assert_eq!(rows[2].1[1], "9.2%");
        assert_eq!(rows[3].1[1], "–", "a missing ratio is a dash, never 0");
        assert!(
            lead.contains("₹9.2 on each ₹100") && lead.contains("₹0.44 of debt"),
            "{lead}"
        );
        // 0.36: a company reporting in dollars (Infosys, every US company) is never shown in ₹;
        // the figures are Infosys's year to March 2026, checked against its release.
        let usd = serde_json::json!({
            "currency": "USD",
            "annual": [{ "end": "2026-03-31", "values": { "TotalRevenue": 2.0158e10, "NetIncome": 3.31e9 } }],
            "quality": [{ "end": "2026-03-31", "ratios": { "roe": 0.316, "debt_to_equity": 0.099, "cash_conversion": 1.219 } }],
        });
        let (lead, _, rows) = super::company_rows(&usd);
        assert_eq!(rows[0].1[0], "20.2 bn USD");
        assert!(
            rows.iter().all(
                |(label, cells)| !label.contains('₹') && cells.iter().all(|c| !c.contains('₹'))
            ),
            "{rows:?}"
        );
        assert_eq!(rows[5].0, "Debt for each 1 USD of shareholders' money");
        assert_eq!(rows[5].1[0], "0.10 USD");
        assert!(
            !lead.contains('₹') && lead.ends_with("Its figures are in USD, as it reports them."),
            "{lead}"
        );
        let none = super::company_rows(
            &serde_json::json!({ "annual": [], "note": "No statements: an index." }),
        );
        assert_eq!(
            (none.0.as_str(), none.1.len()),
            ("No statements: an index.", 0)
        );
    }

    #[test]
    fn the_setup_card_leads_with_no_call_and_says_each_number() {
        let v = serde_json::json!({
            "verdict": "No call: on NSE since 2016 this setup didn't beat random stocks bought the same day with the same stop by more than chance.",
            "check": { "above_trend": true, "base_days": 100, "resistance": 1500.0, "depth": 0.18,
                "from_resistance": -0.02, "tightness": 0.9, "mother_low": null, "touches": 2, "volume_ratio": 1.3 },
            "market": { "index": "NIFTY 50", "above_10ema": false },
            "position": { "shares": 160, "notional": 235200.0, "loss_at_stop": 2480.0 },
            "risk": 0.0025, "risk_from": "the book's 0.25% when the market is under its 10-day average",
            "stop": 1440.0, "stop_from": "the right side's low", "target_r": 3.0,
            "no_edge_win": 0.25, "breakeven_win": 0.27,
            "record": { "exit": "1:3", "win_rate": 0.31, "trades": 131, "mean_r": -0.11, "random_mean_r": 0.01 },
            "record_summary": { "first": "2015-01-01", "last": "2026-12-02", "breakouts": 2888, "passing": 131 },
            "kelly": 0.0, "chance_of_10pct_fall": 0.12, "next_trades": 50,
        });
        let lines = super::setup_lines(&v);
        assert!(lines[0].starts_with("No call"), "{lines:#?}");
        assert!(lines[1].starts_with("It doesn't match"));
        let all = lines.join("\n");
        for want in [
            "20 weeks",
            "2% below",
            "fell 18%",
            "touched 2 times",
            "✗ Market: NIFTY 50 is below",
            "buy 160 shares",
            "25% of the time",
            "won 31% of 131 trades",
            "−0.11",
            "+0.01",
            "12%",
        ] {
            assert!(all.contains(want), "missing {want:?} in\n{all}");
        }
        let none = super::setup_lines(&serde_json::json!({ "verdict": "No call.", "check": null }));
        assert!(none[2].starts_with("✗ No base"), "{none:?}");
    }

    #[test]
    fn the_warnings_say_what_the_study_found_and_no_more() {
        let row = |d: &str, hit: f64, proven: bool| -> StudyRow {
            serde_json::from_value(serde_json::json!({
                "detector": d, "fired_train": 100, "fired_test": 100, "hit_train": hit,
                "hit_test": hit, "base_train": 0.13, "base_test": 0.13, "reversed_test": 0.5,
                "p_test": 0.0, "p_holm": 0.0, "proven": proven,
            }))
            .unwrap()
        };
        let line = super::study_line(&[
            row("jump", 0.26, true),
            row("gap", 0.175, true),
            row("band_hit", 0.13, false),
        ]);
        assert!(line.contains("after 2 of these 3 signs"), "{line}");
        assert!(line.contains("1.3 to 2.0 times"), "{line}");
        assert!(
            line.contains("coin flip") && line.contains("never say buy or sell"),
            "{line}"
        );
        assert!(super::study_line(&[row("gap", 0.13, false)]).contains("no sign has yet"));
    }

    use super::*;

    #[test]
    fn futures_follow_the_live_price_without_restarting_every_poll() {
        // ₹1,380 → ₹1,386.10 (the 30 Nov session): a 0.44% move, after 8 polls.
        assert!(should_reanchor(1380.0, 1386.1, REANCHOR_EVERY_POLLS));
        // Too soon after the last restart, or too small a move, or no futures yet: not yet.
        assert!(!should_reanchor(1380.0, 1386.1, REANCHOR_EVERY_POLLS - 1));
        assert!(!should_reanchor(1380.0, 1380.8, REANCHOR_EVERY_POLLS));
        assert!(!should_reanchor(0.0, 1380.8, REANCHOR_EVERY_POLLS));
        // Falls count as much as rises.
        assert!(should_reanchor(1380.0, 1378.0, REANCHOR_EVERY_POLLS));
    }
    #[test]
    fn a_closed_market_is_checked_less_often_but_never_given_up_on() {
        let quote = |open: bool| api::Quote {
            last_price: 1380.0,
            change_pct: None,
            last_trade_at: None,
            market_open: open,
            session: None,
            close_range: None,
            behind_secs: None,
        };
        let shown = "RELIANCE.NS";
        assert_eq!(poll_wait(&None, shown), LIVE_POLL);
        assert_eq!(
            poll_wait(&Some((shown.into(), quote(true))), shown),
            LIVE_POLL
        );
        assert_eq!(
            poll_wait(&Some((shown.into(), quote(false))), shown),
            CLOSED_POLL
        );
        // A closed quote for the symbol shown before doesn't slow down the new one.
        assert_eq!(
            poll_wait(&Some(("TCS.NS".into(), quote(false))), shown),
            LIVE_POLL
        );
        assert!(
            CLOSED_POLL.as_secs() <= 30,
            "wakes within half a minute of the open"
        );
    }
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

    #[gpui_kit::test]
    async fn instrument_starts_empty_and_back_returns_where_it_came_from(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::settings::init(cx);
        });
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1200.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| InstrumentView::new(window, cx))
            })
            .expect("window")
        });
        let backs = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = backs.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, _: &Back, _| seen.set(seen.get() + 1))
                .detach()
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(matches!(view.read(cx).state, Load::Empty), "starts empty");
            view.update(cx, |v, cx| {
                v.set_back(Some("Explore"));
                v.load("RELIANCE.NS".into(), cx)
            });
            // Loading, or already showing a copy cached on this computer by an earlier run.
            assert!(matches!(
                view.read(cx).state,
                Load::Loading(_) | Load::Ready(_)
            ));
            window.render_frame(cx);
            window.click("back", cx);
        })
        .unwrap();
        assert_eq!(backs.get(), 1, "Back asks the shell to return");
        // An empty search clears the screen and cancels any search still running.
        cx.update(|cx| view.update(cx, |v, cx| v.find(String::new(), None, cx)));
        cx.update(|cx| assert!(matches!(view.read(cx).state, Load::Empty)));
    }
}
