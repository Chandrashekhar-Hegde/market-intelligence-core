//! One instrument: what to do (from `gm_domain::analysis::plain`), where ₹10,000 could be, the
//! candles, and the maths behind it on request.
use gm_domain::analysis::{
    DEPOSIT_RATE,
    plain::{Bin, Pnl, RangeRow, Verdict, in_100, mountain, pnl},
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

enum Load {
    Loading(String),
    Failed(String),
    Ready(Box<api::Instrument>),
}

pub struct InstrumentView {
    search: Entity<InputState>,
    range: &'static str,
    chart: Entity<PriceChart>,
    futures: Entity<crate::futures::FuturesView>,
    amount: Entity<InputState>,
    /// The holding period whose mountain is shown (click a row to change it).
    selected: usize,
    state: Load,
    /// Set while showing the last copy from disk: its time.
    stale: Option<String>,
    show_maths: bool,
    _task: Option<Task<()>>,
}

impl InstrumentView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Name or symbol, then Enter (e.g. Reliance, ^NSEI, GOLDBEES.NS)")
        });
        cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = event {
                let text = state.read(cx).value().to_string();
                this.load(text, cx);
            }
        })
        .detach();
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("10000"));
        cx.subscribe(&amount, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let symbol = std::env::var("GM_DESKTOP_SYMBOL").unwrap_or_else(|_| "^NSEI".into());
        let mut view = Self {
            search,
            range: "1y",
            chart: cx.new(|_| PriceChart::new()),
            futures: cx.new(|_| crate::futures::FuturesView::new()),
            amount,
            selected: 3,
            state: Load::Loading(symbol.clone()),
            stale: None,
            show_maths: std::env::var("GM_DESKTOP_MATHS").is_ok(),
            _task: None,
        };
        view.load(symbol, cx);
        view
    }

    pub fn load(&mut self, text: String, cx: &mut Context<Self>) {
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
            let (sym, price, bars) = (i.symbol.clone(), i.price, i.bars.clone());
            self.futures.update(cx, |f, cx| f.set(sym, price, bars, cx));
            self.state = Load::Ready(Box::new(i));
            self.stale = Some(at);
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
                        let (sym, price, bars) = (i.symbol.clone(), i.price, i.bars.clone());
                        view.futures.update(cx, |f, cx| f.set(sym, price, bars, cx));
                        Load::Ready(Box::new(i))
                    }
                    Err(e) => Load::Failed(e),
                };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn range_button(&self, range: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(range)
            .label(range)
            .ghost()
            .compact()
            .selected(self.range == range)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.range = range;
                this.chart
                    .update(cx, |c, cx| c.show_last(sessions(range), cx));
                cx.notify();
            }))
    }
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
    selected: usize,
    cx: &mut Context<InstrumentView>,
) -> gpui_kit::Div {
    let t = cx.theme().clone();
    let pal = crate::tokens::palette(cx);
    let all: Vec<Pnl> = rows.iter().map(|r| pnl(r, amount)).collect();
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
                    .when(row.model == "jump-diffusion", |d| d.child(div().text_xs().text_color(t.muted_foreground).child("jump-diffusion"))),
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
                    .child(div().absolute().top(-crate::tokens::ZERO_LINE_OVERHANG).bottom(-crate::tokens::ZERO_LINE_OVERHANG).left(relative(zero)).w(crate::tokens::ZERO_LINE_W).bg(pal.zero)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().child(format!(
                        "{} to {} in 9 of 10 past cases · ended in profit {}",
                        rs(p.low),
                        rs(p.high),
                        in_100(p.profit_chance)
                    )))
                    .child(div().text_sm().text_color(t.muted_foreground).child(format!(
                        "worst 1 in 20 {} · dipped {} on the way (1 in 20) · costs {} · tested: held {}",
                        rs(p.worst_1_in_20),
                        fmt::money(-p.dip_1_in_20, "INR"),
                        fmt::money(p.costs, "INR"),
                        in_100(row.held)
                    ))),
            )
    }))
}

/// The probability mountain for one period: how many futures in 100 land in each rupee band
/// after costs; red loses, green makes money, the darker bar is the most likely band.
fn mountain_view(row: &RangeRow, amount: f64, cx: &App) -> gpui_kit::Div {
    let t = cx.theme();
    let bins = mountain(row, amount, 25);
    let rs = |v: f64| {
        format!(
            "{}{}",
            if v >= 0.0 { "+" } else { "−" },
            fmt::money(v.abs(), "INR")
        )
    };
    // The same count as the row above (all 101 percentiles), so the two never disagree.
    let profit = pnl(row, amount).profit_chance;
    let peak = bins.iter().find(|b| b.peak).cloned();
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
            "{}: of 100 possible futures, about {} make money after costs and {} lose.{}",
            row.label,
            (profit * 100.0).round(),
            ((1.0 - profit) * 100.0).round(),
            peak.map(|b| format!(" The most likely result is {} to {}.", rs(b.lo), rs(b.hi))).unwrap_or_default()
        )))
        .child(div().text_sm().text_color(muted).child("Click another period above to see its mountain. Hover a bar for its band. The outer 1 in 100 at each end is left off."))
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
                    .tooltip_value(|_, v| SharedString::from(format!("{:.1} futures in 100", v))),
            ),
        )
}

impl Render for InstrumentView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Screenshots can start at a section further down the page.
        let section = std::env::var("GM_DESKTOP_SECTION");
        let muted = cx.theme().muted_foreground;
        let top = h_flex()
            .gap_2()
            .items_center()
            .child(
                div()
                    .w(crate::tokens::INPUT_SEARCH)
                    .child(Input::new(&self.search)),
            )
            .child(self.range_button("1y", cx))
            .child(self.range_button("5y", cx))
            .child(self.range_button("10y", cx));
        let body = match &self.state {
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
                if section.as_deref() != Ok("futures") {
                    crate::ready(window, cx, "instrument");
                }
                let p = &i.plain;
                let change = i
                    .change_pct
                    .map(|c| fmt::pct(c / 100.0))
                    .unwrap_or_default();
                let mut body = v_flex()
                    .child(
                        h_flex()
                            .mt_4()
                            .gap_3()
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
                                fmt::price(i.price),
                                i.currency
                            )))
                            .child(div().text_color(muted).child(change)),
                    )
                    .child(
                        h_flex()
                            .mt_4()
                            .gap_3()
                            .items_center()
                            .child(crate::action_chip(p.action, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(p.headline.clone()),
                            ),
                    )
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
                        .child(pnl_rows(&p.ranges, amount.max(1.0), self.selected, cx))
                        .children(
                            p.ranges
                                .iter()
                                .find(|r| r.horizon_days == self.selected)
                                .map(|row| mountain_view(row, amount.max(1.0), cx)),
                        )
                        .children(
                            p.drag
                                .clone()
                                .map(|d| div().mt_2().text_sm().text_color(muted).child(d)),
                        );
                }
                body = body
                    .child(heading("Price history"))
                    .child(self.chart.clone());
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
                let real = i
                    .scoreboard
                    .iter()
                    .filter(|c| c.verdict == Verdict::Real)
                    .count();
                body.child(
                    Button::new("maths")
                        .label(format!(
                            "Is the maths real? {real} of {} claims hold up here {}",
                            i.scoreboard.len(),
                            if self.show_maths { "▴" } else { "▾" }
                        ))
                        .outline()
                        .mt_6()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_maths = !this.show_maths;
                            cx.notify();
                        })),
                )
                .when(self.show_maths, |b| {
                    let (green, red) = (cx.theme().green, cx.theme().red);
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
                            .children(i.findings.iter().map(|f| div().text_sm().child(f.clone()))),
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
        v_flex()
            .max_w(crate::tokens::PAGE_MAX)
            .child(top)
            .children(stale)
            .child(body)
    }
}

use gpui_kit::prelude::FluentBuilder as _;
