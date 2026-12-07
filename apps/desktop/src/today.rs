//! Today: every instrument in the list with one action and one line.
use gpui_kit::AppContext as _;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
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
    /// "Day trade today" (0.24).
    day: gpui_kit::Entity<crate::day_trade::DayTradeView>,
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
            day: cx.new(crate::day_trade::DayTradeView::new),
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

    /// Fetches the list; the rows on screen stay until it arrives (an error keeps them).
    fn fetch_list(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let items = api::today().await;
            this.update(cx, |v, cx| {
                match items {
                    Ok(items) => {
                        v.items = Some(Ok(items));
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
        let rows: Vec<(String, String)> = items
            .iter()
            .filter_map(|i| {
                let line = crate::ui::sell_now_line(
                    i.lean.as_ref()?,
                    i.last_price,
                    i.currency.as_deref().unwrap_or("INR"),
                )?;
                Some((i.name.clone().unwrap_or_else(|| i.symbol.clone()), line))
            })
            .collect();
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
                        .child(crate::ui::sell_badge(cx))
                        .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
                            "{} to sell now if you own {}",
                            rows.len(),
                            if rows.len() == 1 { "it" } else { "them" }
                        ))),
                )
                .children(rows.into_iter().map(|(name, line)| {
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
        let bullets = |k: usize| {
            b.sections
                .get(k)
                .map(|s| s.bullets.clone())
                .unwrap_or_default()
        };
        let title =
            |k: usize, d: &str| b.sections.get(k).map_or(d.to_string(), |s| s.title.clone());
        let events = v_flex()
            .mt_1()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title(3, "What's moving now")),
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
                bullets(3)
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
                "brief-sell",
                &title(0, "Sell or trim (if you own it)"),
                &b.facts.sell,
                &bullets(0),
            ))
            .child(list(
                "brief-buy",
                &title(1, "Buy now"),
                &b.facts.buy,
                &bullets(1),
            ))
            .child(list(
                "brief-watch",
                &title(2, "Watch"),
                &b.facts.watch,
                &bullets(2),
            ))
            .child(events);
        if open {
            card = card.children(b.sections.iter().skip(4).map(|s| {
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
            }));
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

impl Render for TodayView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let header = v_flex()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Today"))
            .child(div().text_sm().text_color(muted).child(
                "Should you buy now? The badge is the lean, from a rule tested on 1,185 NSE shares. The bold line is what buying on days like today did in this share's own past: useful for its size of wins and losses, but a small sample that on its own did not pick better trades, so the badge leads. Click a card for the whole trade.",
            ));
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
            "Too little history for a lean",
        ];
        let mut list = v_flex()
            .child(header)
            // What to sell now, then today's day trades: what to act on first (0.24).
            .children(self.sell_now_card(cx))
            .child(self.day.clone())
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
    // What buying on days like today did, held a month.
    let record = item
        .lean
        .as_ref()
        .and_then(|l| l.todo.as_ref()?.record.as_ref())
        .map(|r| {
            format!(
                "Days like today, held a month: {:.0}% made money · average {} · worst 5% {}",
                r.hold.profit_share * 100.0,
                fmt::pct(r.hold.expected),
                fmt::pct(r.hold.worst)
            )
        });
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
                    if crate::ui::sell_now_line(
                        l,
                        item.last_price,
                        item.currency.as_deref().unwrap_or("INR"),
                    )
                    .is_some()
                    {
                        crate::ui::sell_badge(cx)
                    } else {
                        crate::ui::lean_badge(l.action, l.proven, cx)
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
            let words = crate::ui::sell_now_line(
                l,
                item.last_price,
                item.currency.as_deref().unwrap_or("INR"),
            )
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
        .children(record.map(|r| div().text_sm().font_weight(FontWeight::SEMIBOLD).child(r)))
}

#[cfg(test)]
mod tests {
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
