//! Explore: every NSE stock and ETF, screened. What passes the safety checks, what to avoid and why;
//! click a row for its full analysis.
use gpui_kit::component::{
    ActiveTheme, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};

use gpui_kit::component::Disableable as _;

use crate::{api, fmt, today::Open};
use gm_domain::analysis::lean::Action as LeanAction;

pub struct ExploreView {
    /// The exchange shown: nse, bse or a code from the server's market list.
    market: String,
    /// The exchanges on offer (from the last answer), so the picker stays while one loads.
    markets: Vec<api::MarketChoice>,
    view: &'static str,
    kind: &'static str,
    search: Entity<InputState>,
    data: Option<Result<api::Universe, String>>,
    funds: Option<Result<api::Funds, String>>,
    /// A new list is on its way: the old one stays on screen, dimmed, so the page doesn't jump.
    loading: bool,
    /// Which page of `PAGE` rows is shown, and the column the rows are sorted by.
    page: usize,
    sort: Option<&'static str>,
    /// The sort's direction: None is the column's natural order (0.33).
    asc: Option<bool>,
    /// The server's whole-list sort didn't arrive: the rows on screen are sorted, the rest not
    /// (0.35).
    sort_failed: bool,
    /// The latest trade per symbol shown (symbol with its exchange suffix).
    live: std::collections::HashMap<String, api::Tick>,
    /// The list's explanations are shown (0.30: the list first, the words on a click).
    explain: bool,
    _task: Option<Task<()>>,
    _poll: Task<()>,
}

/// Rows per page: enough to scan, few enough to keep live (one `/live` request per poll).
const PAGE: usize = 50;
/// The rows shown get their live prices this often.
const LIVE_POLL: std::time::Duration = std::time::Duration::from_secs(2);
/// The whole list (end-of-day screen) is fetched again every this many polls (5 minutes).
const RELOAD_POLLS: usize = 150;

impl EventEmitter<Open> for ExploreView {}

impl ExploreView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Filter by symbol or name"));
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Change) {
                this.load(cx);
            }
        })
        .detach();
        // Screenshots of a fund tab: GM_DESKTOP_EXPLORE=fund-index (or fund-parking, fund-active).
        let kind = match std::env::var("GM_DESKTOP_EXPLORE").as_deref() {
            Ok("fund-index") => "fund-index",
            Ok("fund-parking") => "fund-parking",
            Ok("fund-active") => "fund-active",
            _ => "all",
        };
        let view = match std::env::var("GM_DESKTOP_EXPLORE").as_deref() {
            Ok("momentum") => "momentum",
            Ok("penny") => "penny",
            _ => "consider",
        };
        let mut v = Self {
            market: std::env::var("GM_DESKTOP_MARKET").unwrap_or_else(|_| "nse".into()),
            markets: Vec::new(),
            view,
            kind,
            search,
            data: None,
            funds: None,
            loading: false,
            page: 0,
            sort: None,
            asc: None,
            sort_failed: false,
            live: std::collections::HashMap::new(),
            explain: false,
            _task: None,
            _poll: cx.spawn(async move |this, cx| {
                let mut polls = 0usize;
                loop {
                    cx.background_executor().timer(LIVE_POLL).await;
                    polls += 1;
                    let Ok(symbols) = this.update(cx, |v, cx| {
                        if polls.is_multiple_of(RELOAD_POLLS) {
                            v.refresh(cx);
                        }
                        v.visible_symbols()
                    }) else {
                        break;
                    };
                    if symbols.is_empty() {
                        continue;
                    }
                    if let Ok(ticks) = api::live(&symbols).await {
                        let _ = this.update(cx, |v, cx| {
                            if !ticks.is_empty() {
                                v.live.extend(ticks);
                                cx.notify();
                            }
                        });
                    }
                }
            }),
        };
        v.load(cx);
        v
    }

    /// Whether the sort runs low to high: the chosen direction, or the column's natural one
    /// (names A–Z and the fall from the high furthest first; the rest highest first).
    fn ascending(&self) -> bool {
        self.asc
            .unwrap_or(matches!(self.sort, Some("sort-name" | "sort-from_high")))
    }

    /// The sort runs against its column's natural order (a header clicked twice, or Reverse).
    fn reversed(&self) -> bool {
        self.asc
            .is_some_and(|a| a != matches!(self.sort, Some("sort-name" | "sort-from_high")))
    }

    /// Picks a sort, as a header click or the Sort by control does: a new column in its natural
    /// order, the same column again reversed, a third time off (0.33).
    fn pick_sort(&mut self, id: &'static str, cx: &mut Context<Self>) {
        if self.sort != Some(id) {
            self.sort = Some(id);
            self.asc = None;
        } else if self.asc.is_none() {
            self.asc = Some(!self.ascending());
        } else {
            self.sort = None;
            self.asc = None;
        }
        // Sorted at once on screen, then over the whole list by the server.
        self.load(cx);
        cx.notify();
    }

    /// The listings in the chosen order. Every sort orders the rows on screen at once, the way
    /// the server does (0.35: the click used to leave the old order up until the server answered,
    /// 1-2 s on production, so "Buy now first" sat over rows that said Wait). The server's answer
    /// then brings the order over the whole list; moves and swings use live prices too.
    fn sorted<'a>(&self, u: &'a api::Universe) -> Vec<&'a api::Listing> {
        let mut rows: Vec<&api::Listing> = u.items.iter().collect();
        let Some(sort) = self.sort else {
            return rows;
        };
        let key = |l: &api::Listing| -> SortKey {
            let tick = self.live.get(&format!("{}{}", l.symbol, u.suffix));
            // The same base as the columns on screen (#247).
            let live_move = tick
                .filter(|t| after_file(&t.at, u.as_of.as_deref()))
                .map_or(0.0, |t| t.change_pct / 100.0);
            SortKey::Num(match sort {
                "sort-1d" => Some(tick.map_or(l.return_1d, |t| t.change_pct / 100.0)),
                "sort-3d" => Some(with_today(l.return_3d, live_move)),
                "sort-1w" => Some(with_today(l.return_1w, live_move)),
                "sort-1m" => Some(with_today(l.return_1m, live_move)),
                "sort-1y" => Some(with_today(l.return_1y, live_move)),
                "sort-vol" => Some(l.vol_annual),
                "sort-lean" => lean_rank(u.leans.get(&l.symbol).and_then(|r| r.action)),
                "sort-value" => Some(l.median_value),
                "sort-price" => Some(l.last_close),
                "sort-from_high" => l.from_high_2y,
                "sort-momentum" => l.momentum_12_1,
                "sort-name" => {
                    return SortKey::Text(
                        u.names
                            .get(&l.symbol)
                            .map_or(l.symbol.to_lowercase(), |n| n.to_lowercase()),
                    );
                }
                _ => return SortKey::Num(None),
            })
        };
        order_rows(&mut rows, self.ascending(), key);
        rows
    }

    /// The rows on the current page.
    fn page_rows<'a>(&self, u: &'a api::Universe) -> Vec<&'a api::Listing> {
        self.sorted(u)
            .into_iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .collect()
    }

    /// The symbols on the current page, as the live route wants them (with the suffix).
    fn visible_symbols(&self) -> Vec<String> {
        match &self.data {
            Some(Ok(u)) if !self.kind.starts_with("fund-") => self
                .page_rows(u)
                .iter()
                .map(|l| format!("{}{}", l.symbol, u.suffix))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The list fetched again in the background: no dimming, the page kept.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let page = self.page;
        self.load(cx);
        self.page = page;
        self.loading = false;
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.page = 0;
        let (market, view, kind, q) = (
            self.market.clone(),
            self.view,
            self.kind,
            self.search.read(cx).value().to_string(),
        );
        let sort = self.sort.and_then(|s| s.strip_prefix("sort-"));
        let dir = self.asc.map(|a| if a { "asc" } else { "desc" });
        if let Some(use_for) = kind.strip_prefix("fund-") {
            let use_for = use_for.to_string();
            self._task = Some(cx.spawn(async move |this, cx| {
                let f = api::funds(&use_for, &q).await;
                this.update(cx, |v, cx| {
                    v.funds = Some(f);
                    cx.notify();
                })
                .ok();
            }));
            return;
        }
        if let Some((u, _)) = api::from_disk(|| api::universe(&market, view, kind, &q, sort, dir)) {
            self.data = Some(Ok(u));
        }
        self.loading = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let data = api::universe(&market, view, kind, &q, sort, dir).await;
            this.update(cx, |v, cx| {
                if let Ok(u) = &data
                    && !u.markets.is_empty()
                {
                    v.markets = u.markets.clone();
                }
                // An answer that failed keeps the list on screen; with a sort on, say that only
                // these rows are sorted (0.35).
                v.sort_failed = data.is_err() && v.data.is_some() && v.sort.is_some();
                if data.is_ok() || v.data.is_none() {
                    v.data = Some(data);
                }
                v.loading = false;
                cx.notify();
            })
            .ok();
        }));
    }

    fn india(&self) -> bool {
        matches!(self.market.as_str(), "nse" | "bse")
    }

    /// The US boards (0.29): NYSE, NASDAQ and the S&P 500, with the momentum list.
    fn us(&self) -> bool {
        matches!(self.market.as_str(), "nyse" | "nasdaq" | "us")
    }

    /// Where the penny tab is (0.29): NSE, BSE, NYSE and NASDAQ.
    fn penny_boards(&self) -> bool {
        matches!(self.market.as_str(), "nse" | "bse" | "nyse" | "nasdaq")
    }

    fn choose_market(&mut self, code: String, cx: &mut Context<Self>) {
        self.market = code;
        if !self.india() {
            // Funds, ETFs and the momentum lean are India's (the lean was tested on NSE only).
            self.kind = "all";
            if matches!(self.view, "five_star" | "buy_now")
                || (self.view == "momentum" && !self.us())
                || (self.view == "penny" && !self.penny_boards())
            {
                self.view = "consider";
            }
        }
        self.load(cx);
        cx.notify();
    }

    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        view: Option<&'static str>,
        kind: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> Button {
        let funds = self.kind.starts_with("fund-");
        let on =
            view.is_some_and(|v| v == self.view && !funds) || kind.is_some_and(|k| k == self.kind);
        Button::new(id)
            .label(label)
            .ghost()
            .compact()
            .selected(on)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(v) = view {
                    this.view = v;
                    // Leaving the fund lists for a list of shares.
                    if this.kind.starts_with("fund-") {
                        this.kind = "all";
                    }
                }
                if let Some(k) = kind {
                    this.kind = k;
                }
                this.load(cx);
                cx.notify();
            }))
    }
}

impl Render for ExploreView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, border, hover) = (t.muted_foreground, t.border, t.list_hover);
        let header = v_flex()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Explore the markets"))
            .child(div().w_full().text_sm().text_color(muted).child(
                "Pick a market, then a list. Click any row for the whole answer: what to do, how much, and where to sell.",
            ))
            .child(
                h_flex()
                    .mt_3()
                    .flex_wrap()
                    .gap_1()
                    .children(self.markets.iter().map(|m| {
                        let code = m.code.clone();
                        Button::new(SharedString::from(format!("m-{}", m.code)))
                            .label(m.name.clone())
                            .ghost()
                            .compact()
                            .selected(m.code == self.market)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.choose_market(code.clone(), cx)
                            }))
                    })),
            )
            .children(self.markets.iter().find(|m| m.code == self.market).map(|m| {
                div().text_xs().text_color(muted).child(format!(
                    "{}: {}{}.{}",
                    m.name,
                    m.index,
                    m.as_of.as_ref().map(|d| format!(", prices as of {d}")).unwrap_or_default(),
                    if m.code == "cn" {
                        " Beijing's exchange isn't carried by our price source, so it isn't offered."
                    } else {
                        ""
                    }
                ))
            }))
            .child({
                let india = self.india();
                h_flex()
                    .mt_2()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(self.tab("v-consider", "Passes safety checks", Some("consider"), None, cx))
                    .child(self.tab("v-avoid", "Avoid: hard to sell or risky", Some("avoid"), None, cx))
                    .when(self.us(), |r| {
                        r.child(self.tab("v-momentum", "Rose most in a year", Some("momentum"), None, cx))
                    })
                    .when(self.penny_boards(), |r| {
                        r.child(self.tab("v-penny", "Penny shares", Some("penny"), None, cx))
                    })
                    .when(india, |r| {
                        r.child(self.tab("v-buy-now", "Buy now", Some("buy_now"), None, cx))
                            .child(self.tab("v-momentum", "Rose most in a year", Some("momentum"), None, cx))
                            .child(self.tab("v-five-star", "5-Star watch", Some("five_star"), None, cx))
                            .child(div().w(crate::tokens::GAP))
                            .child(self.tab("k-all", "All", None, Some("all"), cx))
                            .child(self.tab("k-stock", "Stocks", None, Some("stock"), cx))
                            .child(self.tab("k-etf", "ETFs", None, Some("etf"), cx))
                            .child(div().w(crate::tokens::GAP))
                            .child(self.tab("f-parking", "Park cash", None, Some("fund-parking"), cx))
                            .child(self.tab("f-index", "Index funds", None, Some("fund-index"), cx))
                            .child(self.tab("f-active", "Active funds", None, Some("fund-active"), cx))
                    })
                    .child(div().w(crate::tokens::INPUT_L).child(Input::new(&self.search)))
            })
            // The key to the actions is part of "How to read this list" (0.30: the list first).
            .when(!self.kind.starts_with("fund-") && self.explain, |h| {
                h.child(what_to_do_key(self.india(), cx))
            })
            .child(
                div()
                    .id("explore-status")
                    .test_support()
                    .h(crate::tokens::STATUS_H)
                    .text_sm()
                    .text_color(muted)
                    .child(if self.loading {
                        let name = self
                            .markets
                            .iter()
                            .find(|m| m.code == self.market)
                            .map_or("the list".to_string(), |m| m.name.clone());
                        format!("Loading {name}…")
                    } else {
                        String::new()
                    }),
            );
        if self.kind.starts_with("fund-") {
            // The words stay as wide as the panel; only the table scrolls sideways.
            let (intro, body) = match &self.funds {
                None => (div(), div().mt_6().child("Loading AMFI's fund list…")),
                Some(Err(e)) => (div(), div().mt_6().child(SharedString::from(e.clone()))),
                Some(Ok(f)) => {
                    crate::ready(window, cx, "explore");
                    let pct = |r: Option<f64>| r.map(fmt::pct).unwrap_or_else(|| "–".into());
                    let mut intro = v_flex()
                        .mt_3()
                        .child(div().w_full().text_sm().child(f.note.clone()))
                        .child(div().text_xs().text_color(muted).child(format!(
                            "{} direct-growth schemes, NAVs as of {} (AMFI).",
                            f.n,
                            f.as_of.clone().unwrap_or_default()
                        )));
                    let mut list = v_flex().child(
                        h_flex()
                            .w_full()
                            .mt_2()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(muted)
                            .child(div().w(crate::tokens::COL_LABEL).child("Follows"))
                            .child(div().flex_1().child("Fund"))
                            .child(div().w(crate::tokens::SPARK_W).pl_2().child("Past year"))
                            .child(div().w(crate::tokens::COL_NUM).text_right().child("NAV"))
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_S)
                                    .text_right()
                                    .child("Past month"),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_S)
                                    .text_right()
                                    .child("Past 3 months"),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_S)
                                    .text_right()
                                    .child("Past year"),
                            ),
                    );
                    // The pick: the top fund for each index (the list comes best first within
                    // each), or the top parking fund. Active funds get none.
                    let mut picked = std::collections::HashSet::new();
                    let parking = self.kind == "fund-parking";
                    let active = self.kind == "fund-active";
                    if let Some(top) = f.items.first().filter(|_| parking) {
                        intro = intro.child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "Pick: {}. It earned {} over the past year and its value barely moves; the next few are as good.",
                            top.name,
                            pct(top.return_1y)
                        )));
                    }
                    // What happened, in one line: the middle fund's year and the spread (0.23).
                    if let Some(line) = what_happened(&f.items) {
                        intro = intro.child(div().mt_1().text_sm().child(line));
                    }
                    if !parking && !active {
                        intro = intro.child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child(
                            "Pick (★): for each index, the fund that kept the most of the index's return over the past year, which mostly means the lowest costs.",
                        ));
                    }
                    for x in &f.items {
                        let pick = !active
                            && picked.insert(x.index.clone())
                            && (parking || x.index.is_some());
                        list = list.child(
                            h_flex()
                                .w_full()
                                .py_1()
                                .border_b_1()
                                .border_color(border)
                                .child(
                                    div()
                                        .w(crate::tokens::COL_LABEL)
                                        .text_sm()
                                        .text_color(muted)
                                        .child(x.index.clone().unwrap_or_default()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .when(pick, |d| d.font_weight(FontWeight::BOLD))
                                        .child(if pick {
                                            format!("★ {}", x.name)
                                        } else {
                                            x.name.clone()
                                        }),
                                )
                                // Its NAV every 4 weeks over the year (0.23).
                                .child(
                                    div()
                                        .w(crate::tokens::SPARK_W)
                                        .pl_2()
                                        .text_color(muted)
                                        .map(|d| {
                                            if x.spark.len() < 2 {
                                                d.child("–")
                                            } else {
                                                d.child(crate::ui::sparkline(&x.spark, false, cx))
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM)
                                        .text_right()
                                        .child(fmt::price(x.nav)),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child(pct(x.return_1m)),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child(pct(x.return_3m)),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child(pct(x.return_1y)),
                                ),
                        );
                    }
                    (div().child(intro), list)
                }
            };
            return v_flex()
                .w_full()
                .child(header)
                .child(intro)
                .child(crate::tokens::wide_table("funds-table", body));
        }
        let body = match &self.data {
            None => div().mt_6().child("Loading the exchange…"),
            Some(Err(e)) => div()
                .mt_6()
                .text_color(cx.theme().danger)
                .child(SharedString::from(e.clone())),
            Some(Ok(u)) => {
                crate::ready(window, cx, "explore");
                let summary = if u.n_listings == 0 {
                    "This market is still being fetched; the list fills in as it arrives."
                        .to_string()
                } else {
                    format!(
                        "{} listings as of {} ({} trading days of history): {} pass the safety checks, {} to avoid. Showing {}.{}",
                        u.n_listings,
                        u.as_of.clone().unwrap_or_default(),
                        u.days_of_history,
                        u.n_consider,
                        u.n_avoid,
                        u.items.len(),
                        if u.currency.is_empty() || u.currency == "INR" {
                            String::new()
                        } else {
                            format!(" Prices in {}; traded value in rupees.", u.currency)
                        }
                    )
                };
                let rows = self.page_rows(u);
                let total = u.items.len();
                let (from, to) = (self.page * PAGE, (self.page * PAGE + rows.len()).min(total));
                let newest = rows
                    .iter()
                    .filter_map(|l| self.live.get(&format!("{}{}", l.symbol, u.suffix)))
                    .map(|t| t.at.clone())
                    .max();
                // BSE rows (suffix .BO) and world futures (GC=F) come from delayed feeds.
                let delay = rows
                    .first()
                    .and_then(|l| fmt::feed_delay(&format!("{}{}", l.symbol, u.suffix)));
                let pal = crate::tokens::palette(cx);
                let sort_head = |id: &'static str,
                                 label: &'static str,
                                 w,
                                 this: &Self,
                                 cx: &mut Context<Self>| {
                    let on = this.sort == Some(id);
                    let arrow = if this.ascending() { "▲" } else { "▼" };
                    div()
                        .id(id)
                        .test_support()
                        .w(w)
                        .when(!matches!(id, "sort-name" | "sort-lean"), |d| d.text_right())
                        .when(id == "sort-lean", |d| d.pl_4())
                        .cursor_pointer()
                        .when(on, |d| d.font_weight(FontWeight::BOLD))
                        .child(if on {
                            format!("{label} {arrow}")
                        } else {
                            label.to_string()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| this.pick_sort(id, cx)))
                };
                // The Sort by control (0.33): the same sorts as the headers, in words.
                let has_leans = u.leans.values().any(|l| l.action.is_some());
                let options: Vec<(&'static str, &'static str)> = [
                    ("sort-lean", "Buy now first"),
                    ("sort-1d", "Today"),
                    ("sort-1w", "Past week"),
                    ("sort-1m", "Past month"),
                    ("sort-1y", "Past year"),
                    ("sort-value", "Most traded"),
                    ("sort-from_high", "Furthest under its high"),
                    ("sort-vol", "Swings"),
                    ("sort-name", "Name"),
                    ("sort-price", "Price"),
                ]
                .into_iter()
                .filter(|(id, _)| has_leans || *id != "sort-lean")
                .collect();
                let sort_by = h_flex()
                    .mt_2()
                    .gap_1()
                    .flex_wrap()
                    .items_center()
                    .text_sm()
                    .child(div().text_color(muted).child("Sort by"))
                    .children(options.into_iter().map(|(id, label)| {
                        let on = self.sort == Some(id);
                        // The words say the direction (0.35): reversed, "Buy now first" reads
                        // "Don't buy now first", not the same words with a small arrow.
                        let label = if on && self.reversed() {
                            reversed_words(id).unwrap_or(label)
                        } else {
                            label
                        };
                        Button::new(SharedString::from(format!("by-{id}")))
                            .label(label)
                            .compact()
                            .when(on, |b| b.primary())
                            .when(!on, |b| b.ghost())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.sort != Some(id) {
                                    this.pick_sort(id, cx);
                                }
                            }))
                    }))
                    .children(self.sort.map(|_| {
                        Button::new("sort-dir")
                            .label("Reverse")
                            .compact()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.asc = Some(!this.ascending());
                                this.load(cx);
                                cx.notify();
                            }))
                    }))
                    .children(self.sort.map(|_| {
                        Button::new("sort-clear")
                            .label("Clear")
                            .compact()
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sort = None;
                                this.asc = None;
                                this.load(cx);
                                cx.notify();
                            }))
                    }))
                    .children(self.sort_failed.then(|| {
                        div()
                            .id("sort-failed")
                            .test_support()
                            .text_color(muted)
                            .child("Couldn't sort the whole list (no answer from the server): the rows here are sorted, the rest of the list isn't yet.")
                    }));
                let pages = total.div_ceil(PAGE).max(1);
                let pager = h_flex()
                    .mt_2()
                    .gap_2()
                    .items_center()
                    .text_sm()
                    .child(
                        Button::new("page-prev")
                            .label("Previous")
                            .ghost()
                            .compact()
                            .disabled(self.page == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.page = this.page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(div().text_color(muted).child(format!(
                        "Rows {}–{} of {} (page {} of {pages})",
                        fmt::count(from + usize::from(total > 0)),
                        fmt::count(to),
                        fmt::count(total),
                        self.page + 1
                    )))
                    .child(
                        Button::new("page-next")
                            .label("Next")
                            .ghost()
                            .compact()
                            .disabled(self.page + 1 >= pages)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.page = (this.page + 1).min(pages - 1);
                                cx.notify();
                            })),
                    );
                // The words stay as wide as the panel; only the table scrolls sideways.
                let live_leans = u.leans.values().filter(|l| l.live_at.is_some()).count();
                // The list first (0.30 UI walk): one line on the market and the counts; the
                // explanations behind "How to read this list".
                let explain = self.explain;
                let plain_view = matches!(self.view, "consider" | "avoid" | "all");
                let intro = v_flex()
                    .mt_3()
                    .children(u.market_today.as_ref().and_then(|m| m["words"].as_str()).map(|w| {
                        let first = w.split(". ").next().unwrap_or(w).trim_end_matches('.');
                        div().w_full().mb_1().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!(
                            "{}.{}",
                            if explain { w.trim_end_matches('.') } else { first },
                            if live_leans > 0 && explain {
                                " Each row's action and line include today's live price."
                            } else {
                                ""
                            }
                        ))
                    }))
                    .children(
                        u.note
                            .clone()
                            .filter(|_| explain || !plain_view)
                            .map(|n| div().w_full().mb_2().text_sm().child(n)),
                    )
                    .children((self.view == "consider" && explain).then(|| {
                        div().w_full().mb_1().text_sm().child(safety_line())
                    }))
                    .children((self.view == "avoid" && explain && !u.avoid_reasons.is_empty()).then(|| {
                        let n = |k: &str| u.avoid_reasons.get(k).copied().unwrap_or(0);
                        div().w_full().mb_1().text_sm().child(format!(
                            "Why they are here: {} are hard to sell at a fair price (under ₹1 crore traded on a typical day), {} have too little history (under {} trading days), {} swing too much (over {:.0}% a year). A listing can have more than one reason.",
                            fmt::count(n("thin")),
                            fmt::count(n("new")),
                            fmt::count(gm_domain::analysis::screen::MIN_DAYS),
                            fmt::count(n("jumpy")),
                            gm_domain::analysis::screen::MAX_VOL * 100.0
                        ))
                    }))
                    .child(div().text_sm().text_color(muted).child(summary))
                    .child(
                        Button::new("explain")
                            .label(if explain { "Hide how to read this list" } else { "How to read this list" })
                            .ghost()
                            .compact()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.explain = !this.explain;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("explore-live")
                            .test_support()
                            // A minimum, not a fixed height: wrapped onto a third line in a narrow
                            // panel, a fixed height drew it over the pager (0.30 UI walk).
                            .min_h(crate::tokens::STATUS_2_H)
                            .text_sm()
                            .text_color(muted)
                            .child(match &newest {
                                Some(at) => match delay {
                                    // A delayed exchange is never called live (#238).
                                    Some(m) => format!(
                                        "Prices for the rows shown, every 2 s, about {m} minutes behind the exchange (its feed is delayed; last trade {}). The % columns are how it already moved, not forecasts. Click a column, or use Sort by, to sort the whole list; click again to reverse.",
                                        fmt::ist(at)
                                    ),
                                    None => format!(
                                        "Live prices for the rows shown, every 2 s (last trade {}). The % columns are how it already moved, not forecasts. Click a column, or use Sort by, to sort the whole list; click again to reverse.",
                                        fmt::ist(at)
                                    ),
                                },
                                None => match u.as_of.as_deref() {
                                    Some(d) if !d.is_empty() => format!(
                                        "Prices are the last close (as of {d}); live prices appear while the exchange trades. The % columns are how it already moved, not forecasts. Click a column, or use Sort by, to sort the whole list; click again to reverse."
                                    ),
                                    _ => String::new(),
                                },
                            }),
                    )
                    .child(pager);
                let mut list = v_flex().child(sort_by).child(
                    h_flex()
                        .w_full()
                        .mt_2()
                        .py_1()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(sort_head(
                            "sort-name",
                            "Symbol",
                            crate::tokens::COL_LABEL,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-price",
                            "Price",
                            crate::tokens::COL_NUM_L,
                            self,
                            cx,
                        ))
                        .child(if has_leans {
                            sort_head(
                                "sort-lean",
                                "What to do",
                                crate::tokens::COL_ACTION,
                                self,
                                cx,
                            )
                            .into_any_element()
                        } else {
                            div()
                                .w(crate::tokens::COL_ACTION)
                                .pl_4()
                                .child("What to do")
                                .into_any_element()
                        })
                        .child(
                            div()
                                .w(crate::tokens::COL_NUM_L)
                                .text_right()
                                .child("Sell below"),
                        )
                        .child(div().w(crate::tokens::COL_NUM).pl_2().child("Sell by"))
                        .child(div().w(crate::tokens::SPARK_W).child("Past 6 weeks"))
                        .child(sort_head(
                            "sort-1d",
                            "Today so far",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-3d",
                            "Past 3 days",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-1w",
                            "Past week",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-1m",
                            "Past month",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-1y",
                            "Past year",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(sort_head(
                            "sort-vol",
                            "Swings a year",
                            crate::tokens::COL_NUM,
                            self,
                            cx,
                        ))
                        .child(
                            div()
                                .w(crate::tokens::COL_NUM_L)
                                .text_right()
                                .child("Worst fall, 1 yr"),
                        )
                        .child(sort_head(
                            "sort-value",
                            "Traded a day",
                            crate::tokens::COL_NUM_L,
                            self,
                            cx,
                        ))
                        .child(
                            div()
                                .w(crate::tokens::COL_NUM_L)
                                .text_right()
                                .child("₹10 lakh moves it"),
                        )
                        .child(div().flex_1().pl_4().child("Why")),
                );
                for l in rows.iter() {
                    let symbol = format!("{}{}", l.symbol, u.suffix);
                    let tick = self.live.get(&symbol);
                    let price = tick.map_or(l.last_close, |t| t.price);
                    let today = tick.map_or(l.return_1d, |t| t.change_pct / 100.0);
                    // The period columns run to the file's last close; while a newer session
                    // trades, today's live move is added so a row has one base (#247).
                    let live_move = tick
                        .filter(|t| after_file(&t.at, u.as_of.as_deref()))
                        .map_or(0.0, |t| t.change_pct / 100.0);
                    let to_now = |r: f64| with_today(r, live_move);
                    let name = u.names.get(&l.symbol).cloned();
                    let row_lean = u.leans.get(&l.symbol).cloned().unwrap_or_default();
                    let signed = |x: f64| {
                        div()
                            .w(crate::tokens::COL_NUM)
                            .text_right()
                            .text_color(if x > 0.0 {
                                pal.up
                            } else if x < 0.0 {
                                pal.down
                            } else {
                                muted
                            })
                            .child(fmt::pct(x))
                    };
                    list = list.child(
                        h_flex()
                            .w_full()
                            // Keyed by symbol: live sorting reorders rows, and a click must open the row pressed.
                            .id(SharedString::from(format!("u-{symbol}")))
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .hover(move |s| s.bg(hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone()))))
                            // The symbol, and the company's name under it (0.30 UI walk).
                            .child(
                                v_flex()
                                    .w(crate::tokens::COL_LABEL)
                                    .min_w_0()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{}{}", l.symbol, if l.etf { " · ETF" } else { "" })))
                                    .children(name.clone().map(|n| div().text_xs().text_color(muted).truncate().child(crate::fmt::title_case(&n)))),
                            )
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(fmt::price(price)))
                            .child(div().w(crate::tokens::COL_ACTION).pl_4().text_sm().font_weight(FontWeight::SEMIBOLD).truncate().children(row_lean.action.map(|a| {
                                // One line per row: "Buy now · news".
                                let label = crate::ui::lean_label(a, false);
                                let text = if row_lean.news_driven { format!("{} · news", label.split(" · ").next().unwrap_or(label)) } else { label.to_string() };
                                div().text_color(crate::tokens::ink(crate::tokens::lean_color(a, cx), cx)).child(text)
                            })))
                            // When to sell (0.23): at a close below the stop, else on the date.
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(row_lean.exit.as_ref().map_or("–".to_string(), |e| fmt::price(e.stop))))
                            .child(div().w(crate::tokens::COL_NUM).pl_2().text_color(muted).child(match (row_lean.action, row_lean.exit.as_ref().and_then(|e| e.sell_by)) {
                                (Some(LeanAction::BuyNow), Some(d)) => d.format("%-d %b").to_string(),
                                _ => "–".to_string(),
                            }))
                            .child(div().w(crate::tokens::SPARK_W).text_color(muted).map(|d| if row_lean.spark.len() < 2 { d.child("–") } else { d.child(crate::ui::sparkline(&row_lean.spark, false, cx)) }))
                            .child(signed(today))
                            .child(signed(to_now(l.return_3d)))
                            .child(signed(to_now(l.return_1w)))
                            .child(signed(to_now(l.return_1m)))
                            .child(signed(to_now(l.return_1y)))
                            .child(div().w(crate::tokens::COL_NUM).text_right().child(format!("{:.0}%", l.vol_annual * 100.0)))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(fmt::pct(l.worst_fall_1y)))
                            // Currency pairs and the futures lists have no traded value to show.
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(if l.median_value > 0.0 { traded(l.median_value) } else { "–".to_string() }))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(row_lean.impact_10l.map_or("–".to_string(), |m| format!("{:.2}%", m * 100.0))))
                            .child(div().flex_1().min_w_0().pl_4().text_sm().text_color(muted).truncate().child(match (self.view, l.momentum_12_1) {
                                ("momentum", Some(m)) => format!("Rose {} over the past year (skipping the last month). {}", fmt::pct(m), l.reasons.join(" ")),
                                ("penny", _) => penny_row(u.penny.as_ref().and_then(|p| p.get(&l.symbol))),
                                _ => [row_lean.driver.as_ref().map(|d| format!("Changed by today's news: {}", d.words)).unwrap_or_default(), name.clone().unwrap_or_default(), l.reasons.join(" ")]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            })),
                    );
                }
                v_flex().child(intro).child(crate::tokens::wide_table(
                    "stocks-table",
                    div().min_w(crate::tokens::EXPLORE_TABLE_MIN).child(list),
                ))
            }
        };
        v_flex().w_full().child(header).child(
            div()
                .w_full()
                .when(self.loading, |d| d.opacity(crate::tokens::STALE_OPACITY))
                .child(body),
        )
    }
}

/// What "Passes safety checks" means, with the screen's own thresholds.
pub fn safety_line() -> String {
    use gm_domain::analysis::screen::{MAX_VOL, MIN_DAYS, MIN_TRADED_VALUE};
    format!(
        "Passes safety checks means three things: it trades ₹{:.0} crore or more on a typical day (so you can sell at a fair price), it has at least {} trading days (about 2 years) of history, and it swings less than {:.0}% a year. It says nothing about whether the price will rise: the What to do column says that.",
        MIN_TRADED_VALUE / 1e7,
        fmt::count(MIN_DAYS),
        MAX_VOL * 100.0
    )
}

/// "Over the past year the middle fund here rose 9.1%; most were between 7.0% and 11.2%."
fn what_happened(funds: &[crate::api::Fund]) -> Option<String> {
    let mut y: Vec<f64> = funds.iter().filter_map(|f| f.return_1y).collect();
    if y.len() < 4 {
        return None;
    }
    y.sort_by(f64::total_cmp);
    let at = |q: f64| y[((y.len() - 1) as f64 * q).round() as usize];
    Some(format!(
        "Over the past year the middle fund here {} {}; most were between {} and {}.",
        if at(0.5) >= 0.0 { "rose" } else { "fell" },
        fmt::pct(at(0.5).abs()).trim_start_matches('+'),
        fmt::pct(at(0.1)),
        fmt::pct(at(0.9))
    ))
}

/// A day's traded value in rupees, short enough for its column: ₹2.7 lakh cr, ₹842 cr, ₹74 lakh.
/// A penny row's line (0.29): passes the potential rule, with its sales growth; or why not.
pub fn penny_row(c: Option<&serde_json::Value>) -> String {
    let Some(c) = c else {
        return "Not checked yet.".to_string();
    };
    if c["passes"] == true {
        let b = &c["business"];
        let f = |k: &str| b[k].as_f64().unwrap_or(f64::NAN);
        format!(
            "Passes the potential rule: sales {:+.0}% on the year before, profitable over the last year, debt under its equity. Not proven.",
            (f("sales_now") / f("sales_before") - 1.0) * 100.0
        )
    } else {
        format!(
            "Not on the list: {}.",
            c["why_not"].as_str().unwrap_or("not checked")
        )
    }
}

/// What each action means, with how it did across NSE (`guide::LEAN_STUDY`).
fn what_to_do_key(india: bool, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    if !india {
        // 0.29: no Buy now / Wait / Avoid outside India, and no NSE figures quoted as if local.
        return crate::ui::card(cx).mt_2().text_sm().child(
            "Outside India the rows show no Buy now, Wait or Avoid. Each row states its lights as facts: where it stands against its 200-day average, the past year, how much it swings, any big fall this month. The lean was tested on NSE, where Buy now beat the average share by 0.84% a month; on today's S&P 500 since 2016 it showed no edge, and other markets are untested. \"Passes safety checks\" and \"Avoid\" are about how easy it is to sell and how risky it is, not forecasts.",
        );
    }
    let study = |a: Option<LeanAction>| {
        crate::guide::LEAN_STUDY
            .iter()
            .find(|(x, _, _)| *x == a)
            .map_or((0.0, 0.0), |(_, p, m)| (*p, *m))
    };
    let row = |a: LeanAction, meaning: &str| {
        let (p, m) = study(Some(a));
        h_flex()
            .gap_2()
            .items_start()
            .child(
                div()
                    .w(crate::tokens::COL_ACTION)
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::tokens::ink(crate::tokens::lean_color(a, cx), cx))
                    .child(crate::ui::lean_label(a, false)),
            )
            .child(div().flex_1().min_w_0().child(format!(
                "{meaning} Bought on such days and held a month: {:.0}% made money, {} on average after costs.",
                p * 100.0,
                fmt::pct(m)
            )))
    };
    let (p, m) = study(None);
    crate::ui::card(cx).mt_2().gap_1().text_sm()
        .child(row(
            LeanAction::BuyNow,
            "Up over the past year and above its 200-day average, swings calm, no big fall this month.",
        ))
        .child(row(LeanAction::Wait, "The signs disagree, or it is swinging hard."))
        .child(row(LeanAction::Avoid, "Falling: down over the year and below its 200-day average."))
        .child(div().text_color(muted).child(format!(
            "Any NSE share on any day: {:.0}%, {}. Tested on 1,185 NSE shares, 2016 to 2026. The edge is small and holds on average, not for every share: spread money over several, and open a row for its stop and amount.{}",
            p * 100.0,
            fmt::pct(m),
            ""
        )))
}

fn traded(v: f64) -> String {
    if v >= 1e12 {
        format!("₹{:.1} lakh cr", v / 1e12)
    } else if v >= 1e7 {
        format!("₹{:.0} cr", v / 1e7)
    } else {
        format!("₹{:.0} lakh", v / 1e5)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_penny_row_says_it_passes_or_why_not() {
        let pass = serde_json::json!({"passes": true, "business": {"sales_now": 130.0, "sales_before": 100.0}});
        assert_eq!(
            super::penny_row(Some(&pass)),
            "Passes the potential rule: sales +30% on the year before, profitable over the last year, debt under its equity. Not proven."
        );
        let fail = serde_json::json!({"passes": false, "why_not": "debt above its equity"});
        assert_eq!(
            super::penny_row(Some(&fail)),
            "Not on the list: debt above its equity."
        );
        assert_eq!(super::penny_row(None), "Not checked yet.");
    }

    #[test]
    fn traded_values_fit_their_column() {
        assert_eq!(super::traded(2.7297e12), "₹2.7 lakh cr");
        assert_eq!(super::traded(8.42e9), "₹842 cr");
        assert_eq!(super::traded(7.38e6), "₹74 lakh");
    }

    use super::*;

    #[test]
    fn safety_checks_and_fund_years_read_plainly() {
        let line = safety_line();
        assert!(
            line.contains("₹1 crore") && line.contains("500 trading days") && line.contains("60%"),
            "{line}"
        );
        let funds: Vec<crate::api::Fund> = (0..10)
            .map(|k| {
                serde_json::from_value(serde_json::json!({
                    "name": format!("F{k}"), "nav": 10.0, "return_1y": 0.05 + 0.01 * k as f64,
                    "return_1m": null, "return_3m": null, "index": null,
                }))
                .unwrap()
            })
            .collect();
        assert_eq!(
            what_happened(&funds).unwrap(),
            "Over the past year the middle fund here rose 10.00%; most were between +6.00% and +13.00%."
        );
        assert!(what_happened(&funds[..3]).is_none());
    }
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size};

    #[gpui_kit::test]
    async fn choosing_an_exchange_loads_its_list_and_hides_india_only_tabs(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1300.), px(800.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ExploreView::new(window, cx))
            })
            .expect("window")
        });
        let u: api::Universe = serde_json::from_value(serde_json::json!({
            "markets": [
                {"code": "nse", "name": "India (NSE)", "index": "every share and ETF", "as_of": "2026-11-27"},
                {"code": "jp", "name": "Japan (Tokyo)", "index": "Nikkei 225", "as_of": null},
            ],
            "suffix": ".NS", "currency": "INR", "names": {}, "as_of": "2026-11-27",
            "days_of_history": 500, "n_listings": 0, "n_consider": 0, "n_avoid": 0, "items": [],
        }))
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.markets = u.markets.clone();
                v.data = Some(Ok(u));
                v.view = "momentum";
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find("v-momentum").visible());
            assert!(window.find("v-five-star").visible());
            window.click("m-jp", cx);
            let v = view.read(cx);
            assert_eq!(v.market, "jp");
            assert!(v.loading, "the Japanese list is being loaded");
            assert!(
                v.data.is_some(),
                "the old list stays on screen (dimmed) so the page doesn't jump"
            );
            assert_eq!(
                (v.view, v.kind),
                ("consider", "all"),
                "India-only choices reset"
            );
            window.render_frame(cx);
            assert!(
                window.try_find("v-momentum").is_none(),
                "the lean was tested on NSE only"
            );
            assert!(
                window.find("m-nse").visible(),
                "the picker stays while loading"
            );
            // 0.29: the US boards keep the momentum list (with its US result in the note).
            view.update(cx, |v, cx| {
                v.view = "momentum";
                v.choose_market("nasdaq".to_string(), cx);
                assert_eq!(v.view, "momentum");
            });
            window.render_frame(cx);
            assert!(window.find("v-momentum").visible());
            assert!(window.try_find("v-five-star").is_none(), "5-Star is NSE's");
        })
        .unwrap();
    }

    /// 0.35: the list as the owner saw it, a lean on every row, in the server's order before
    /// the sort: Wait, Avoid, Buy now, no lean, Buy now.
    fn mixed() -> api::Universe {
        serde_json::from_value(serde_json::json!({
            "markets": [], "suffix": ".NS", "currency": "INR", "as_of": "2026-12-16",
            "names": {"HDFCBANK": "HDFC Bank", "ICICIBANK": "Icici Bank", "BSE": "BSE Limited", "ZEN": "Zen Tech", "ABB": "ABB India"},
            "days_of_history": 500, "n_listings": 5, "n_consider": 5, "n_avoid": 0,
            "items": [
                {"symbol": "HDFCBANK", "etf": false, "median_value": 9e9, "vol_annual": 0.2, "return_1y": 0.1, "worst_fall_1y": -0.1, "last_close": 879.0, "momentum_12_1": null, "from_high_2y": -0.05, "reasons": []},
                {"symbol": "ICICIBANK", "etf": false, "median_value": 8e9, "vol_annual": 0.2, "return_1y": 0.1, "worst_fall_1y": -0.1, "last_close": 1633.0, "momentum_12_1": null, "from_high_2y": -0.20, "reasons": []},
                {"symbol": "BSE", "etf": false, "median_value": 7e9, "vol_annual": 0.4, "return_1y": 0.9, "worst_fall_1y": -0.2, "last_close": 4038.0, "momentum_12_1": null, "from_high_2y": null, "reasons": []},
                {"symbol": "ZEN", "etf": false, "median_value": 6e9, "vol_annual": 0.5, "return_1y": -0.3, "worst_fall_1y": -0.4, "last_close": 1200.0, "momentum_12_1": null, "from_high_2y": -0.45, "reasons": []},
                {"symbol": "ABB", "etf": false, "median_value": 5e9, "vol_annual": 0.3, "return_1y": 0.2, "worst_fall_1y": -0.1, "last_close": 7540.0, "momentum_12_1": null, "from_high_2y": -0.10, "reasons": []}
            ],
            "leans": {"HDFCBANK": {"action": "wait"}, "ICICIBANK": {"action": "avoid"},
                      "BSE": {"action": "buy_now"}, "ABB": {"action": "buy_now"}}
        }))
        .unwrap()
    }

    /// 0.35: each sort orders the rows on screen as the server would (missing last, ties by value).
    #[test]
    fn the_rows_on_screen_sort_as_the_server_does() {
        let u = mixed();
        let order = |asc: bool, key: &dyn Fn(&api::Listing) -> SortKey| {
            let mut rows: Vec<&api::Listing> = u.items.iter().collect();
            order_rows(&mut rows, asc, key);
            rows.iter()
                .map(|l| l.symbol.as_str())
                .collect::<Vec<_>>()
                .join(",")
        };
        let lean = |l: &api::Listing| {
            SortKey::Num(lean_rank(u.leans.get(&l.symbol).and_then(|r| r.action)))
        };
        // Buy now first (ties by value: BSE trades more than ABB), then Wait, Avoid, no lean.
        assert_eq!(order(false, &lean), "BSE,ABB,HDFCBANK,ICICIBANK,ZEN");
        // Reversed: Avoid first; the row with no lean stays last.
        assert_eq!(order(true, &lean), "ICICIBANK,HDFCBANK,BSE,ABB,ZEN");
        let high = |l: &api::Listing| SortKey::Num(l.from_high_2y);
        assert_eq!(order(true, &high), "ZEN,ICICIBANK,ABB,HDFCBANK,BSE");
        let name = |l: &api::Listing| SortKey::Text(u.names[&l.symbol].to_lowercase());
        assert_eq!(order(true, &name), "ABB,BSE,HDFCBANK,ICICIBANK,ZEN");
        assert_eq!(reversed_words("sort-lean"), Some("Don't buy now first"));
        assert_eq!(reversed_words("sort-value"), Some("Least traded"));
    }

    /// 0.35: a sort click reorders the rows at once, before the server answers; the words say the
    /// direction; a failed answer says only these rows are sorted.
    #[gpui_kit::test]
    async fn a_sort_click_reorders_the_rows_at_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1400.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ExploreView::new(window, cx))
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            // The click also asks the server (or a copy on disk): put the unsorted list back
            // after it, as the screen has before the answer comes.
            let before_answer = |cx: &mut App| {
                view.update(cx, |v, cx| {
                    v.data = Some(Ok(mixed()));
                    cx.notify();
                })
            };
            before_answer(cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).visible_symbols()[0], "HDFCBANK.NS");
            window.click("by-sort-lean", cx);
            before_answer(cx);
            window.render_frame(cx);
            assert_eq!(
                view.read(cx).visible_symbols(),
                ["BSE.NS", "ABB.NS", "HDFCBANK.NS", "ICICIBANK.NS", "ZEN.NS"]
            );
            assert!(window.find("by-sort-lean").visible());
            // Reverse: the words change, and Avoid comes first.
            window.click("sort-dir", cx);
            before_answer(cx);
            window.render_frame(cx);
            assert!(view.read(cx).reversed());
            assert_eq!(view.read(cx).visible_symbols()[0], "ICICIBANK.NS");
            // Most traded, Name and Price sort on screen too.
            window.click("by-sort-name", cx);
            before_answer(cx);
            window.render_frame(cx);
            assert!(
                !view.read(cx).reversed(),
                "a new sort starts in its natural order"
            );
            assert_eq!(view.read(cx).visible_symbols()[0], "ABB.NS");
            window.click("by-sort-price", cx);
            before_answer(cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).visible_symbols()[0], "ABB.NS");
            assert_eq!(view.read(cx).visible_symbols()[1], "BSE.NS");
            // The server's answer failed: the note says only these rows are sorted.
            view.update(cx, |v, cx| {
                v.sort_failed = true;
                cx.notify();
            });
            window.render_frame(cx);
            assert!(window.find("sort-failed").visible());
        })
        .unwrap();
    }

    #[gpui_kit::test]
    async fn pages_of_fifty_sort_by_a_column_and_ask_live_prices_for_the_page(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1300.), px(800.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| ExploreView::new(window, cx))
            })
            .expect("window")
        });
        let items: Vec<serde_json::Value> = (0..120)
            .map(|i| {
                serde_json::json!({
                    "symbol": format!("S{i}"), "etf": false, "median_value": 1e8, "vol_annual": 0.2,
                    "return_1y": 0.1, "return_1m": i as f64 / 1000.0, "worst_fall_1y": -0.1,
                    "last_close": 100.0, "momentum_12_1": null, "reasons": []
                })
            })
            .collect();
        // A sort click also reloads the list (from the server, or a copy on disk), so the steps
        // below put this list back after each click: the test sees only its own rows.
        let fresh = move || -> api::Universe {
            serde_json::from_value(serde_json::json!({
                "markets": [], "suffix": ".NS", "currency": "INR", "names": {}, "as_of": "2026-11-27",
                "days_of_history": 500, "n_listings": 120, "n_consider": 120, "n_avoid": 0, "items": items,
            }))
            .unwrap()
        };
        let u = fresh();
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.data = Some(Ok(u));
                cx.notify();
            });
            window.render_frame(cx);
            let syms = view.read(cx).visible_symbols();
            assert_eq!(syms.len(), 50);
            assert_eq!(syms[0], "S0.NS");
            window.click("page-next", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).visible_symbols()[0], "S50.NS");
            // Sorting by 1 month puts the best month first and goes back to page 1.
            window.click("sort-1m", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).page, 0);
            assert_eq!(view.read(cx).visible_symbols()[0], "S119.NS");
            // Today's change sorts by the live tick where there is one.
            view.update(cx, |v, _| {
                v.live.insert(
                    "S3.NS".into(),
                    api::Tick {
                        price: 101.0,
                        change_pct: 9.0,
                        at: "2026-11-30T09:00:00Z".into(),
                    },
                );
            });
            window.click("sort-1d", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).visible_symbols()[0], "S3.NS");
            let reset = |cx: &mut App| {
                view.update(cx, |v, cx| {
                    v.data = Some(Ok(fresh()));
                    cx.notify();
                })
            };
            // 0.33: the same header again reverses (S3, today's best, is no longer first) ...
            window.click("sort-1d", cx);
            reset(cx);
            window.render_frame(cx);
            assert!(view.read(cx).ascending());
            assert_ne!(view.read(cx).visible_symbols()[0], "S3.NS");
            // ... and a third time clears it.
            window.click("sort-1d", cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).sort, None);
            // The Sort by control sorts too, and its arrow flips the direction.
            window.click("by-sort-1m", cx);
            reset(cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).sort, Some("sort-1m"));
            assert_eq!(view.read(cx).visible_symbols()[0], "S119.NS");
            window.click("sort-dir", cx);
            reset(cx);
            window.render_frame(cx);
            assert_eq!(view.read(cx).visible_symbols()[0], "S0.NS");
            // Names sort A-Z by default; the header is clickable.
            window.click("sort-name", cx);
            window.render_frame(cx);
            assert!(view.read(cx).ascending());
        })
        .unwrap();
    }
}

/// What a row is sorted by: a number (missing ones last, either way) or a name.
#[derive(Debug, Clone, PartialEq)]
enum SortKey {
    Num(Option<f64>),
    Text(String),
}

/// The lean's order for "Buy now first", as the server's (`exchange::sort_rows`).
fn lean_rank(a: Option<gm_domain::analysis::lean::Action>) -> Option<f64> {
    use gm_domain::analysis::lean::Action;
    a.map(|a| match a {
        Action::BuyNow => 3.0,
        Action::Wait => 2.0,
        Action::Avoid => 1.0,
    })
}

/// Orders rows as the server does (`exchange::sort_rows`): by the key, highest first unless
/// `asc`, missing values last either way, ties by value traded (most first).
fn order_rows(rows: &mut [&api::Listing], asc: bool, key: impl Fn(&api::Listing) -> SortKey) {
    use std::cmp::Ordering;
    rows.sort_by(|a, b| {
        let primary = match (key(a), key(b)) {
            (SortKey::Text(x), SortKey::Text(y)) => x.cmp(&y),
            (SortKey::Num(Some(x)), SortKey::Num(Some(y))) => x.total_cmp(&y),
            (SortKey::Num(Some(_)), SortKey::Num(None)) => return Ordering::Less,
            (SortKey::Num(None), SortKey::Num(Some(_))) => return Ordering::Greater,
            _ => Ordering::Equal,
        };
        let primary = if asc { primary } else { primary.reverse() };
        primary.then(b.median_value.total_cmp(&a.median_value))
    });
}

/// A sort's words when it runs the other way (0.35).
fn reversed_words(id: &str) -> Option<&'static str> {
    Some(match id {
        "sort-lean" => "Don't buy now first",
        "sort-1d" => "Today, lowest first",
        "sort-1w" => "Past week, lowest first",
        "sort-1m" => "Past month, lowest first",
        "sort-1y" => "Past year, lowest first",
        "sort-value" => "Least traded",
        "sort-from_high" => "Nearest its high",
        "sort-vol" => "Calmest first",
        "sort-name" => "Name, Z to A",
        "sort-price" => "Price, lowest first",
        _ => return None,
    })
}

/// A period's return to the file's close, carried on to now by today's live move.
fn with_today(r: f64, today: f64) -> f64 {
    (1.0 + r) * (1.0 + today) - 1.0
}

/// Is a tick from a session after the file's day ("2026-12-04")? ISO dates compare as text.
fn after_file(tick_at: &str, file_day: Option<&str>) -> bool {
    file_day.is_some_and(|d| tick_at.get(..10).is_some_and(|t| t > d))
}

#[cfg(test)]
mod live_period_tests {
    use super::*;

    #[test]
    fn a_live_move_after_the_files_day_is_added_once() {
        // Down 2.42% over 3 days to yesterday's close, down 1.08% today: −3.47% to now.
        let r = with_today(-0.0242, -0.0108);
        assert!((r - (-0.034_74)).abs() < 1e-4, "{r}");
        assert!(after_file("2026-12-03T09:26:00Z", Some("2026-12-02")));
        // The file already holds today's close: nothing is added twice.
        assert!(!after_file("2026-12-03T10:00:00Z", Some("2026-12-03")));
        assert!(!after_file("2026-12-03T10:00:00Z", None));
    }
}
