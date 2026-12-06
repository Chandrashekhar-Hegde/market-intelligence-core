//! Your mix: pick holdings (search any, or take a suggestion), say how much, get whole shares
//! weighted by equal risk, equal money or your own % (`gm_domain::analysis::mix`), each with what
//! to do with it today; the mix as your own index against NIFTY 50, and its risk from history
//! (`POST /api/v1/portfolio/analyze`).
use std::collections::HashMap;

use gm_domain::analysis::lean::Action as LeanAction;
use gm_domain::analysis::mix::{Allocation, allocate_to};
use gpui_kit::component::{
    ActiveTheme, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    TestSupportExt as _, Window, div, relative,
};

use crate::{api, fmt, tokens};

/// Up to this many holdings: the comparison behind the correlations takes at most 10.
const MAX_PICKS: usize = 10;
/// Wait this long after a change before building again.
const PAUSE: std::time::Duration = std::time::Duration::from_millis(600);
/// Matches offered under the search box, and suggestions offered.
const HITS: usize = 6;
const SUGGESTIONS: usize = 12;
/// The starting holdings (changed picks are remembered).
const START: [&str; 5] = [
    "RELIANCE.NS",
    "HDFCBANK.NS",
    "INFY.NS",
    "ITC.NS",
    "GOLDBEES.NS",
];

/// The index the mix is set against.
const BENCH: &str = "^NSEI";

/// How the amount is shared out (0.23).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weighting {
    /// Each adds the same swing (the default: no tested method beats it here).
    EqualRisk,
    EqualMoney,
    /// The % the user typed.
    Own,
}

/// The user's "RELIANCE.NS 40, INFY 20" against the picks: each pick's weight, 0 when not named.
/// A symbol matches with or without its exchange suffix.
pub fn own_weights(text: &str, symbols: &[String]) -> Result<Vec<f64>, String> {
    let typed = crate::holdings::parse(text).map_err(|e| {
        e.replace(
            "a quantity, like RELIANCE.NS 10",
            "a %, like RELIANCE.NS 40",
        )
    })?;
    let w: Vec<f64> = symbols
        .iter()
        .map(|s| {
            let base = s.split('.').next().unwrap_or(s);
            typed
                .iter()
                .find(|(t, _)| t == s || t == base)
                .map_or(0.0, |(_, w)| w.max(0.0))
        })
        .collect();
    if w.iter().all(|x| *x == 0.0) {
        return Err("None of the % you typed names a holding in the mix.".into());
    }
    Ok(w)
}

/// Indices, currency pairs and futures can't be bought as whole shares.
pub fn not_a_share(symbol: &str) -> bool {
    symbol.starts_with('^') || symbol.contains('=')
}

/// The mix's own ₹100 line: each holding's rebased path weighted by its share of the amount.
pub fn mix_line(points: &[Vec<f64>], weights: &[f64]) -> Vec<f64> {
    points
        .iter()
        .map(|p| p.iter().zip(weights).map(|(v, w)| v * w).sum())
        .collect()
}

/// Built: the allocation, the symbols in the order the comparison returned them, and the mix's
/// ₹100 line over five years.
struct Built {
    alloc: Allocation,
    line: Vec<f64>,
    /// NIFTY 50's ₹100 line over the same days, when there was room to compare it.
    bench: Option<Vec<f64>>,
    /// The mix as bought, from `/portfolio/analyze`: its history's worst days and worst fall.
    risk: Option<serde_json::Value>,
    /// Left out, with why (no rupee price, no prices at all).
    dropped: Vec<(String, String)>,
}

pub struct MixView {
    /// /today's list, for the suggestions (shares and ETFs leaning Buy now).
    items: Option<Result<Vec<api::TodayItem>, String>>,
    picked: Vec<String>,
    /// Each holding's name, price, lean, news and sparkline, as they arrive.
    info: HashMap<String, Result<api::Summary, String>>,
    usd_inr: Option<f64>,
    amount: Entity<InputState>,
    weighting: Weighting,
    /// "My own": a % per holding.
    own: Entity<InputState>,
    search: Entity<InputState>,
    hits: Vec<api::Hit>,
    note: Option<String>,
    result: Option<Result<Built, String>>,
    busy: bool,
    _load: Task<()>,
    _info: Vec<Task<()>>,
    _hits_task: Option<Task<()>>,
    _build: Option<Task<()>>,
}

impl MixView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("100000"));
        cx.subscribe(&amount, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.build_soon(cx);
            }
        })
        .detach();
        let own = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Your % each, like RELIANCE.NS 40, INFY.NS 20")
        });
        cx.subscribe(&own, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) && this.weighting == Weighting::Own {
                this.build_soon(cx);
            }
        })
        .detach();
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Add: any share or ETF, name or symbol")
        });
        cx.subscribe_in(
            &search,
            window,
            |this, state, e: &InputEvent, window, cx| {
                let text = state.read(cx).value().trim().to_string();
                match e {
                    InputEvent::Change => this.suggest(text, cx),
                    InputEvent::PressEnter { .. } if !text.is_empty() => {
                        state.update(cx, |s, cx| s.set_value("", window, cx));
                        this.add(text, cx);
                    }
                    _ => {}
                }
            },
        )
        .detach();
        let load = cx.spawn(async move |this, cx| {
            let items = api::today().await;
            let fx = api::quote("INR=X").await.ok().map(|q| q.last_price);
            this.update(cx, |v, cx| {
                v.items = Some(items);
                v.usd_inr = fx;
                v.build_soon(cx);
            })
            .ok();
        });
        let saved = crate::settings::get(cx).mix.clone();
        let picked = if saved.len() >= 2 {
            saved
        } else {
            START.map(String::from).to_vec()
        };
        let mut v = Self {
            items: None,
            picked: Vec::new(),
            info: HashMap::new(),
            usd_inr: None,
            amount,
            weighting: Weighting::EqualRisk,
            own,
            search,
            hits: Vec::new(),
            note: None,
            result: None,
            busy: false,
            _load: load,
            _info: Vec::new(),
            _hits_task: None,
            _build: None,
        };
        for s in picked {
            v.join(s, cx);
        }
        v
    }

    /// Adds a symbol that is known to be one (from the list, a suggestion or a search hit) and
    /// fetches what is shown for it.
    fn join(&mut self, symbol: String, cx: &mut Context<Self>) {
        if self.picked.contains(&symbol) {
            return;
        }
        self.picked.push(symbol.clone());
        if !self.info.contains_key(&symbol) {
            self._info.push(cx.spawn(async move |this, cx| {
                let got = api::summary(&symbol).await;
                this.update(cx, |v, cx| {
                    v.info.insert(symbol, got);
                    v.build_soon(cx);
                })
                .ok();
            }));
        }
    }

    fn save(&self, cx: &mut Context<Self>) {
        let picks = self.picked.clone();
        crate::settings::update(cx, |p| p.mix = picks);
    }

    fn suggest(&mut self, text: String, cx: &mut Context<Self>) {
        if text.chars().count() < 2 {
            self.hits.clear();
            self._hits_task = None;
            return cx.notify();
        }
        self._hits_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE / 2).await;
            let found = api::search(&text, None).await;
            this.update(cx, |v, cx| {
                v.hits = found
                    .map(|f| {
                        f.results
                            .into_iter()
                            .filter(|h| !not_a_share(&h.symbol))
                            .take(HITS)
                            .collect()
                    })
                    .unwrap_or_default();
                cx.notify();
            })
            .ok();
        }));
    }

    /// A typed name or symbol: looked up, and refused plainly when it can't be held as shares.
    fn add(&mut self, text: String, cx: &mut Context<Self>) {
        self.hits.clear();
        if self.picked.len() >= MAX_PICKS {
            self.note = Some(format!("Up to {MAX_PICKS} holdings: remove one first."));
            return cx.notify();
        }
        self.note = Some(format!("Looking up “{text}”…"));
        cx.notify();
        self._hits_task = Some(cx.spawn(async move |this, cx| {
            let found = api::resolve(&text).await;
            this.update(cx, |v, cx| {
                match found {
                    Ok(s) if not_a_share(&s) => {
                        v.note = Some(format!(
                            "{s} is an index, currency or future: it can't be bought as shares. Its ETF can (e.g. NIFTYBEES.NS, GOLDBEES.NS)."
                        ))
                    }
                    Ok(s) if v.picked.contains(&s) => {
                        v.note = Some(format!("{s} is already in the mix."))
                    }
                    Ok(s) => {
                        v.note = None;
                        v.join(s, cx);
                        v.save(cx);
                    }
                    Err(e) => v.note = Some(e),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn remove(&mut self, symbol: &str, cx: &mut Context<Self>) {
        self.picked.retain(|s| s != symbol);
        self.save(cx);
        self.build_soon(cx);
    }

    /// Builds after a short pause, so typing an amount or adding several doesn't build each time.
    fn build_soon(&mut self, cx: &mut Context<Self>) {
        self._build = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            this.update(cx, |v, cx| v.build(cx)).ok();
        }));
        cx.notify();
    }

    /// The price in rupees, or why there is none.
    fn rupees(&self, symbol: &str) -> Result<f64, String> {
        let Some(Ok(i)) = self.info.get(symbol) else {
            return Err("still loading".into());
        };
        let p = i.price.filter(|p| *p > 0.0).ok_or("no price today")?;
        match i.currency.as_str() {
            "INR" | "" => Ok(p),
            "USD" => self
                .usd_inr
                .map(|fx| p * fx)
                .ok_or_else(|| "no dollar rate yet".into()),
            c => Err(format!(
                "priced in {c}; only rupee and dollar listings are sized"
            )),
        }
    }

    fn build(&mut self, cx: &mut Context<Self>) {
        let budget: f64 = self
            .amount
            .read(cx)
            .value()
            .replace([',', '₹', ' '], "")
            .parse()
            .unwrap_or(0.0);
        // Wait for every holding's price before building.
        if self.picked.iter().any(|s| !self.info.contains_key(s)) {
            return;
        }
        let mut dropped = Vec::new();
        let mut priced: Vec<(String, f64)> = Vec::new();
        for s in &self.picked {
            match self.rupees(s) {
                Ok(p) => priced.push((s.clone(), p)),
                Err(why) => dropped.push((s.clone(), why)),
            }
        }
        if priced.len() < 2 || budget <= 0.0 {
            self.result = Some(Err(
                "Pick at least two holdings with prices, and an amount.".into(),
            ));
            return cx.notify();
        }
        self.busy = true;
        let symbols: Vec<String> = priced.iter().map(|(s, _)| s.clone()).collect();
        let prices: HashMap<String, f64> = priced.into_iter().collect();
        let weighting = self.weighting;
        let own_text = self.own.read(cx).value().to_string();
        self._build = Some(cx.spawn(async move |this, cx| {
            // NIFTY 50 rides along for "your own index against the market" when there is room.
            let mut asked = symbols.clone();
            if asked.len() < gm_domain::analysis::multi::MAX_SYMBOLS {
                asked.push(BENCH.to_string());
            }
            let built = match api::compare(&asked, "5y").await {
                Err(e) => Err(e),
                Ok(c) => (|| {
                    let cmp = c.comparison;
                    // The server leaves out what it couldn't load: size what it compared.
                    for s in &symbols {
                        if !cmp.symbols.contains(s) {
                            dropped.push((s.clone(), "no price history".into()));
                        }
                    }
                    let ix: Vec<usize> = (0..cmp.symbols.len())
                        .filter(|&i| cmp.symbols[i] != BENCH)
                        .collect();
                    let syms: Vec<String> = ix.iter().map(|&i| cmp.symbols[i].clone()).collect();
                    let cov: Vec<Vec<f64>> = ix
                        .iter()
                        .map(|&i| ix.iter().map(|&j| cmp.covariance_annual[i][j]).collect())
                        .collect();
                    let p: Vec<f64> = syms.iter().map(|s| prices[s]).collect();
                    let own = match weighting {
                        Weighting::EqualRisk => None,
                        Weighting::EqualMoney => Some(vec![1.0; syms.len()]),
                        Weighting::Own => Some(own_weights(&own_text, &syms)?),
                    };
                    if let Some(o) = &own {
                        for (s, w) in syms.iter().zip(o) {
                            if *w == 0.0 {
                                dropped.push((s.clone(), "0% in your weights".into()));
                            }
                        }
                    }
                    let alloc = allocate_to(&syms, &p, &cov, budget, own.as_deref());
                    let w: Vec<f64> = syms
                        .iter()
                        .map(|s| {
                            alloc
                                .lines
                                .iter()
                                .find(|l| &l.symbol == s)
                                .map_or(0.0, |l| l.amount / alloc.invested.max(1.0))
                        })
                        .collect();
                    let points: Vec<Vec<f64>> =
                        ix.iter().map(|&i| cmp.rebased[i].values.clone()).collect();
                    let bench = cmp
                        .symbols
                        .iter()
                        .position(|s| s == BENCH)
                        .map(|i| cmp.rebased[i].values.clone());
                    Ok(Built {
                        line: mix_line(&points, &w),
                        bench,
                        risk: None,
                        alloc,
                        dropped,
                    })
                })(),
            };
            // Its real risk: the mix as bought, through the same analysis as Holdings.
            let result = match built {
                Ok(mut b) if !b.alloc.lines.is_empty() => {
                    let body = serde_json::json!({ "holdings": b.alloc.lines.iter()
                        .map(|l| serde_json::json!({ "symbol": l.symbol, "quantity": l.shares }))
                        .collect::<Vec<_>>() });
                    b.risk = api::post("/api/v1/portfolio/analyze", &body).await.ok();
                    Ok(b)
                }
                other => other,
            };
            this.update(cx, |v, cx| {
                v.result = Some(result);
                v.busy = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn name(&self, s: &str) -> String {
        match self.info.get(s) {
            Some(Ok(i)) => i.name.clone(),
            _ => s.to_string(),
        }
    }

    /// Shares and ETFs leaning Buy now today, not already picked.
    fn suggestions(&self) -> Vec<&api::TodayItem> {
        let Some(Ok(items)) = &self.items else {
            return Vec::new();
        };
        items
            .iter()
            .filter(|i| i.error.is_none() && !not_a_share(&i.symbol))
            .filter(|i| !matches!(i.instrument_type.as_deref(), Some("INDEX" | "CURRENCY")))
            .filter(|i| {
                i.lean
                    .as_ref()
                    .is_some_and(|l| l.action == LeanAction::BuyNow)
            })
            .filter(|i| !self.picked.contains(&i.symbol))
            .take(SUGGESTIONS)
            .collect()
    }
}

impl Render for MixView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, border, danger, hover) = (t.muted_foreground, t.border, t.danger, t.list_hover);
        let header = v_flex()
            .gap_1()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Your mix"))
            .child(div().text_sm().text_color(muted).child(
                "Pick up to 10 shares or ETFs and the amount. By default each is sized so it adds the same amount of swing, allowing for how they move together; or choose equal money, or your own %. Bought in whole shares, and each shows what to do with it today. No tested method shows one will beat another, so equal risk is a sensible default, not a forecast.",
            ));

        // The holdings, with a remove button each.
        let chips = h_flex()
            .flex_wrap()
            .gap_2()
            .children(self.picked.iter().enumerate().map(|(i, s)| {
                let gone = s.clone();
                h_flex().gap_1().items_center().child(self.name(s)).child(
                    Button::new(("mix-remove", i))
                        .label("×")
                        .ghost()
                        .compact()
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(&gone, cx))),
                )
            }));
        let controls = h_flex()
            .gap_3()
            .items_center()
            .child(div().w(tokens::INPUT_L).child(Input::new(&self.search)))
            .child(div().child("Amount ₹"))
            .child(div().w(tokens::INPUT_M).child(Input::new(&self.amount)))
            .child(div().text_sm().text_color(muted).child(if self.busy {
                "Working…".to_string()
            } else {
                format!("{} picked", self.picked.len())
            }));
        let weights = h_flex()
            .gap_1()
            .items_center()
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Share the amount by:"),
            )
            .children(
                [
                    (Weighting::EqualRisk, "Equal risk"),
                    (Weighting::EqualMoney, "Equal money"),
                    (Weighting::Own, "My own %"),
                ]
                .map(|(w, label)| {
                    Button::new(SharedString::from(format!("mix-weight-{label}")))
                        .label(label)
                        .compact()
                        .ghost()
                        .selected(self.weighting == w)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.weighting = w;
                            // Start "My own" from the mix as it stands.
                            if w == Weighting::Own
                                && this.own.read(cx).value().trim().is_empty()
                                && let Some(Ok(b)) = &this.result
                            {
                                let text = b
                                    .alloc
                                    .lines
                                    .iter()
                                    .map(|l| format!("{} {:.0}", l.symbol, l.weight * 100.0))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                this.own.update(cx, |s, cx| s.set_value(text, window, cx));
                            }
                            this.build_soon(cx);
                        }))
                }),
            );
        let hits = (!self.hits.is_empty()).then(|| {
            crate::ui::card(cx)
                .w(tokens::INPUT_L)
                .gap_0()
                .p_1()
                .children(self.hits.iter().enumerate().map(|(i, h)| {
                    let sym = h.symbol.clone();
                    h_flex()
                        .id(("mix-hit", i))
                        .test_support()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.search.update(cx, |s, cx| s.set_value("", window, cx));
                            this.hits.clear();
                            if this.picked.len() < MAX_PICKS {
                                this.join(sym.clone(), cx);
                                this.save(cx);
                            }
                            cx.notify();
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
        });
        let suggestions = match &self.items {
            None => div()
                .text_sm()
                .text_color(muted)
                .child("Loading today's suggestions…"),
            Some(Err(e)) => div()
                .text_sm()
                .text_color(muted)
                .child(SharedString::from(format!("No suggestions just now: {e}"))),
            Some(Ok(_)) => {
                let s = self.suggestions();
                if s.is_empty() {
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child("No share on today's list leans Buy now.")
                } else {
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .child("Leaning Buy now today (not a proven edge; click to add):"),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap_1()
                                .children(s.into_iter().map(|i| {
                                    let sym = i.symbol.clone();
                                    Button::new(SharedString::from(format!("suggest-{sym}")))
                                        .label(i.name.clone().unwrap_or_else(|| sym.clone()))
                                        .compact()
                                        .outline()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.picked.len() < MAX_PICKS {
                                                this.join(sym.clone(), cx);
                                                this.save(cx);
                                            }
                                            cx.notify();
                                        }))
                                })),
                        )
                }
            }
        };

        let result = match &self.result {
            None => div().mt_4().text_color(muted).child("Building the mix…"),
            Some(Err(e)) => {
                crate::ready(window, cx, "mix");
                div()
                    .mt_4()
                    .text_color(danger)
                    .child(SharedString::from(e.clone()))
            }
            Some(Ok(b)) => {
                crate::ready(window, cx, "mix");
                let a = &b.alloc;
                let grew = b.line.last().copied();
                let rows = a.lines.iter().enumerate().map(|(i, l)| {
                    let info = self.info.get(&l.symbol).and_then(|r| r.as_ref().ok());
                    let lean = info.and_then(|i| i.lean.as_ref());
                    v_flex()
                        .py_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .child(
                                    div()
                                        .w(tokens::COL_WIDE)
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(self.name(&l.symbol)),
                                )
                                .child(div().w(tokens::COL_ACTION).text_sm().children(lean.map(
                                    |l| {
                                        v_flex()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(tokens::ink(
                                                        tokens::lean_color(l.action, cx),
                                                        cx,
                                                    ))
                                                    .child(format!(
                                                        "{}{}",
                                                        crate::ui::lean_label(l.action, l.proven),
                                                        if l.action == LeanAction::Avoid {
                                                            " · think again"
                                                        } else {
                                                            ""
                                                        }
                                                    )),
                                            )
                                            // When to sell (0.23).
                                            .children(l.exit.as_ref().map(|e| {
                                                div()
                                                    .text_xs()
                                                    .child(crate::ui::exit_short(l.action, e))
                                            }))
                                    },
                                )))
                                .child(div().w(tokens::SPARK_W).children(
                                    info.map(|i| crate::ui::sparkline(&i.spark, false, cx)),
                                ))
                                .child(
                                    div()
                                        .w(tokens::COL_NUM)
                                        .text_right()
                                        .child(format!("{} sh", l.shares)),
                                )
                                .child(
                                    div()
                                        .w(tokens::COL_MONEY)
                                        .text_right()
                                        .child(fmt::money(l.amount, "INR")),
                                )
                                .child(
                                    // The share of the amount, as a bar.
                                    div().w(tokens::COL_MONEY).child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                div()
                                                    .h(tokens::SWATCH)
                                                    .w(relative(
                                                        l.weight.clamp(0.02, 1.0) as f32 * 0.7,
                                                    ))
                                                    .rounded_sm()
                                                    .bg(tokens::series(i, cx)),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .child(format!("{:.0}%", l.weight * 100.0)),
                                            ),
                                    ),
                                ),
                        )
                        .children(lean.and_then(|l| {
                            l.driver.as_ref().map(|d| {
                                crate::ui::news_reason(("mix-news", i), d, l.news_driven, cx)
                            })
                        }))
                });
                let mut out = v_flex()
                    .mt_4()
                    .gap_2()
                    .when(self.busy, |d| d.opacity(tokens::STALE_OPACITY))
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
                        "Buy these: {} invested, {} left in cash",
                        fmt::money(a.invested, "INR"),
                        fmt::money(a.cash_left, "INR")
                    )))
                    .child(v_flex().children(rows))
                    .child(div().child(format!(
                        "Together they swing about {:.0}% a year, against {:.0}% for the same money in each alone: {:.0}% less.",
                        a.vol_annual * 100.0,
                        a.vol_alone_avg * 100.0,
                        (1.0 - a.vol_annual / a.vol_alone_avg.max(1e-9)) * 100.0,
                    )))
                    .children(b.risk.as_ref().map(|r| {
                        // The same history-based lines as Holdings (no normal-curve guess).
                        v_flex().children(
                            crate::holdings::summary(r)
                                .into_iter()
                                .skip(2)
                                .map(|l| div().child(l)),
                        )
                    }));
                if let Some(g) = grew {
                    let vs = b
                        .bench
                        .as_ref()
                        .and_then(|n| n.last())
                        .map(|n| format!(" NIFTY 50 over the same days: ₹{n:.0}."));
                    out = out.child(
                        crate::ui::card(cx)
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                "Your own index: ₹100 in this mix five years ago would be about ₹{g:.0} now (prices only, before costs and dividends).{}",
                                vs.unwrap_or_default()
                            )))
                            .child(crate::ui::sparkline(&b.line, true, cx))
                            .children(b.bench.as_ref().map(|n| {
                                v_flex()
                                    .child(div().text_xs().text_color(muted).child("NIFTY 50"))
                                    .child(crate::ui::sparkline(n, true, cx))
                            }))
                            .child(div().text_sm().text_color(muted).child(
                                "The past, held at today's shares of the amount. Not a forecast.",
                            )),
                    );
                }
                if !a.too_dear.is_empty() {
                    out = out.child(div().text_sm().text_color(muted).child(format!(
                        "Left out because one share costs more than its part of this amount: {}. A larger amount includes them.",
                        a.too_dear.iter().map(|(s, p)| format!("{} ({})", self.name(s), fmt::money(*p, "INR"))).collect::<Vec<_>>().join(", ")
                    )));
                }
                if !b.dropped.is_empty() {
                    out = out.child(div().text_sm().text_color(muted).child(format!(
                            "Left out: {}.",
                            b.dropped
                                .iter()
                                .map(|(s, why)| format!("{} ({why})", self.name(s)))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )));
                }
                out
            }
        };
        v_flex()
            .w_full()
            .gap_3()
            .child(header)
            .child(chips)
            .child(controls)
            .child(weights)
            .children((self.weighting == Weighting::Own).then(|| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().w(tokens::INPUT_L).child(Input::new(&self.own)))
                    .child(div().text_sm().text_color(muted).child(
                        "Your % for each (they needn't add to 100; a holding left out gets none).",
                    ))
            }))
            .children(hits)
            .children(
                self.note
                    .clone()
                    .map(|n| div().text_sm().text_color(muted).child(n)),
            )
            .child(suggestions)
            .child(result)
            .child(div().mt_6().text_sm().text_color(cx.theme().muted_foreground).child(
                "What you already own, with its risk, a hedge and what to do with each: Holdings, in the sidebar.",
            ))
    }
}

use gpui_kit::prelude::FluentBuilder as _;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shares_and_etfs_can_be_bought_and_the_mix_line_weights_them() {
        assert!(not_a_share("^NSEI") && not_a_share("GC=F") && not_a_share("INR=X"));
        assert!(!not_a_share("GOLDBEES.NS") && !not_a_share("AAPL"));
        let line = mix_line(&[vec![100.0, 100.0], vec![120.0, 90.0]], &[0.5, 0.5]);
        assert_eq!(line, vec![100.0, 105.0]);
        // My own weights change the line.
        let syms = vec!["RELIANCE.NS".to_string(), "GOLDBEES.NS".to_string()];
        let w = own_weights("reliance 75, GOLDBEES.NS 25", &syms).unwrap();
        assert_eq!(w, vec![75.0, 25.0]);
        let mine = mix_line(&[vec![100.0, 100.0], vec![120.0, 90.0]], &[0.75, 0.25]);
        assert_ne!(mine, line);
        assert_eq!(
            own_weights("INFY 10", &syms).unwrap_err(),
            "None of the % you typed names a holding in the mix."
        );
        assert!(
            own_weights("RELIANCE", &syms)
                .unwrap_err()
                .contains("like RELIANCE.NS 40")
        );
    }
}
