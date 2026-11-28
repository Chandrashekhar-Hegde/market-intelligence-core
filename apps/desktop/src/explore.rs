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
    AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, px,
};

use crate::{api, fmt, today::Open};

pub struct ExploreView {
    view: &'static str,
    kind: &'static str,
    search: Entity<InputState>,
    data: Option<Result<api::Universe, String>>,
    _task: Option<Task<()>>,
}

impl EventEmitter<Open> for ExploreView {}

impl ExploreView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by symbol, e.g. BANK or BEES"));
        cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Change) {
                this.load(cx);
            }
        })
        .detach();
        let mut v = Self { view: "consider", kind: "all", search, data: None, _task: None };
        v.load(cx);
        v
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (view, kind, q) = (self.view, self.kind, self.search.read(cx).value().to_string());
        if self.data.is_none() {
            self.data = api::from_disk(|| api::universe(view, kind, &q)).map(|(u, _)| Ok(u));
        }
        self._task = Some(cx.spawn(async move |this, cx| {
            let data = cx.background_executor().spawn(async move { api::universe(view, kind, &q) }).await;
            this.update(cx, |v, cx| {
                if data.is_ok() || v.data.is_none() {
                    v.data = Some(data);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn tab(&self, id: &'static str, label: &'static str, view: Option<&'static str>, kind: Option<&'static str>, cx: &mut Context<Self>) -> Button {
        let on = view.is_some_and(|v| v == self.view) || kind.is_some_and(|k| k == self.kind);
        Button::new(id).label(label).ghost().compact().selected(on).on_click(cx.listener(move |this, _, _, cx| {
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
            .child(div().text_sm().text_color(muted).child(
                "Every NSE stock and ETF from NSE's own daily files. Nothing here picks winners (no tested method does); the screen keeps you out of what is costly to sell, too new to judge or too jumpy.",
            ))
            .child(
                h_flex()
                    .mt_3()
                    .gap_2()
                    .items_center()
                    .child(self.tab("v-consider", "Fit to consider", Some("consider"), None, cx))
                    .child(self.tab("v-avoid", "Avoid", Some("avoid"), None, cx))
                    .child(div().w(px(16.)))
                    .child(self.tab("k-all", "All", None, Some("all"), cx))
                    .child(self.tab("k-stock", "Stocks", None, Some("stock"), cx))
                    .child(self.tab("k-etf", "ETFs", None, Some("etf"), cx))
                    .child(div().w(px(280.)).child(Input::new(&self.search))),
            );
        let body = match &self.data {
            None => div().mt_6().child("Loading the exchange…"),
            Some(Err(e)) => div().mt_6().text_color(cx.theme().danger).child(SharedString::from(e.clone())),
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
                let mut list = v_flex().mt_3().child(div().text_sm().text_color(muted).child(summary)).child(
                    h_flex()
                        .mt_2()
                        .py_1()
                        .border_b_1()
                        .border_color(border)
                        .text_xs()
                        .text_color(muted)
                        .child(div().w(px(150.)).child("Symbol"))
                        .child(div().w(px(100.)).text_right().child("Price"))
                        .child(div().w(px(90.)).text_right().child("1 year"))
                        .child(div().w(px(90.)).text_right().child("Swings/yr"))
                        .child(div().w(px(100.)).text_right().child("Worst fall"))
                        .child(div().w(px(110.)).text_right().child("Traded a day"))
                        .child(div().flex_1().pl_4().child("Why")),
                );
                for (k, l) in u.items.iter().enumerate() {
                    let symbol = format!("{}.NS", l.symbol);
                    list = list.child(
                        h_flex()
                            .id(SharedString::from(format!("u-{k}")))
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .hover(move |s| s.bg(hover))
                            .cursor_pointer()
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(Open(symbol.clone()))))
                            .child(div().w(px(150.)).font_weight(FontWeight::SEMIBOLD).child(format!("{}{}", l.symbol, if l.etf { " · ETF" } else { "" })))
                            .child(div().w(px(100.)).text_right().child(fmt::price(l.last_close)))
                            .child(div().w(px(90.)).text_right().child(fmt::pct(l.return_1y)))
                            .child(div().w(px(90.)).text_right().child(format!("{:.0}%", l.vol_annual * 100.0)))
                            .child(div().w(px(100.)).text_right().child(fmt::pct(l.worst_fall_1y)))
                            .child(div().w(px(110.)).text_right().child(if l.median_value >= 1e7 {
                                format!("₹{:.0} cr", l.median_value / 1e7)
                            } else {
                                format!("₹{:.0} lakh", l.median_value / 1e5)
                            }))
                            .child(div().flex_1().min_w_0().pl_4().text_sm().text_color(muted).truncate().child(l.reasons.join(" "))),
                    );
                }
                list
            }
        };
        v_flex().max_w(px(1200.)).child(header).child(body)
    }
}
