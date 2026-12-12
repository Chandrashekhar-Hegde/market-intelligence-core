//! The Markets screen: where the markets stand, what moved on NSE, what you opened last, and
//! the day's headlines. Every item opens its instrument.
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    Context, EventEmitter, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _,
    Window, div,
};

use crate::{api, fmt, settings, today::Open, tokens};

/// The markets on the cards: India's indices, the rupee, gold, silver, oil, Bitcoin and the US.
pub const CARDS: [(&str, &str); 10] = [
    ("^NSEI", "NIFTY 50"),
    ("^BSESN", "Sensex"),
    ("^NSEBANK", "Bank Nifty"),
    ("INR=X", "Dollar in rupees"),
    ("GOLDBEES.NS", "Gold (BeES)"),
    ("SILVERBEES.NS", "Silver (BeES)"),
    ("BZ=F", "Brent crude ($)"),
    ("BTC-USD", "Bitcoin"),
    ("^GSPC", "S&P 500"),
    // The US is a primary market (owner, 11 Dec 2026): NASDAQ beside the S&P 500.
    ("^IXIC", "NASDAQ Composite"),
];
/// Headlines shown on the home page (the News desk has them all).
const HEADLINES: usize = 5;

pub struct HomeView {
    quotes: Vec<Option<Result<api::Quote, String>>>,
    /// Each card's last month, refreshed with the movers (every minute).
    sparks: Vec<Vec<f64>>,
    market: Option<Result<api::Movers, String>>,
    warnings: Option<Result<api::Warnings, String>>,
    desk: Option<Result<api::Desk, String>>,
    _task: Option<Task<()>>,
}

impl EventEmitter<Open> for HomeView {}

/// The home's price cards are refreshed this often (the server answers with live ticks).
const QUOTE_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// Price refreshes between full refreshes: 12 × 5 s, a minute.
const QUOTE_ROUNDS: usize = 12;

impl HomeView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut v = Self {
            quotes: vec![None; CARDS.len()],
            sparks: vec![Vec::new(); CARDS.len()],
            market: None,
            warnings: None,
            desk: None,
            _task: None,
        };
        v.refresh(cx);
        v
    }

    /// Fetches everything again (on opening, and each time the home is shown): the price cards
    /// every `QUOTE_EVERY`, everything else every minute.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self._task = Some(cx.spawn(async move |this, cx| {
            loop {
                let quotes =
                    futures::future::join_all(CARDS.iter().map(|(s, _)| api::quote(s))).await;
                // A failed refresh keeps what was on screen.
                this.update(cx, |v, cx| {
                    for (slot, q) in v.quotes.iter_mut().zip(quotes) {
                        if q.is_ok() || slot.is_none() {
                            *slot = Some(q);
                        }
                    }
                    cx.notify();
                })
                .ok();
                let sparks =
                    futures::future::join_all(CARDS.iter().map(|(s, _)| api::spark(s))).await;
                this.update(cx, |v, cx| {
                    for (slot, s) in v.sparks.iter_mut().zip(sparks) {
                        if let Ok(s) = s {
                            *slot = s;
                        }
                    }
                    cx.notify();
                })
                .ok();
                let market = api::market().await;
                this.update(cx, |v, cx| {
                    if market.is_ok() || v.market.is_none() {
                        v.market = Some(market);
                    }
                    cx.notify();
                })
                .ok();
                let warnings = api::warnings(None).await;
                this.update(cx, |v, cx| {
                    if warnings.is_ok() || v.warnings.is_none() {
                        v.warnings = Some(warnings);
                    }
                    cx.notify();
                })
                .ok();
                let desk = api::desk().await;
                let alive = this.update(cx, |v, cx| {
                    if desk.is_ok() || v.desk.is_none() {
                        v.desk = Some(desk);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
                // The price cards every few seconds for a minute (live ticks from the server),
                // then the movers, warnings and headlines again.
                for _ in 0..QUOTE_ROUNDS {
                    cx.background_executor().timer(QUOTE_EVERY).await;
                    let quotes =
                        futures::future::join_all(CARDS.iter().map(|(s, _)| api::quote(s))).await;
                    let alive = this.update(cx, |v, cx| {
                        for (slot, q) in v.quotes.iter_mut().zip(quotes) {
                            if q.is_ok() || slot.is_none() {
                                *slot = Some(q);
                            }
                        }
                        cx.notify();
                    });
                    if alive.is_err() {
                        return;
                    }
                }
            }
        }));
    }
}

/// A click that opens `symbol` on the Instrument screen.
fn open(
    symbol: String,
    cx: &mut Context<HomeView>,
) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut gpui_kit::App) + 'static {
    cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone())))
}

impl Render for HomeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.market.is_some() && self.desk.is_some() {
            crate::ready(window, cx, "markets");
        }
        let t = cx.theme();
        let (muted, border, hover, danger) = (t.muted_foreground, t.border, t.list_hover, t.danger);
        let pal = tokens::palette(cx);
        let heading = |s: &str| {
            div()
                .mt_4()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child(s.to_string())
        };

        let cards =
            h_flex()
                .flex_wrap()
                .gap_3()
                .children(CARDS.iter().zip(&self.quotes).enumerate().map(
                    |(ix, ((symbol, label), q))| {
                        let (price, change) = match q {
                            Some(Ok(q)) => (
                                fmt::price(q.last_price),
                                q.change_pct.map(|c| (fmt::pct(c / 100.0), c >= 0.0)),
                            ),
                            Some(Err(_)) => ("—".into(), None),
                            None => ("…".into(), None),
                        };
                        crate::ui::card(cx)
                            .id(("card", ix))
                            .w(tokens::COL_NAME)
                            .cursor_pointer()
                            .hover(|s| s.bg(hover))
                            .on_click(open(symbol.to_string(), cx))
                            .child(div().text_sm().text_color(muted).child(*label))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(price),
                            )
                            .children(change.map(|(c, up)| {
                                div()
                                    .text_sm()
                                    .text_color(if up { pal.up } else { pal.down })
                                    .child(c)
                            }))
                            .child(crate::ui::sparkline(&self.sparks[ix], false, cx))
                    },
                ));

        let list = |title: &str, rows: &[api::Mover], key: &str, cx: &mut Context<Self>| {
            v_flex()
                .w(tokens::INPUT_L)
                .gap_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.to_string()),
                )
                .children(rows.iter().enumerate().map(|(ix, m)| {
                    let up = m.change >= 0.0;
                    h_flex()
                        .id(SharedString::from(format!("{key}-{ix}")))
                        .gap_2()
                        .px_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(hover))
                        .on_click(open(m.symbol.clone(), cx))
                        .child(div().flex_1().min_w_0().truncate().child(m.name.clone()))
                        .child(
                            div()
                                .text_color(if up { pal.up } else { pal.down })
                                .child(fmt::pct(m.change)),
                        )
                }))
        };
        let movers = match &self.market {
            None => div()
                .text_color(muted)
                .child("Reading NSE's latest daily file…"),
            Some(Err(e)) => div()
                .text_color(danger)
                .child(SharedString::from(e.clone())),
            Some(Ok(m)) => div().child(
                v_flex()
                    .gap_2()
                    .child(div().text_sm().text_color(muted).child(format!(
                        "From NSE's daily file of {}, among shares liquid enough to consider.",
                        m.as_of.clone().unwrap_or_else(|| "—".into())
                    )))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_6()
                            .items_start()
                            .child(list("Rose most", &m.gainers, "gainer", cx))
                            .child(list("Fell most", &m.losers, "loser", cx))
                            .child(list("Most traded", &m.most_traded, "traded", cx)),
                    ),
            ),
        };

        let watch = match &self.warnings {
            None => div()
                .text_color(muted)
                .child("Checking today's trading for anything unusual…"),
            Some(Err(e)) => div()
                .text_color(danger)
                .child(SharedString::from(e.clone())),
            Some(Ok(w)) if w.listings.is_empty() => div()
                .text_sm()
                .text_color(muted)
                .child("Nothing unusual on NSE's latest daily file."),
            Some(Ok(w)) => {
                let warning = cx.theme().warning;
                v_flex()
                    .gap_1()
                    .child(div().text_sm().text_color(muted).child(format!(
                        "{} listings stood out on NSE's daily file of {}; the most serious first. {}",
                        w.n_flagged,
                        w.as_of.clone().unwrap_or_else(|| "—".into()),
                        crate::instrument::study_line(&w.study)
                    )))
                    .children(w.listings.iter().enumerate().map(|(ix, l)| {
                        use gm_domain::analysis::warnings::Risk;
                        let (label, color) = match l.risk {
                            Risk::Manipulation => ("Manipulation risk: don't chase this", danger),
                            Risk::Unusual => ("Unusual activity", warning),
                        };
                        let first = l
                            .flags
                            .iter()
                            .find(|f| f.risk == l.risk)
                            .or(l.flags.first())
                            .map(|f| f.fact.clone())
                            .unwrap_or_default();
                        v_flex()
                            .id(("watch", ix))
                            .test_support()
                            .px_1()
                            .py_0p5()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover))
                            .on_click(open(format!("{}.NS", l.symbol), cx))
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(l.name.clone().unwrap_or_else(|| l.symbol.clone())),
                                    )
                                    .child(div().text_sm().text_color(color).child(label)),
                            )
                            .child(div().text_sm().text_color(muted).child(first))
                    }))
            }
        };

        let recent = settings::get(cx).recent.clone();
        let recent = if recent.is_empty() {
            div()
                .text_sm()
                .text_color(muted)
                .child("Nothing yet: search above, or click anything on this page.")
        } else {
            h_flex()
                .flex_wrap()
                .gap_2()
                .children(recent.into_iter().enumerate().map(|(ix, s)| {
                    div()
                        .id(("recent", ix))
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .cursor_pointer()
                        .hover(|st| st.bg(hover))
                        .on_click(open(s.clone(), cx))
                        .child(s)
                }))
        };

        let news = match &self.desk {
            None => div().text_color(muted).child("Reading today's headlines…"),
            Some(Err(e)) => div()
                .text_color(danger)
                .child(SharedString::from(e.clone())),
            Some(Ok(d)) => {
                let leans: Vec<String> = d
                    .leans
                    .iter()
                    .filter(|l| l.lean != 0)
                    .map(|l| format!("{} {}", if l.lean > 0 { "↑" } else { "↓" }, l.label))
                    .collect();
                v_flex()
                    .gap_1()
                    .children((!leans.is_empty()).then(|| {
                        div().child(format!("Where the news leans: {}", leans.join(" · ")))
                    }))
                    .children(d.stories.iter().take(HEADLINES).enumerate().map(|(ix, s)| {
                        crate::ui::link(
                            ("headline", ix),
                            format!("• {} ({})", s.title, s.publisher),
                            &s.url,
                            cx,
                        )
                    }))
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("Every headline, and who read it, is on the News desk."),
                    )
            }
        };

        v_flex()
            .w_full()
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Markets"))
            .child(div().text_color(muted).child(
                "Where things stand, what moved, and what you looked at last. Click any of them for the full answer.",
            ))
            .child(cards)
            .child(heading("NSE today"))
            .child(movers)
            .child(heading("Watch out today"))
            .child(watch)
            .child(heading("Opened recently"))
            .child(recent)
            .child(heading("In the news"))
            .child(news)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Bounds, Point, TestAppContext, WindowBounds, WindowOptions, px, size,
    };

    #[gpui_kit::test]
    async fn todays_warnings_are_listed_and_open_their_instrument(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
        });
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1200.), px(1600.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(HomeView::new)).expect("window")
        });
        let opened = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
        let w: api::Warnings = serde_json::from_value(serde_json::json!({
            "as_of": "2026-11-27", "n_flagged": 1, "study": [],
            "listings": [{"symbol": "PUMP", "name": "Pump Industries Ltd", "risk": "manipulation",
                "flags": [
                    {"detector": "volume_spike", "risk": "unusual", "fact": "Traded ₹5.0 cr today."},
                    {"detector": "thin_spike", "risk": "manipulation", "fact": "A thinly traded share suddenly trading heavily."}
                ]}],
        }))
        .unwrap();
        cx.update_window(window, |_, window, cx| {
            let o = opened.clone();
            cx.subscribe(&view, move |_, e: &Open, _| {
                *o.borrow_mut() = Some(e.0.clone())
            })
            .detach();
            view.update(cx, |v, cx| {
                v.warnings = Some(Ok(w));
                cx.notify();
            });
            window.render_frame(cx);
            window.click(("watch", 0usize), cx);
        })
        .unwrap();
        assert_eq!(opened.borrow().as_deref(), Some("PUMP.NS"));
    }
}
