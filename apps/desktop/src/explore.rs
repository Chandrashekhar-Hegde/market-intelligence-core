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
    Styled as _, Task, Window, div,
};

use crate::{api, fmt, today::Open};

pub struct ExploreView {
    view: &'static str,
    kind: &'static str,
    search: Entity<InputState>,
    data: Option<Result<api::Universe, String>>,
    funds: Option<Result<api::Funds, String>>,
    _task: Option<Task<()>>,
}

impl EventEmitter<Open> for ExploreView {}

impl ExploreView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Filter by symbol, e.g. BANK or BEES")
        });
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
            view,
            kind,
            search,
            data: None,
            funds: None,
            _task: None,
        };
        v.load(cx);
        v
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (view, kind, q) = (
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
        if self.data.is_none() {
            self.data = api::from_disk(|| api::universe(view, kind, &q)).map(|(u, _)| Ok(u));
        }
        self._task = Some(cx.spawn(async move |this, cx| {
            let data = api::universe(view, kind, &q).await;
            this.update(cx, |v, cx| {
                if data.is_ok() || v.data.is_none() {
                    v.data = Some(data);
                }
                cx.notify();
            })
            .ok();
        }));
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
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Explore the whole exchange"))
            .child(div().w_full().text_sm().text_color(muted).child(
                "Every NSE stock and ETF from NSE's own daily files. Nothing here picks winners (no tested method does); the screen keeps you out of what is costly to sell, too new to judge or too jumpy.",
            ))
            .child(
                h_flex()
                    .mt_3()
                    .gap_2()
                    .items_center()
                    .child(self.tab("v-consider", "Fit to consider", Some("consider"), None, cx))
                    .child(self.tab("v-avoid", "Avoid", Some("avoid"), None, cx))
                    .child(self.tab("v-momentum", "Momentum lean", Some("momentum"), None, cx))
                    .child(div().w(crate::tokens::GAP))
                    .child(self.tab("k-all", "All", None, Some("all"), cx))
                    .child(self.tab("k-stock", "Stocks", None, Some("stock"), cx))
                    .child(self.tab("k-etf", "ETFs", None, Some("etf"), cx))
                    .child(div().w(crate::tokens::GAP))
                    .child(self.tab("f-parking", "Park money", None, Some("fund-parking"), cx))
                    .child(self.tab("f-index", "Index funds", None, Some("fund-index"), cx))
                    .child(self.tab("f-active", "Active funds", None, Some("fund-active"), cx))
                    .child(div().w(crate::tokens::INPUT_L).child(Input::new(&self.search))),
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
                .max_w(crate::tokens::PAGE_MAX)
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
                    "{} listings as of {} ({} trading days of history): {} fit to consider, {} to avoid. Showing {}.",
                    u.n_listings,
                    u.as_of.clone().unwrap_or_default(),
                    u.days_of_history,
                    u.n_consider,
                    u.n_avoid,
                    u.items.len()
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
                    let symbol = format!("{}.NS", l.symbol);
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
                            .child(div().w(crate::tokens::COL_NUM_L).text_right().child(if l.median_value >= 1e7 {
                                format!("₹{:.0} cr", l.median_value / 1e7)
                            } else {
                                format!("₹{:.0} lakh", l.median_value / 1e5)
                            }))
                            .child(div().flex_1().min_w_0().pl_4().text_sm().text_color(muted).truncate().child(match (self.view, l.momentum_12_1) {
                                ("momentum", Some(m)) => format!("Rose {} over the past year (skipping the last month). {}", fmt::pct(m), l.reasons.join(" ")),
                                _ => l.reasons.join(" "),
                            })),
                    );
                }
                list
            }
        };
        v_flex()
            .w_full()
            .max_w(crate::tokens::PAGE_MAX)
            .child(header)
            .child(crate::tokens::wide_table("stocks-table", body))
    }
}
