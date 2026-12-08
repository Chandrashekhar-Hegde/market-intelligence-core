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
    /// The penny card's study, shown on a click (0.26).
    penny_maths: bool,
    kind: &'static str,
    search: Entity<InputState>,
    data: Option<Result<api::Universe, String>>,
    funds: Option<Result<api::Funds, String>>,
    /// A new list is on its way: the old one stays on screen, dimmed, so the page doesn't jump.
    loading: bool,
    /// Which page of `PAGE` rows is shown, and the column the rows are sorted by.
    page: usize,
    sort: Option<&'static str>,
    /// The latest trade per symbol shown (symbol with its exchange suffix).
    live: std::collections::HashMap<String, api::Tick>,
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
            penny_maths: false,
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
            live: std::collections::HashMap::new(),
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

    /// The listings in the chosen order: by the clicked column, highest first.
    fn sorted<'a>(&self, u: &'a api::Universe) -> Vec<&'a api::Listing> {
        let mut rows: Vec<&api::Listing> = u.items.iter().collect();
        let key = |l: &api::Listing| {
            let tick = self.live.get(&format!("{}{}", l.symbol, u.suffix));
            // The same base as the columns on screen (#247).
            let live_move = tick
                .filter(|t| after_file(&t.at, u.as_of.as_deref()))
                .map_or(0.0, |t| t.change_pct / 100.0);
            match self.sort {
                Some("sort-1d") => tick.map_or(l.return_1d, |t| t.change_pct / 100.0),
                Some("sort-3d") => with_today(l.return_3d, live_move),
                Some("sort-1w") => with_today(l.return_1w, live_move),
                Some("sort-1m") => with_today(l.return_1m, live_move),
                Some("sort-1y") => with_today(l.return_1y, live_move),
                Some("sort-vol") => l.vol_annual,
                _ => 0.0,
            }
        };
        if self.sort.is_some() {
            rows.sort_by(|a, b| key(b).total_cmp(&key(a)));
        }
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
        if let Some((u, _)) = api::from_disk(|| api::universe(&market, view, kind, &q, sort)) {
            self.data = Some(Ok(u));
        }
        self.loading = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let data = api::universe(&market, view, kind, &q, sort).await;
            this.update(cx, |v, cx| {
                if let Ok(u) = &data
                    && !u.markets.is_empty()
                {
                    v.markets = u.markets.clone();
                }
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

    fn choose_market(&mut self, code: String, cx: &mut Context<Self>) {
        self.market = code;
        if !self.india() {
            // Funds, ETFs and the momentum lean are India's (the lean was tested on NSE only).
            self.kind = "all";
            if matches!(self.view, "momentum" | "five_star" | "buy_now" | "penny") {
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
                "Pick an exchange. For India's NSE every stock and ETF is here (from NSE's own daily files); elsewhere, the main index's members. Each Indian row says what to do now, from one rule tested on 1,185 NSE shares; open a row for how much to buy, where to sell if it falls, and its odds. Shares that are costly to sell, too new to judge or swing too much are moved to Avoid.",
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
                    .when(india, |r| {
                        r.child(self.tab("v-buy-now", "Buy now", Some("buy_now"), None, cx))
                            .child(self.tab("v-momentum", "Rose most in a year", Some("momentum"), None, cx))
                            .child(self.tab("v-five-star", "5-Star watch", Some("five_star"), None, cx))
                            .child(self.tab("v-penny", "Penny shares", Some("penny"), None, cx))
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
            // The penny view has its own card in place of the key (0.25).
            .when(!self.kind.starts_with("fund-") && self.view != "penny", |h| {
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
                let summary = format!(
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
                );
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
                    div()
                        .id(id)
                        .test_support()
                        .w(w)
                        .text_right()
                        .cursor_pointer()
                        .when(on, |d| d.font_weight(FontWeight::BOLD))
                        .child(if on {
                            format!("{label} ↓")
                        } else {
                            label.to_string()
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sort = if this.sort == Some(id) {
                                None
                            } else {
                                Some(id)
                            };
                            // Sorted at once on screen, then over the whole list by the server.
                            this.load(cx);
                            cx.notify();
                        }))
                };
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
                let intro = v_flex()
                    .mt_3()
                    .children(
                        u.note
                            .clone()
                            .map(|n| div().w_full().mb_2().text_sm().child(n)),
                    )
                    .children(u.penny.as_ref().filter(|_| self.view == "penny").map(|p| {
                        crate::ui::card(cx)
                            .mb_2()
                            .children(penny_answer(p).into_iter().enumerate().map(|(k, l)| {
                                div().text_sm().when(k == 0, |d| d.font_weight(FontWeight::BOLD)).child(l)
                            }))
                            .child(
                                Button::new("penny-maths")
                                    .label(if self.penny_maths { "Hide how this is worked out" } else { "How this is worked out" })
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.penny_maths = !this.penny_maths;
                                        cx.notify();
                                    })),
                            )
                            .when(self.penny_maths, |d| {
                                d.children(penny_lines(p).into_iter().map(|l| div().text_sm().text_color(muted).child(l)))
                            })
                    }))
                    .children((self.view == "consider").then(|| {
                        div().w_full().mb_1().text_sm().child(safety_line())
                    }))
                    .children((self.view == "avoid" && !u.avoid_reasons.is_empty()).then(|| {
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
                        div()
                            .id("explore-live")
                            .test_support()
                            .h(crate::tokens::STATUS_2_H)
                            .text_sm()
                            .text_color(muted)
                            .child(match &newest {
                                Some(at) => match delay {
                                    // A delayed exchange is never called live (#238).
                                    Some(m) => format!(
                                        "Prices for the rows shown, every 2 s, about {m} minutes behind the exchange (its feed is delayed; last trade {}). The % columns are how it already moved, not forecasts; click one to sort the whole list, highest first.",
                                        fmt::ist(at)
                                    ),
                                    None => format!(
                                        "Live prices for the rows shown, every 2 s (last trade {}). The % columns are how it already moved, not forecasts; click one to sort the whole list, highest first.",
                                        fmt::ist(at)
                                    ),
                                },
                                None => format!(
                                    "Prices are the last close (as of {}); live prices appear while the exchange trades. The % columns are how it already moved, not forecasts; click one to sort the whole list, highest first.",
                                    u.as_of.clone().unwrap_or_default()
                                ),
                            }),
                    )
                    .child(pager);
                let mut list = v_flex().child(
                    h_flex()
                        .w_full()
                        .mt_2()
                        .py_1()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(div().w(crate::tokens::COL_LABEL).child("Symbol"))
                        .child(
                            div()
                                .w(crate::tokens::COL_NUM_L)
                                .text_right()
                                .child("Price"),
                        )
                        .child(
                            div()
                                .w(crate::tokens::COL_ACTION)
                                .pl_4()
                                .child("What to do"),
                        )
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
                        .child(
                            div()
                                .w(crate::tokens::COL_NUM_L)
                                .text_right()
                                .child("Traded a day"),
                        )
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
                            .child(div().w(crate::tokens::COL_LABEL).font_weight(FontWeight::SEMIBOLD).child(format!("{}{}", l.symbol, if l.etf { " · ETF" } else { "" })))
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
                                ("penny", _) => penny_row(u.penny.as_ref(), &l.symbol),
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
/// What each action means, with how it did across NSE (`guide::LEAN_STUDY`).
fn what_to_do_key(india: bool, cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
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
            if india {
                ""
            } else {
                " Outside India the same rule is applied but these figures are NSE's: following the past year's trend in futures, currencies and share indices is the original finding of Moskowitz, Ooi and Pedersen (2012), not tested here."
            }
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

/// What the penny card says (0.25): today's small-cap cycle and what it meant, how to hold
/// penny shares, how often they went 10× or were wiped out, and why the list is ordered so.
/// The penny card's plain answer (0.26): should you buy, your chances, what to do. The study
/// behind it is `penny_lines`, shown on a click.
pub fn penny_answer(p: &serde_json::Value) -> Vec<String> {
    let f = |v: &serde_json::Value| v.as_f64().unwrap_or(f64::NAN);
    let pc = |v: &serde_json::Value| format!("{:.0}%", f(v) * 100.0);
    let b = &p["study"]["baskets_of_20"];
    let lakh = |m: f64| format!("₹{}", fmt::count((m * 100.0).round() as usize * 1000));
    let n = p["rule"]["basket"].as_u64().unwrap_or(20);
    let years = p["rule"]["hold_years"].as_u64().unwrap_or(3);
    let Some(c) = p["cycle"].as_object() else {
        return vec!["Buy penny shares now? Still checking the small-cap cycle.".to_string()];
    };
    let (head, odds) = if c["window_open"] == true {
        let a = &b["2016_19_rule_after_fall"];
        (
            format!(
                "Buy penny shares now? Yes, as a basket: {n} from the safer list, equal money each, held {years} years."
            ),
            format!(
                "Your chances: baskets like this, bought when small caps had fallen this far, lost money {} of the time and doubled {} of the time. ₹1 lakh typically became {}.",
                pc(&a["lost_money"]),
                pc(&a["doubled"]),
                lakh(f(&a["median"]))
            ),
        )
    } else {
        let a = &b["2016_19_rule"];
        let w = &b["2016_19_rule_after_fall"];
        (
            format!(
                "Buy penny shares now? Wait. Small caps are only {:.0}% under their 2-year high; penny shares pay off when they have fallen 30% or more.",
                -f(&c["fall_from_high"]) * 100.0
            ),
            format!(
                "Your chances if you buy {n} now: at times like this, baskets lost money {} of the time and doubled {} of the time; ₹1 lakh typically became {} after {years} years. Bought after a fall instead: lost money {}, doubled {}, typically {}.",
                pc(&a["lost_money"]),
                pc(&a["doubled"]),
                lakh(f(&a["median"])),
                pc(&w["lost_money"]),
                pc(&w["doubled"]),
                lakh(f(&w["median"]))
            ),
        )
    };
    let one = &p["study"]["bands"][0]["all"];
    vec![
        head,
        odds,
        format!(
            "One penny share alone is a lottery ticket: {} of those under ₹10 reached 10 times the price within 3 years, and {} were wiped out. Only money you could see halve.",
            pc(&one["peak_10x_3y"]),
            pc(&one["lost_80pc_or_stopped"])
        ),
    ]
}

pub fn penny_lines(p: &serde_json::Value) -> Vec<String> {
    let f = |v: &serde_json::Value| v.as_f64().unwrap_or(f64::NAN);
    let pc = |v: &serde_json::Value| format!("{:.0}%", f(v) * 100.0);
    let x = |v: &serde_json::Value| format!("{:.2}×", f(v));
    let s = &p["study"];
    let b = &s["baskets_of_20"];
    let mut out = Vec::new();
    out.push(match p["cycle"].as_object() {
        Some(c) if c["window_open"] == true => format!(
            "The window is open: small caps (NIFTY Smallcap 100) are {:.0}% under their 2-year high. Baskets of 20 safer penny shares bought at such times ended at a median {} (2016–19) and {} (2020–23) after 3 years.",
            -f(&c["fall_from_high"]) * 100.0,
            x(&b["2016_19_rule_after_fall"]["median"]),
            x(&b["2020_23_rule_after_fall"]["median"]),
        ),
        Some(c) => format!(
            "Wait: small caps (NIFTY Smallcap 100) are only {:.0}% under their 2-year high. Penny baskets did best bought after a fall of 30% or more; bought at other times in 2016–19, half the baskets of 20 lost money (median {}).",
            -f(&c["fall_from_high"]) * 100.0,
            x(&b["2016_19_rule"]["median"]),
        ),
        None => format!(
            "The small-cap cycle is still loading ({} of about 500 days of NSE's index file read).",
            p["cycle_days"].as_u64().unwrap_or(0)
        ),
    });
    out.push(format!(
        "How to hold them: if at all, a basket of {} from the safer list, equal money each, held about {} years, with only money you could see halve. One penny share is a lottery ticket.",
        p["rule"]["basket"].as_u64().unwrap_or(20),
        p["rule"]["hold_years"].as_u64().unwrap_or(3),
    ));
    let under10 = s["bands"]
        .as_array()
        .and_then(|v| v.first())
        .map(|v| &v["all"]);
    if let Some(u) = under10 {
        out.push(format!(
            "How often: of shares under ₹10 bought on NSE since 2016, {} touched 10 times the price within 3 years and {} ended there; {} lost 80% or more or stopped trading.",
            pc(&u["peak_10x_3y"]),
            pc(&u["end_10x_3y"]),
            pc(&u["lost_80pc_or_stopped"]),
        ));
    }
    let r = &s["safer_rule"];
    out.push(format!(
        "The safer list ({} of these): price ₹5.20 or more, swings under 62% a year, not 78% or more under its 2-year high, and no warning today. Fixed on 2016–19, then checked on 2020–23: {} wiped out instead of {} for every penny share, median {} instead of {}.",
        p["safer"].as_u64().unwrap_or(0),
        pc(&r["2020_23"]["lost_80pc_or_stopped"]),
        pc(&s["score_test"]["all_penny"]["lost_80pc_or_stopped"]),
        x(&r["2020_23"]["end_median"]),
        x(&s["score_test"]["all_penny"]["end_median"]),
    ));
    out.push(format!(
        "Not tried here: picking the next 10× share. A score built from what the 2016–19 multibaggers looked like (cheapest, most fallen, least traded) picked worse in 2020–23: {} touched 10× against {} for every penny share, and {} were wiped out. Industry isn't in NSE's daily files, so it isn't used.",
        pc(&s["score_test"]["top_20_by_score"]["peak_10x_3y"]),
        pc(&s["score_test"]["all_penny"]["peak_10x_3y"]),
        pc(&s["score_test"]["top_20_by_score"]["lost_80pc_or_stopped"]),
    ));
    out
}

/// A penny row's line: on the safer list, or why not.
pub fn penny_row(p: Option<&serde_json::Value>, symbol: &str) -> String {
    let c = p.map(|p| &p["checks"][symbol]);
    match c {
        Some(c) if c["safer"] == true => format!(
            "Safer list · {:.0}% under its 2-year high",
            -c["fall_from_high"].as_f64().unwrap_or(0.0) * 100.0
        ),
        Some(c) => format!(
            "Not on the safer list: {}",
            c["why_not"].as_str().unwrap_or("")
        ),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn the_penny_card_says_when_how_and_how_often() {
        let p = serde_json::json!({
            "safer": 58, "cycle_days": 500,
            "cycle": {"level": 15000.0, "fall_from_high": -0.34, "over_average": 0.9, "window_open": true},
            "rule": {"basket": 20, "hold_years": 3},
            "checks": {"ABC": {"safer": true, "fall_from_high": -0.33, "why_not": null},
                       "XYZ": {"safer": false, "fall_from_high": -0.9, "why_not": "78% or more under its 2-year high"}},
            "study": {
                "bands": [{"all": {"peak_10x_3y": 0.04, "end_10x_3y": 0.017, "lost_80pc_or_stopped": 0.373}}],
                "safer_rule": {"2020_23": {"lost_80pc_or_stopped": 0.138, "end_median": 2.01}},
                "baskets_of_20": {"2016_19_rule_after_fall": {"median": 1.80}, "2020_23_rule_after_fall": {"median": 4.14}, "2016_19_rule": {"median": 0.86}},
                "score_test": {"all_penny": {"lost_80pc_or_stopped": 0.224, "end_median": 1.80, "peak_10x_3y": 0.038},
                               "top_20_by_score": {"peak_10x_3y": 0.022, "lost_80pc_or_stopped": 0.387}},
            },
        });
        let l = penny_lines(&p);
        assert!(
            l[0].starts_with("The window is open: small caps (NIFTY Smallcap 100) are 34% under"),
            "{}",
            l[0]
        );
        assert!(
            l[0].contains("median 1.80× (2016–19) and 4.14× (2020–23)"),
            "{}",
            l[0]
        );
        assert!(l[1].starts_with("How to hold them: if at all, a basket of 20"));
        assert!(
            l[2].contains("4% touched 10 times the price") && l[2].contains("37% lost 80%"),
            "{}",
            l[2]
        );
        assert!(l[3].contains("14% wiped out instead of 22%"), "{}", l[3]);
        assert!(l[4].contains("2% touched 10× against 4%"), "{}", l[4]);
        assert!(penny_row(Some(&p), "ABC").starts_with("Safer list · 33% under"));
        assert_eq!(
            penny_row(Some(&p), "XYZ"),
            "Not on the safer list: 78% or more under its 2-year high"
        );
        // Shut window.
        let mut shut = p.clone();
        shut["cycle"]["window_open"] = serde_json::json!(false);
        shut["cycle"]["fall_from_high"] = serde_json::json!(-0.08);
        assert!(
            penny_lines(&shut)[0].starts_with("Wait: small caps (NIFTY Smallcap 100) are only 8%")
        );
        // The plain answer: should you buy, your chances.
        let b = &mut shut["study"]["baskets_of_20"];
        b["2016_19_rule"] =
            serde_json::json!({"median": 0.86, "lost_money": 0.553, "doubled": 0.128});
        b["2016_19_rule_after_fall"] =
            serde_json::json!({"median": 1.80, "lost_money": 0.001, "doubled": 0.375});
        let a = penny_answer(&shut);
        assert_eq!(
            a[0],
            "Buy penny shares now? Wait. Small caps are only 8% under their 2-year high; penny shares pay off when they have fallen 30% or more."
        );
        assert!(a[1].contains("lost money 55% of the time and doubled 13% of the time; ₹1 lakh typically became ₹86,000"), "{}", a[1]);
        assert!(
            a[1].contains("lost money 0%, doubled 38%, typically ₹1,80,000"),
            "{}",
            a[1]
        );
        assert!(
            a[2].contains("4% of those under ₹10 reached 10 times")
                && a[2].contains("37% were wiped out"),
            "{}",
            a[2]
        );
        let mut open = shut.clone();
        open["cycle"]["window_open"] = serde_json::json!(true);
        assert!(penny_answer(&open)[0].starts_with("Buy penny shares now? Yes, as a basket: 20"));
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
        let u: api::Universe = serde_json::from_value(serde_json::json!({
            "markets": [], "suffix": ".NS", "currency": "INR", "names": {}, "as_of": "2026-11-27",
            "days_of_history": 500, "n_listings": 120, "n_consider": 120, "n_avoid": 0, "items": items,
        }))
        .unwrap();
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
        })
        .unwrap();
    }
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
