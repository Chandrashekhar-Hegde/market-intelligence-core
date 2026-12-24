//! Today: every instrument in the list with one action and one line.

use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
};

use gm_domain::analysis::{lean::Action as LeanAction, plain::Action};

use crate::{api, fmt};

pub struct Open(pub String);

pub struct TodayView {
    items: Option<Result<Vec<api::TodayItem>, String>>,
    brief: Option<Result<api::Brief, String>>,
    /// The whole brief, or its first lines.
    brief_open: bool,
    /// Set while the screen shows the last copy from disk: its time.
    stale: Option<String>,
    _tasks: [Task<()>; 2],
    _reload: Option<Task<()>>,
    _brief_reload: Option<Task<()>>,
    _poll: Task<()>,
    /// "Buy today" from the whole NSE (0.26).
    suggest: Option<serde_json::Value>,
    _suggest: Option<Task<()>>,
    /// The lean's live record (0.32).
    record: Option<serde_json::Value>,
}

/// The rows' prices are refreshed from the live stream this often (as on Explore).
const LIVE_POLL: std::time::Duration = std::time::Duration::from_secs(2);
/// The whole list (calls, chances, headlines) is fetched again every this many polls (5 minutes).
const RELOAD_POLLS: usize = 150;
/// The brief is fetched again every this many polls (1 minute; the server rebuilds it every 2).
const BRIEF_POLLS: usize = 30;
/// Lines per brief section before "Read the full brief".
const BRIEF_LINES: usize = 3;
/// `/live` answers at most this many symbols per request.
const LIVE_BATCH: usize = 50;

impl EventEmitter<Open> for TodayView {}

impl TodayView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // The last copy at once; the fresh one replaces it when it arrives (an error keeps it).
        let cached_items = api::from_disk(api::today);
        let cached_brief = api::from_disk(api::brief);
        let stale = cached_items.as_ref().map(|(_, at)| at.clone());
        let task = Self::fetch_list(cx);
        let brief = Self::fetch_brief(cx);
        Self {
            items: cached_items.map(|(i, _)| Ok(i)),
            brief: cached_brief.map(|(b, _)| Ok(b)),
            brief_open: false,
            stale,
            _tasks: [task, brief],
            _reload: None,
            _brief_reload: None,
            suggest: None,
            record: None,
            _suggest: Some(Self::fetch_suggest(cx)),
            _poll: cx.spawn(async move |this, cx| {
                let mut polls = 0usize;
                loop {
                    cx.background_executor().timer(LIVE_POLL).await;
                    polls += 1;
                    let Ok(symbols) = this.update(cx, |v, cx| {
                        if polls.is_multiple_of(RELOAD_POLLS) {
                            v._reload = Some(Self::fetch_list(cx));
                        }
                        if polls.is_multiple_of(BRIEF_POLLS) {
                            v._brief_reload = Some(Self::fetch_brief(cx));
                            v._suggest = Some(Self::fetch_suggest(cx));
                        }
                        v.symbols()
                    }) else {
                        break;
                    };
                    for batch in symbols.chunks(LIVE_BATCH) {
                        if let Ok(ticks) = api::live(batch).await
                            && !ticks.is_empty()
                        {
                            let _ = this.update(cx, |v, cx| {
                                v.apply(&ticks);
                                cx.notify();
                            });
                        }
                    }
                }
            }),
        }
    }

    /// "Buy today"; a failed fetch keeps the last one.
    fn fetch_suggest(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            if let Ok(v) = api::suggest().await {
                this.update(cx, |t, cx| {
                    t.suggest = Some(v);
                    cx.notify();
                })
                .ok();
            }
        })
    }

    /// "Buy today": the NSE's rising-and-calm shares with nothing wrong in the company, each with
    /// its reasons from four sides and its exits (0.26).
    fn buy_today_card(&self, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        let v = self.suggest.as_ref()?;
        let rows = v["buy"].as_array().filter(|r| !r.is_empty())?;
        let t = cx.theme();
        let (muted, hover) = (t.muted_foreground, t.list_hover);
        let held: Vec<String> = v["held_back"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| {
                format!(
                    "{} ({})",
                    r["name"].as_str().unwrap_or(""),
                    r["sides"][3]["text"].as_str().unwrap_or("")
                )
            })
            .collect();
        Some(
            crate::ui::card(cx)
                .mt_4()
                // The subtitle on its own line: beside the title it ran off the card (0.30 UI walk).
                .child(div().text_lg().font_weight(FontWeight::BOLD).child("Buy today"))
                .child(div().text_xs().text_color(muted).child("A basket: split the money equally across them. A lean, not a proven edge."))
                .child(div().text_sm().text_color(muted).child(v["market"]["text"].as_str().unwrap_or("").to_string()))
                .children(rows.iter().enumerate().map(|(k, r)| {
                    let (title, sides, exit) = buy_lines(r);
                    let symbol = format!("{}.NS", r["symbol"].as_str().unwrap_or(""));
                    v_flex()
                        .id(SharedString::from(format!("buy-{k}")))
                        .py_1()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone()))))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_sm().child(sides))
                        .child(div().text_sm().text_color(muted).child(exit))
                }))
                .when(!held.is_empty(), |d| {
                    d.child(div().text_sm().text_color(muted).child(format!("Held back for a red flag in the company: {}.", held.join(", "))))
                })
                .child(div().text_xs().text_color(muted).child(
                    "Why a basket: on NSE since 2016, shares like these beat the average share by 0.84% a month together, but one alone is close to a coin toss (it rose after costs in 51% of months, any share 49%). How: every liquid NSE share rising and calm, ranked by the year's rise; each company read for red flags. Click one for its reasons.",
                )),
        )
    }

    /// Fetches the list; the rows on screen stay until it arrives (an error keeps them).
    fn fetch_list(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let items = api::today_full().await;
            this.update(cx, |v, cx| {
                match items {
                    Ok((items, record)) => {
                        v.items = Some(Ok(items));
                        v.record = Some(record);
                        v.stale = None;
                    }
                    Err(e) if v.items.is_some() => {
                        v.stale = Some(format!(
                            "{} (couldn't refresh: {e})",
                            v.stale.clone().unwrap_or_default()
                        ))
                    }
                    Err(e) => v.items = Some(Err(e)),
                }
                cx.notify();
            })
            .ok();
        })
    }

    /// The symbols in the list that loaded.
    fn symbols(&self) -> Vec<String> {
        match &self.items {
            Some(Ok(items)) => items
                .iter()
                .filter(|i| i.error.is_none())
                .map(|i| i.symbol.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Live trades move each row's price and day change; the calls stay as they are.
    fn apply(&mut self, ticks: &std::collections::HashMap<String, api::Tick>) {
        if let Some(Ok(items)) = &mut self.items {
            apply_ticks(items, ticks);
        }
    }
}

fn apply_ticks(items: &mut [api::TodayItem], ticks: &std::collections::HashMap<String, api::Tick>) {
    for item in items {
        if let Some(t) = ticks.get(&item.symbol) {
            item.last_price = Some(t.price);
            item.change_pct = Some(t.change_pct);
        }
    }
}

impl TodayView {
    /// The brief, kept on an error so a failed refresh never blanks it.
    fn fetch_brief(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let brief = api::brief().await;
            this.update(cx, |v, cx| {
                if brief.is_ok() || v.brief.is_none() {
                    v.brief = Some(brief);
                }
                cx.notify();
            })
            .ok();
        })
    }

    /// Every share on the list to sell now if you own it, from the live prices (0.24, #314).
    fn sell_now_card(&self, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        let Some(Ok(items)) = &self.items else {
            return None;
        };
        let mut rows: Vec<(String, (bool, String))> = items
            .iter()
            .filter_map(|i| {
                let line = crate::ui::sell_now_line(&crate::ui::Held::of(i))?;
                Some((
                    fmt::title_case(&i.name.clone().unwrap_or_else(|| i.symbol.clone())),
                    line,
                ))
            })
            .collect();
        // Urgent first.
        rows.sort_by_key(|r| !r.1.0);
        let urgent = rows.iter().any(|r| r.1.0);
        if rows.is_empty() {
            return None;
        }
        let danger = cx.theme().danger;
        Some(
            crate::ui::card(cx)
                .mt_4()
                .border_color(danger)
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(crate::ui::sell_badge(urgent, cx))
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
                            "{} to sell now if you own {}",
                            rows.len(),
                            if rows.len() == 1 { "it" } else { "them" }
                        ))),
                )
                .children(rows.into_iter().map(|(name, (_, line))| {
                    v_flex()
                        .child(div().font_weight(FontWeight::BOLD).child(name))
                        .child(div().text_sm().child(line))
                })),
        )
    }

    fn brief_card(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let t = cx.theme();
        let (muted, blue) = (t.muted_foreground, crate::tokens::ink(t.blue, cx));
        let card = crate::ui::card(cx).mt_4().gap_2();
        let b = match &self.brief {
            None => return card.child(div().text_color(muted).child("Writing the brief…")),
            Some(Err(e)) => {
                return card.child(
                    div()
                        .text_color(muted)
                        .child(SharedString::from(format!("No brief: {e}"))),
                );
            }
            Some(Ok(b)) => b,
        };
        let now = fmt::now();
        let when = b.as_of.map_or(String::new(), |at| {
            format!(
                "As of {} · updated {}",
                crate::news::ist(at),
                crate::news::ago(Some(now), Some(at))
            )
        });
        let by = if b.writer == "template" {
            "Lists from the app's numbers".to_string()
        } else {
            format!(
                "Lead worded by {}{}; lists from the app's numbers",
                b.writer,
                b.lead_at
                    .map_or(String::new(), |t| format!(" at {}", crate::news::ist(t)))
            )
        };
        let open = self.brief_open;
        let lines = if open { usize::MAX } else { BRIEF_LINES };
        // Sell / buy / watch: each name opens its screen; a story link where the news decided it.
        let list =
            |key: &'static str, title: &str, rows: &[api::BriefLine], fallback: &[String]| {
                let body = if rows.is_empty() {
                    v_flex().children(
                        fallback
                            .iter()
                            .map(|l| div().text_sm().text_color(muted).child(l.clone())),
                    )
                } else {
                    v_flex()
                        .gap_0p5()
                        .children(rows.iter().take(lines).enumerate().map(|(k, r)| {
                            let symbol = r.symbol.clone();
                            // Name on the left, the reason wrapping beside it, its story under.
                            h_flex()
                                .items_start()
                                .gap_2()
                                .text_sm()
                                .child(
                                    div()
                                        .id((key, k))
                                        .w(crate::tokens::COL_NAME)
                                        .flex_none()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(blue)
                                        .cursor_pointer()
                                        .child(r.name.clone())
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            if !symbol.is_empty() {
                                                cx.emit(Open(symbol.clone()))
                                            }
                                        })),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().child(r.line.clone()))
                                        .children(r.url.as_deref().filter(|u| !u.is_empty()).map(
                                            |u| {
                                                crate::ui::link(
                                                    (key, k + 1000),
                                                    "Read the story",
                                                    u,
                                                    cx,
                                                )
                                            },
                                        )),
                                )
                        }))
                };
                v_flex()
                    .mt_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title.to_string()),
                    )
                    .child(body)
            };
        // Sections by their title, not their place: the server added "Sell now" at the front in
        // 0.26 and every heading below it moved down one (found live, 14 Dec 2026).
        let section = |name: &str| b.sections.iter().find(|s| s.title.starts_with(name));
        let bullets = |name: &str| section(name).map(|s| s.bullets.clone()).unwrap_or_default();
        let title = |name: &str| section(name).map_or(name.to_string(), |s| s.title.clone());
        let events = v_flex()
            .mt_1()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title("What's moving now")),
            )
            .children(b.events.iter().take(lines).enumerate().map(|(k, e)| {
                v_flex()
                    .child(
                        crate::ui::link(
                            ("brief-event", k),
                            e.title.clone(),
                            e.url.as_deref().unwrap_or(""),
                            cx,
                        )
                        .text_sm(),
                    )
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} · {}{}",
                        e.publisher,
                        crate::news::ago(Some(now), e.seen_at),
                        if e.moves.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", e.moves)
                        }
                    )))
            }))
            .children(
                bullets("What's moving now")
                    .into_iter()
                    .filter(|l| l.starts_with("Across NSE") || b.events.is_empty())
                    .map(|l| div().text_sm().text_color(muted).child(l)),
            );
        let mut card = card
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .flex_wrap()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("Brief"))
                    .child(div().text_sm().text_color(muted).child(when))
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(crate::tokens::badge(cx).0)
                            .text_color(crate::tokens::badge(cx).1)
                            .text_xs()
                            .child(by),
                    ),
            )
            .children(
                b.lead
                    .clone()
                    .map(|l| div().font_weight(FontWeight::SEMIBOLD).child(l)),
            )
            .children(
                b.note
                    .clone()
                    .map(|n| div().text_xs().text_color(muted).child(n)),
            )
            .child(list(
                "brief-sell-now",
                &title("Sell now"),
                &b.facts.sell_now,
                &bullets("Sell now"),
            ))
            .child(list(
                "brief-sell",
                &title("Sell or trim"),
                &b.facts.sell,
                &bullets("Sell or trim"),
            ))
            .child(list(
                "brief-buy",
                &title("Buy now"),
                &b.facts.buy,
                &bullets("Buy now"),
            ))
            .child(list(
                "brief-watch",
                &title("Watch"),
                &b.facts.watch,
                &bullets("Watch"),
            ))
            .child(events);
        if open {
            const SHOWN: [&str; 5] = [
                "Sell now",
                "Sell or trim",
                "Buy now",
                "Watch",
                "What's moving now",
            ];
            card = card.children(
                b.sections
                    .iter()
                    .filter(|s| !SHOWN.iter().any(|n| s.title.starts_with(n)))
                    .map(|s| {
                        v_flex()
                            .mt_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(s.title.clone()),
                            )
                            .children(
                                s.bullets
                                    .iter()
                                    .map(|b| div().text_sm().child(format!("• {b}"))),
                            )
                    }),
            );
        }
        card.child(
            div()
                .id("brief-more")
                .mt_1()
                .text_sm()
                .text_color(blue)
                .cursor_pointer()
                .child(if open {
                    "Show less"
                } else {
                    "Read the full brief"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.brief_open = !this.brief_open;
                    cx.notify();
                })),
        )
    }
}

/// The lean's live record in one line (0.32): recording, or each group's month against the
/// average NSE share beside the 2016–26 test.
pub fn record_line(v: &serde_json::Value) -> Option<String> {
    let since = v["since"].as_str()?;
    let days = v["days_scored"].as_u64().unwrap_or(0);
    if days == 0 {
        return Some(format!(
            "The lean's live record: every liquid NSE share's lean recorded daily since {since}; each day is scored a month (21 sessions) later."
        ));
    }
    let g = |k: &str| v["groups"][k]["against_average"].as_f64();
    let part = |k: &str, name: &str, test: f64| {
        g(k).map(|x| format!("{name} {:+.2}% (test {:+.2}%)", x * 100.0, test * 100.0))
    };
    let parts: Vec<String> = [
        part(
            "buy_now",
            "Buy now",
            v["test"]["buy_now"].as_f64().unwrap_or(0.0),
        ),
        part("avoid", "Avoid", v["test"]["avoid"].as_f64().unwrap_or(0.0)),
    ]
    .into_iter()
    .flatten()
    .collect();
    Some(format!(
        "The lean's live record since {since}, {days} days scored a month on, against the average NSE share: {}.",
        parts.join(", ")
    ))
}

impl Render for TodayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let header = v_flex()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Today"))
            .child(div().text_sm().text_color(muted).child(
                "What to sell if you own it, and what to buy today. Click any share for the whole trade.",
            ))
            .children(
                self.record
                    .as_ref()
                    .and_then(record_line)
                    .map(|l| div().text_sm().text_color(muted).child(l)),
            )
            .child(div().text_xs().text_color(muted).child(crate::live::NOT_ADVICE));
        let items = match &self.items {
            None => {
                return v_flex()
                    .child(header)
                    .child(div().mt_6().child("Scanning the list…"));
            }
            Some(Err(e)) => {
                return v_flex().child(header).child(
                    div()
                        .mt_6()
                        .text_color(cx.theme().danger)
                        .child(SharedString::from(e.clone())),
                );
            }
            Some(Ok(items)) => items.clone(),
        };
        if self.brief.is_some() {
            crate::ready(window, cx, "today");
        }
        let ok: Vec<&api::TodayItem> = items.iter().filter(|i| i.error.is_none()).collect();
        // Proven calls first, then the leans: buy now, wait, avoid.
        let group_of = |i: &api::TodayItem| match &i.lean {
            Some(l) if l.proven => 0,
            Some(l) => match l.action {
                LeanAction::BuyNow => 1,
                LeanAction::Wait => 2,
                LeanAction::Avoid => 3,
            },
            None => 4,
        };
        let titles = [
            "Proven calls",
            "Buy now, hold about a month: going up, calm, no bad news",
            "Wait: the signs disagree or it is swinging hard",
            "Don't buy now: going down",
            "No lean: outside India (the lean is tested on NSE; on the S&P 500 it had no edge) or too little history",
        ];
        let mut list = v_flex()
            .child(header)
            // What to sell now, what to buy today, then today's day trades: what to act on first.
            .children(self.sell_now_card(cx))
            .children(self.buy_today_card(cx))
            .child(self.brief_card(cx));
        for (k, title) in titles.iter().enumerate() {
            // Not sorted by each share's own record: on NSE, ranking by it did worse than chance.
            let rows: Vec<&api::TodayItem> =
                ok.iter().copied().filter(|i| group_of(i) == k).collect();
            if rows.is_empty() {
                continue;
            }
            list = list
                .child(
                    div()
                        .mt_6()
                        .mb_2()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("{title} ({})", rows.len())),
                )
                .child({
                    let mut grid = h_flex().flex_wrap().gap_3();
                    for item in rows {
                        grid = grid.child(holding_card(item, k, cx));
                    }
                    grid
                });
        }
        list
    }
}

/// One holding on Today: name, sparkline, price, its lean and the one line behind it.
fn holding_card(item: &api::TodayItem, k: usize, cx: &mut Context<TodayView>) -> impl IntoElement {
    let t = cx.theme();
    let (muted, hover) = (t.muted_foreground, t.list_hover);
    let symbol = item.symbol.clone();
    let price = item.last_price.map(fmt::price).unwrap_or_default();
    let change = item
        .change_pct
        .map(|c| fmt::pct(c / 100.0))
        .unwrap_or_default();
    let line = item
        .lean
        .as_ref()
        .map(|l| {
            if l.proven {
                l.headline.clone()
            } else if let Some(d) = l.driver.as_ref().filter(|_| l.news_driven) {
                format!("Changed by today's news: {}", d.words)
            } else {
                crate::decision::why(l)
            }
        })
        .or(item.headline.clone())
        .unwrap_or_default();
    // An answer kept from a failed refresh says how old it is (#241).
    let line = match item.analysed_at {
        Some(at) if fmt::now() - at > chrono::Duration::days(1) => {
            format!("As of {}: {line}", at.format("%-d %b"))
        }
        _ => line,
    };
    // 0.32: the card is the decision and its one reason. The share's own "days like today"
    // (it didn't predict on NSE) and today's close odds are on Instrument, a click away.
    crate::ui::card(cx)
        .id(SharedString::from(format!("card-{k}-{symbol}")))
        .w(crate::tokens::CARD_W)
        .gap_1()
        .hover(move |s| s.bg(hover))
        .cursor_pointer()
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone()))))
        .child(
            h_flex()
                .gap_2()
                .justify_between()
                .items_center()
                .child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(item.name.clone().unwrap_or_else(|| item.symbol.clone())),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_baseline()
                                .child(price)
                                .child(div().text_sm().text_color(muted).child(change))
                                .children(fmt::feed_delay(&item.symbol).map(|m| {
                                    div()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(format!("{m} min late"))
                                })),
                        ),
                )
                .child(crate::ui::sparkline(&item.spark, false, cx)),
        )
        .child(
            h_flex()
                .mt_1()
                .gap_2()
                .items_center()
                .children(item.lean.as_ref().map(|l| {
                    match crate::ui::sell_now_line(&crate::ui::Held::of(item)) {
                        Some((urgent, _)) => crate::ui::sell_badge(urgent, cx),
                        None => crate::ui::lean_badge(l.action, l.proven, cx),
                    }
                }))
                // Only selling some is about today; the 3-year answers are on Instrument.
                .children(
                    item.action
                        .filter(|a| *a == Action::Trim)
                        .map(|a| crate::action_chip(a, cx)),
                ),
        )
        .children(item.lean.as_ref().and_then(|l| {
            let words = crate::ui::sell_now_line(&crate::ui::Held::of(item))
                .map(|w| w.1)
                .or_else(|| {
                    Some(crate::ui::exit_line(
                        l.action,
                        l.exit.as_ref()?,
                        item.currency.as_deref().unwrap_or("INR"),
                    ))
                })?;
            Some(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(words),
            )
        }))
        .child(div().text_sm().text_color(muted).child(line))
}

/// One "Buy today" pick in three lines: who and how it has risen; its four sides; what to do.
pub fn buy_lines(r: &serde_json::Value) -> (String, String, String) {
    let title = format!(
        "{} ({}) · ₹{} · up {:.0}% over the year",
        fmt::title_case(r["name"].as_str().unwrap_or("")),
        r["symbol"].as_str().unwrap_or(""),
        fmt::price(r["price"].as_f64().unwrap_or(0.0)),
        r["momentum"].as_f64().unwrap_or(0.0) * 100.0
    );
    let mark = |d: i64| match d {
        1 => "↑",
        -1 => "↓",
        _ => "–",
    };
    let sides: Vec<String> = r["sides"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let side = s["side"].as_str().unwrap_or("");
            let text = s["text"].as_str().unwrap_or("");
            let short = match side {
                "Maths" => "rising and calm".to_string(),
                "Market" => s["direction"]
                    .as_i64()
                    .map_or("", |d| if d > 0 { "rising" } else { "falling" })
                    .to_string(),
                "News" if s["direction"].as_i64() == Some(0) => "nothing against it".to_string(),
                _ => text.to_string(),
            };
            format!(
                "{side} {} {short}",
                mark(s["direction"].as_i64().unwrap_or(0))
            )
        })
        .collect();
    let exit = &r["exit"];
    let exit = format!(
        "Buy near ₹{}; sell by {}, or sooner if it closes below ₹{}.",
        fmt::price(r["price"].as_f64().unwrap_or(0.0)),
        exit["sell_by"]
            .as_str()
            .and_then(|d| d.parse::<chrono::NaiveDate>().ok())
            .map_or("about a month".to_string(), |d| d
                .format("%-d %b")
                .to_string()),
        fmt::price(exit["stop"].as_f64().unwrap_or(0.0))
    );
    (title, sides.join(" · "), exit)
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_buy_today_pick_reads_in_three_lines() {
        let r = serde_json::json!({
            "symbol": "CUPID", "name": "Cupid Ltd", "price": 452.8, "momentum": 5.34,
            "exit": {"stop": 435.6, "sell_by": "2027-01-05"},
            "sides": [
                {"side": "Maths", "direction": 1, "text": "Rising and calm; ..."},
                {"side": "News", "direction": 0, "text": "No news against it today."},
                {"side": "Market", "direction": 1, "text": "NIFTY 50 is 8.0% above ..."},
                {"side": "Company", "direction": 1, "text": "profit +130% on a year"}],
        });
        let (title, sides, exit) = buy_lines(&r);
        assert_eq!(title, "Cupid Ltd (CUPID) · ₹452.80 · up 534% over the year");
        assert_eq!(
            sides,
            "Maths ↑ rising and calm · News – nothing against it · Market ↑ rising · Company ↑ profit +130% on a year"
        );
        assert_eq!(
            exit,
            "Buy near ₹452.80; sell by 5 Jan, or sooner if it closes below ₹435.60."
        );
    }

    use super::*;

    #[test]
    fn live_trades_move_the_rows_and_leave_the_calls_alone() {
        let mut items: Vec<api::TodayItem> = serde_json::from_value(serde_json::json!([
            {"symbol": "RELIANCE.NS", "group": "NIFTY 50", "last_price": 1380.0,
             "change_pct": 0.1, "action": "trim"},
            {"symbol": "TCS.NS", "group": "NIFTY 50", "last_price": 3100.0, "change_pct": -0.2},
        ]))
        .unwrap();
        let ticks = std::collections::HashMap::from([(
            "RELIANCE.NS".to_string(),
            api::Tick {
                price: 1386.1,
                change_pct: 0.54,
                at: "2026-12-03T04:00:00Z".into(),
            },
        )]);
        apply_ticks(&mut items, &ticks);
        assert_eq!(items[0].last_price, Some(1386.1));
        assert_eq!(items[0].change_pct, Some(0.54));
        assert_eq!(
            items[0].action,
            Some(Action::Trim),
            "the call is not touched"
        );
        assert_eq!(items[1].last_price, Some(3100.0), "no tick, no change");
    }
}

#[cfg(test)]
mod record_tests {
    #[test]
    fn the_live_record_reads_as_one_line() {
        assert!(super::record_line(&serde_json::json!({"since": null})).is_none());
        let waiting = serde_json::json!({"since": "2026-12-15", "days_scored": 0});
        assert!(
            super::record_line(&waiting)
                .unwrap()
                .contains("recorded daily since 2026-12-15")
        );
        let v = serde_json::json!({"since": "2026-12-15", "days_scored": 12,
            "groups": {"buy_now": {"against_average": 0.006}, "avoid": {"against_average": -0.011}},
            "test": {"buy_now": 0.0084, "avoid": -0.01}});
        assert_eq!(
            super::record_line(&v).unwrap(),
            "The lean's live record since 2026-12-15, 12 days scored a month on, against the average NSE share: Buy now +0.60% (test +0.84%), Avoid -1.10% (test -1.00%)."
        );
    }
}
