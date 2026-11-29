//! Explore: every NSE stock and ETF, screened. What is fit to consider, what to avoid and why;
//! click a row for its full analysis.
use gpui_kit::component::{
    ActiveTheme, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, TestSupportExt as _, Window, div, prelude::FluentBuilder as _,
};

use crate::{api, fmt, today::Open};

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
    _task: Option<Task<()>>,
}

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
        let view = if std::env::var("GM_DESKTOP_EXPLORE").as_deref() == Ok("momentum") {
            "momentum"
        } else {
            "consider"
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
            _task: None,
        };
        v.load(cx);
        v
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (market, view, kind, q) = (
            self.market.clone(),
            self.view,
            self.kind,
            self.search.read(cx).value().to_string(),
        );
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
        if let Some((u, _)) = api::from_disk(|| api::universe(&market, view, kind, &q)) {
            self.data = Some(Ok(u));
        }
        self.loading = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let data = api::universe(&market, view, kind, &q).await;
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
            if self.view == "momentum" {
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
        let on = view.is_some_and(|v| v == self.view) || kind.is_some_and(|k| k == self.kind);
        Button::new(id)
            .label(label)
            .ghost()
            .compact()
            .selected(on)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(v) = view {
                    this.view = v;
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
                "Pick an exchange. India's NSE is complete (every stock and ETF from NSE's own daily files); elsewhere the main index's members. Nothing here picks winners (no tested method does); the screen keeps you out of what is costly to sell, too new to judge or too jumpy.",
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
                    "{}: {}{}. Beijing's exchange isn't carried by our price source, so it isn't offered.",
                    m.name,
                    m.index,
                    m.as_of.as_ref().map(|d| format!(", prices as of {d}")).unwrap_or_default()
                ))
            }))
            .child({
                let india = self.india();
                h_flex()
                    .mt_2()
                    .flex_wrap()
                    .gap_2()
                    .items_center()
                    .child(self.tab("v-consider", "Fit to consider", Some("consider"), None, cx))
                    .child(self.tab("v-avoid", "Avoid", Some("avoid"), None, cx))
                    .when(india, |r| {
                        r.child(self.tab("v-momentum", "Momentum lean", Some("momentum"), None, cx))
                            .child(div().w(crate::tokens::GAP))
                            .child(self.tab("k-all", "All", None, Some("all"), cx))
                            .child(self.tab("k-stock", "Stocks", None, Some("stock"), cx))
                            .child(self.tab("k-etf", "ETFs", None, Some("etf"), cx))
                            .child(div().w(crate::tokens::GAP))
                            .child(self.tab("f-parking", "Park money", None, Some("fund-parking"), cx))
                            .child(self.tab("f-index", "Index funds", None, Some("fund-index"), cx))
                            .child(self.tab("f-active", "Active funds", None, Some("fund-active"), cx))
                    })
                    .child(div().w(crate::tokens::INPUT_L).child(Input::new(&self.search)))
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
            let body = match &self.funds {
                None => div().mt_6().child("Loading AMFI's fund list…"),
                Some(Err(e)) => div().mt_6().child(SharedString::from(e.clone())),
                Some(Ok(f)) => {
                    crate::ready(window, cx, "explore");
                    let pct = |r: Option<f64>| r.map(fmt::pct).unwrap_or_else(|| "–".into());
                    let mut list = v_flex()
                        .mt_3()
                        .child(div().w_full().text_sm().child(f.note.clone()))
                        .child(div().text_xs().text_color(muted).child(format!(
                            "{} direct-growth schemes, NAVs as of {} (AMFI).",
                            f.n,
                            f.as_of.clone().unwrap_or_default()
                        )))
                        .child(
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
                                .child(div().w(crate::tokens::COL_NUM).text_right().child("NAV"))
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child("1 month"),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child("3 months"),
                                )
                                .child(
                                    div()
                                        .w(crate::tokens::COL_NUM_S)
                                        .text_right()
                                        .child("1 year"),
                                ),
                        );
                    for x in &f.items {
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
                                .child(div().flex_1().min_w_0().truncate().child(x.name.clone()))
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
                    list
                }
            };
            return v_flex()
                .w_full()
                .child(header)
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
                    "{} listings as of {} ({} trading days of history): {} fit to consider, {} to avoid. Showing {}.{}",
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
                let mut list = v_flex()
                    .mt_3()
                    .children(
                        u.note
                            .clone()
                            .map(|n| div().w_full().mb_2().text_sm().child(n)),
                    )
                    .child(div().text_sm().text_color(muted).child(summary))
                    .child(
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
                            .child(div().w(crate::tokens::COL_NUM).text_right().child("1 year"))
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM)
                                    .text_right()
                                    .child("Swings/yr"),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_L)
                                    .text_right()
                                    .child("Worst fall"),
                            )
                            .child(
                                div()
                                    .w(crate::tokens::COL_NUM_L)
                                    .text_right()
                                    .child("Traded a day"),
                            )
                            .child(div().flex_1().pl_4().child("Why")),
                    );
                for (k, l) in u.items.iter().enumerate() {
                    let symbol = format!("{}{}", l.symbol, u.suffix);
                    let name = u.names.get(&l.symbol).cloned();
                    list = list.child(
                        h_flex()
                            .w_full()
                            .id(SharedString::from(format!("u-{k}")))
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .hover(move |s| s.bg(hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone()))))
                            .child(div().w(crate::tokens::COL_LABEL).font_weight(FontWeight::SEMIBOLD).child(format!("{}{}", l.symbol, if l.etf { " · ETF" } else { "" })))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(fmt::price(l.last_close)))
                            .child(div().w(crate::tokens::COL_NUM).text_right().child(fmt::pct(l.return_1y)))
                            .child(div().w(crate::tokens::COL_NUM).text_right().child(format!("{:.0}%", l.vol_annual * 100.0)))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(fmt::pct(l.worst_fall_1y)))
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(traded(l.median_value)))
                            .child(div().flex_1().min_w_0().pl_4().text_sm().text_color(muted).truncate().child(match (self.view, l.momentum_12_1) {
                                ("momentum", Some(m)) => format!("Rose {} over the past year (skipping the last month). {}", fmt::pct(m), l.reasons.join(" ")),
                                _ => [name.clone().unwrap_or_default(), l.reasons.join(" ")]
                                    .into_iter()
                                    .filter(|s| !s.is_empty())
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            })),
                    );
                }
                list
            }
        };
        v_flex().w_full().child(header).child(
            div()
                .w_full()
                .when(self.loading, |d| d.opacity(crate::tokens::STALE_OPACITY))
                .child(crate::tokens::wide_table("stocks-table", body)),
        )
    }
}

/// A day's traded value in rupees, short enough for its column: ₹2.7 lakh cr, ₹842 cr, ₹74 lakh.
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
    fn traded_values_fit_their_column() {
        assert_eq!(super::traded(2.7297e12), "₹2.7 lakh cr");
        assert_eq!(super::traded(8.42e9), "₹842 cr");
        assert_eq!(super::traded(7.38e6), "₹74 lakh");
    }

    use super::*;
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
}
