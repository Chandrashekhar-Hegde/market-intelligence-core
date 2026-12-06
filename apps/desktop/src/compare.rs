//! Compare two to ten instruments from any exchange on the days they all traded: which grew
//! more, which is bumpier, how deep they fell, whether they move together, and what holding
//! them all in equal amounts would do to the swing. The full maths is one click away.
use std::{cell::Cell, collections::HashMap, rc::Rc};

use gm_domain::analysis::lean::Action as LeanAction;
use gpui_kit::component::{
    ActiveTheme as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Bounds, ContentMask, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _,
    PathBuilder, PinchEvent, Pixels, Render, ScrollEvent, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, canvas, div,
    fill, point, prelude::FluentBuilder as _,
};

use crate::{api, fmt, tokens};

const RANGES: [&str; 4] = ["1y", "2y", "5y", "10y"];
/// The server compares at most ten at once.
const MAX: usize = 10;
/// Pairs described in words under the table.
const PAIRS_IN_WORDS: usize = 6;
/// Mixing "cuts the swing" only when it cuts it by more than this share.
const MEANINGFUL_CUT: f64 = 0.02;
/// Matches offered under the add box while typing.
const HITS: usize = 6;
/// Typing pause before asking for matches.
const TYPING_PAUSE: std::time::Duration = std::time::Duration::from_millis(300);
/// Room above and below the drawn lines, as a share of their range.
const Y_PAD: f64 = 0.05;

#[derive(Clone, Copy, PartialEq)]
enum Matrix {
    Weekly,
    Daily,
    Rank,
}

pub struct CompareView {
    symbols: Vec<String>,
    range: &'static str,
    add: Entity<InputState>,
    data: Option<Result<api::Compared, String>>,
    /// Each one's lean, news and sparkline (the Instrument screen's answer), as they arrive.
    cards: HashMap<String, Result<api::Summary, String>>,
    /// Matches for what is being typed in the add box.
    hits: Vec<api::Hit>,
    _hits_task: Option<Task<()>>,
    matrix: Matrix,
    show_maths: bool,
    hover: Option<f32>,
    /// The days shown, [start, end) of the rebased points; None shows them all.
    window: Option<(usize, usize)>,
    drag: Option<(f32, usize, usize)>,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    /// A new comparison is on its way: the old one stays on screen, dimmed, so the page
    /// doesn't collapse and jump.
    loading: bool,
    /// What the status line says about the last add (looking it up, or why it failed); an add
    /// never replaces the comparison on screen.
    note: Option<(String, bool)>,
    _task: Option<Task<()>>,
    /// Looking up a name to add: its own task, so a comparison reload never cancels it.
    _add_task: Option<Task<()>>,
}

/// "move closely together" and the like, from a correlation.
pub fn correlation_words(rho: f64) -> String {
    let r = rho.abs();
    let strength = match r {
        r if r >= 0.8 => "very closely",
        r if r >= 0.6 => "closely",
        r if r >= 0.4 => "somewhat",
        r if r >= 0.2 => "loosely",
        _ => return "move independently of each other".into(),
    };
    if rho > 0.0 {
        format!("move {strength} together")
    } else {
        format!("move {strength} in opposite directions")
    }
}

/// The yearly swing of an equal-amount mix against a typical one alone, and the share it cuts.
pub fn equal_mix(cov: &[Vec<f64>]) -> Option<(f64, f64, f64)> {
    let n = cov.len();
    if n < 2 {
        return None;
    }
    let w = 1.0 / n as f64;
    let variance: f64 = cov.iter().flatten().map(|c| w * w * c).sum();
    let alone = cov
        .iter()
        .enumerate()
        .map(|(i, row)| row[i].max(0.0).sqrt())
        .sum::<f64>()
        / n as f64;
    let mix = variance.max(0.0).sqrt();
    (alone > 0.0).then_some((mix, alone, 1.0 - mix / alone))
}

impl CompareView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let add =
            cx.new(|cx| InputState::new(window, cx).placeholder("Add: name or symbol, then Enter"));
        cx.subscribe_in(
            &add,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if let InputEvent::Change = event {
                    let text = state.read(cx).value().trim().to_string();
                    this.suggest(text, cx);
                }
                if let InputEvent::PressEnter { .. } = event {
                    // The browser can deliver one Enter twice; the second finds the box already
                    // cleared, and must not replace (and so cancel) the first's lookup.
                    let text = state.read(cx).value().trim().to_string();
                    if text.is_empty() {
                        return;
                    }
                    state.update(cx, |s, cx| s.set_value("", window, cx));
                    this.add(text, cx);
                }
            },
        )
        .detach();
        let mut v = Self {
            symbols: Some(crate::settings::get(cx).compare.clone())
                .filter(|s| s.len() >= 2)
                .unwrap_or_else(|| {
                    ["RELIANCE.NS", "TCS.NS", "^NSEI"]
                        .map(String::from)
                        .to_vec()
                }),
            range: "5y",
            add,
            data: None,
            cards: HashMap::new(),
            hits: Vec::new(),
            _hits_task: None,
            matrix: Matrix::Daily,
            show_maths: false,
            hover: None,
            window: None,
            loading: false,
            note: None,
            _add_task: None,
            drag: None,
            bounds: Rc::default(),
            _task: None,
        };
        v.load(cx);
        v
    }

    fn save_picks(&self, cx: &mut Context<Self>) {
        let picks = self.symbols.clone();
        crate::settings::update(cx, |p| p.compare = picks);
    }

    /// Matches for the text being typed, after a short pause.
    fn suggest(&mut self, text: String, cx: &mut Context<Self>) {
        if text.chars().count() < 2 {
            self.hits.clear();
            self._hits_task = None;
            return cx.notify();
        }
        self._hits_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let found = api::search(&text, None).await;
            this.update(cx, |v, cx| {
                v.hits = found
                    .map(|f| f.results.into_iter().take(HITS).collect())
                    .unwrap_or_default();
                cx.notify();
            })
            .ok();
        }));
    }

    fn add(&mut self, text: String, cx: &mut Context<Self>) {
        self.hits.clear();
        self._hits_task = None;
        if self.symbols.len() >= MAX {
            self.note = Some((format!("Up to {MAX} instruments: remove one first."), true));
            return cx.notify();
        }
        self.note = Some((format!("Looking up “{text}”…"), false));
        cx.notify();
        self._add_task = Some(cx.spawn(async move |this, cx| {
            // A symbol joins only once its prices load: a wrong one never becomes a chip that
            // fails every comparison after it.
            let found = match api::resolve(&text).await {
                Ok(s) => match api::spark(&s).await {
                    Ok(p) if p.len() > 1 => Ok(s),
                    Ok(_) => Err(format!("{s} has no recent prices.")),
                    Err(e) => Err(format!("Couldn't open {s}: {e}")),
                },
                Err(e) => Err(e),
            };
            this.update(cx, |v, cx| {
                match found {
                    Ok(s) if !v.symbols.contains(&s) => {
                        v.note = None;
                        v.symbols.push(s);
                        v.save_picks(cx);
                        v.load(cx);
                    }
                    Ok(s) => v.note = Some((format!("{s} is already compared."), false)),
                    // Said in the status line; the comparison on screen stays.
                    Err(e) => v.note = Some((e, true)),
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.window = None;
        self.note = None;
        cx.notify();
        if self.symbols.len() < 2 {
            self.data = None;
            return;
        }
        self.loading = true;
        let (symbols, range) = (self.symbols.clone(), self.range);
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = api::compare(&symbols, range).await;
            let ok = result.is_ok();
            this.update(cx, |v, cx| {
                if let Ok(c) = &result {
                    // Instruments in different time zones close hours apart: weekly first.
                    let apart = c.notes.iter().any(|n| n.contains("different times"));
                    v.matrix = if apart { Matrix::Weekly } else { Matrix::Daily };
                }
                // A failed reload keeps the comparison on screen and says why.
                match result {
                    Ok(c) => v.data = Some(Ok(c)),
                    Err(e) if matches!(v.data, Some(Ok(_))) => v.note = Some((e, true)),
                    Err(e) => v.data = Some(Err(e)),
                }
                v.loading = false;
                cx.notify();
            })
            .ok();
            // Each one's lean, news and sparkline, all asked at once and shown as they arrive
            // (cached on the server).
            if ok {
                use futures::StreamExt as _;
                let mut pending: futures::stream::FuturesUnordered<_> = symbols
                    .into_iter()
                    .filter(|s| {
                        !this
                            .read_with(cx, |v, _| v.cards.contains_key(s))
                            .unwrap_or(true)
                    })
                    .map(|s| async move {
                        let got = api::summary(&s).await;
                        (s, got)
                    })
                    .collect();
                while let Some((s, got)) = pending.next().await {
                    if this
                        .update(cx, |v, cx| {
                            v.cards.insert(s, got);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }));
    }

    /// Where a pointer is across the chart, 0 at the left edge and 1 at the right.
    fn across(&self, x: Pixels) -> f32 {
        let b = self.bounds.get();
        let w = f32::from(b.size.width).max(1.0);
        ((f32::from(x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0)
    }

    fn zoom(&mut self, dy: f32, x: Pixels, all: usize, cx: &mut Context<Self>) {
        let (s, e) = self.window.unwrap_or((0, all));
        let f = self.across(x);
        self.window = Some(crate::chart::zoom_window(s, e, all, dy, f));
        cx.notify();
    }

    /// The + / − buttons: zoom around the latest day.
    fn step(&mut self, dy: f32, all: usize, cx: &mut Context<Self>) {
        let (s, e) = self.window.unwrap_or((0, all));
        self.window = Some(crate::chart::zoom_window(s, e, all, dy, 1.0));
        cx.notify();
    }

    fn name<'a>(&self, c: &'a api::Compared, symbol: &'a str) -> &'a str {
        c.names
            .iter()
            .find(|(s, _)| s == symbol)
            .map_or(symbol, |(_, n)| n.as_str())
    }
}

impl Render for CompareView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, danger) = (t.muted_foreground, t.danger);
        let chips = h_flex()
            .flex_wrap()
            .gap_2()
            .children(self.symbols.iter().enumerate().map(|(i, s)| {
                let gone = s.clone();
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .size(tokens::SWATCH)
                            .rounded_full()
                            .bg(tokens::series(i, cx)),
                    )
                    .child(s.clone())
                    .child(
                        Button::new(("remove", i))
                            .label("×")
                            .ghost()
                            .compact()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.symbols.retain(|x| *x != gone);
                                this.save_picks(cx);
                                this.load(cx);
                            })),
                    )
            }));
        let controls = h_flex()
            .gap_2()
            .items_center()
            .child(div().w(tokens::INPUT_L).child(Input::new(&self.add)))
            .children(RANGES.map(|r| {
                Button::new(r)
                    .label(r)
                    .ghost()
                    .compact()
                    .selected(self.range == r)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.range = r;
                        this.load(cx);
                    }))
            }));
        let head = v_flex()
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Compare"))
            .child(div().text_color(muted).child(
                "Which did better, which is riskier, and do they move together? Two to ten instruments from any exchange, on the days they all traded.",
            ))
            .child(chips)
            .child(controls)
            .children((!self.hits.is_empty()).then(|| {
                let hover = cx.theme().list_hover;
                crate::ui::card(cx)
                    .w(tokens::INPUT_L)
                    .gap_0()
                    .p_1()
                    .children(self.hits.iter().enumerate().map(|(i, h)| {
                        let sym = h.symbol.clone();
                        h_flex()
                            .id(("hit", i))
                            .test_support()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |st| st.bg(hover))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.add
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.add(sym.clone(), cx);
                            }))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(h.symbol.clone()))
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
            }))
            .child(
                div()
                    .id("compare-status")
                    .test_support()
                    .h(tokens::STATUS_H)
                    .text_sm()
                    .text_color(muted)
                    .when_some(self.note.as_ref().filter(|(_, bad)| *bad), |d, _| {
                        d.text_color(danger)
                    })
                    .child(match (&self.note, self.loading && self.data.is_some()) {
                        (Some((n, _)), _) => n.clone(),
                        (None, true) => format!("Aligning {} price histories…", self.symbols.len()),
                        (None, false) => String::new(),
                    }),
            );
        let page = v_flex().w_full().gap_4().child(head);
        let c = match &self.data {
            _ if self.symbols.len() < 2 => {
                return page.child(
                    div()
                        .text_color(muted)
                        .child("Pick at least two instruments to compare."),
                );
            }
            None => {
                return page.child(
                    div()
                        .text_color(muted)
                        .child(format!("Aligning {} price histories…", self.symbols.len())),
                );
            }
            Some(Err(e)) => {
                return page.child(
                    div()
                        .text_color(danger)
                        .child(SharedString::from(e.clone())),
                );
            }
            Some(Ok(c)) => c.clone(),
        };
        // Screenshots wait for every row's call too.
        if self.cards.len() >= self.symbols.len() {
            crate::ready(window, cx, "compare");
        }
        let cmp = &c.comparison;
        let years = ((cmp.last_date - cmp.first_date).num_days() as f64 / 365.25)
            .round()
            .max(1.0);

        // Side by side.
        let by_vol = {
            let mut v: Vec<_> = cmp.performance.iter().collect();
            v.sort_by(|a, b| a.annual_vol.total_cmp(&b.annual_vol));
            v
        };
        let calmest = (by_vol.len() > 1 && by_vol[0].annual_vol < by_vol[1].annual_vol)
            .then(|| by_vol[0].symbol.clone());
        let bumpiest = (by_vol.len() > 1
            && by_vol[by_vol.len() - 1].annual_vol > by_vol[by_vol.len() - 2].annual_vol)
            .then(|| by_vol[by_vol.len() - 1].symbol.clone());
        let col = |w, s: String| div().w(w).flex_none().child(s);
        let header = h_flex()
            .gap_3()
            .text_sm()
            .text_color(muted)
            .child(div().flex_1().min_w_0().child("Instrument"))
            .child(col(tokens::COL_NUM_L, "Grew a year".into()))
            .child(col(tokens::COL_LABEL, "How bumpy".into()))
            .child(col(tokens::COL_NUM, "Worst fall".into()))
            .child(col(tokens::COL_NUM_L, "What to do".into()));
        let rows = cmp.performance.iter().map(|p| {
            let tag = if Some(&p.symbol) == calmest.as_ref() {
                " · calmest"
            } else if Some(&p.symbol) == bumpiest.as_ref() {
                " · bumpiest"
            } else {
                ""
            };
            let call = match self.cards.get(&p.symbol) {
                Some(Ok(api::Summary { lean: Some(l), .. })) => div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens::ink(tokens::lean_color(l.action, cx), cx))
                    .child(crate::ui::lean_label(l.action, l.proven)),
                Some(_) => div().child("—"),
                None => div().text_color(muted).child("…"),
            };
            h_flex()
                .gap_3()
                .py_1()
                // The symbol here; full names are in the sentences below.
                .child(div().flex_1().min_w_0().truncate().child(p.symbol.clone()))
                .child(col(tokens::COL_NUM_L, fmt::pct(p.annual_return)))
                .child(col(
                    tokens::COL_LABEL,
                    format!("{:.0}% a year{tag}", p.annual_vol * 100.0),
                ))
                .child(col(
                    tokens::COL_NUM,
                    format!("−{:.0}%", p.max_drawdown * 100.0),
                ))
                .child(h_flex().w(tokens::COL_NUM_L).flex_none().child(call))
        });
        // Narrow enough for a panel beside the news desk: the name gives way first.
        let side = v_flex().child(header).children(rows);

        // In words.
        let mut by_ret: Vec<_> = cmp.performance.iter().collect();
        by_ret.sort_by(|a, b| b.annual_return.total_cmp(&a.annual_return));
        let mut words = Vec::new();
        if let (Some(top), Some(low)) = (by_ret.first(), by_ret.last())
            && top.symbol != low.symbol
        {
            words.push(format!(
                "{} grew the most ({} a year); {} the least ({}).",
                self.name(&c, &top.symbol),
                fmt::pct(top.annual_return),
                self.name(&c, &low.symbol),
                fmt::pct(low.annual_return)
            ));
        }
        if let Some(fall) = cmp
            .performance
            .iter()
            .max_by(|a, b| a.max_drawdown.total_cmp(&b.max_drawdown))
        {
            words.push(format!(
                "The deepest fall was {}'s: −{:.0}% from a high at its worst.",
                self.name(&c, &fall.symbol),
                fall.max_drawdown * 100.0
            ));
        }
        let weekly = self.matrix == Matrix::Weekly;
        for pair in cmp.pairs.iter().take(PAIRS_IN_WORDS) {
            let rho = if weekly {
                pair.correlation_weekly
            } else {
                pair.correlation_daily
            };
            words.push(format!(
                "{} and {} {} (correlation {rho:.2}).",
                self.name(&c, &pair.a),
                self.name(&c, &pair.b),
                correlation_words(rho)
            ));
        }
        if let Some((mix, alone, cut)) = equal_mix(&cmp.covariance_annual) {
            words.push(format!(
                "Holding all {} in equal amounts swings about {:.0}% a year, against {:.0}% for a typical one alone: {}",
                cmp.symbols.len(),
                mix * 100.0,
                alone * 100.0,
                if cut > MEANINGFUL_CUT {
                    format!("mixing them cuts the swing by about {:.0}%.", cut * 100.0)
                } else {
                    "mixing them barely reduces the swing, because they move together.".into()
                }
            ));
        }

        // How each one grew: ₹100 put in on the first common day.
        let all = cmp.rebased.len();
        let (from, to) = self.window.unwrap_or((0, all));
        let shown = &cmp.rebased[from.min(all)..to.min(all)];
        let series: Vec<Vec<f64>> = (0..cmp.symbols.len())
            .map(|i| {
                shown
                    .iter()
                    .map(|p| p.values.get(i).copied().unwrap_or(100.0))
                    .collect()
            })
            .collect();
        let colors: Vec<_> = (0..series.len()).map(|i| tokens::series(i, cx)).collect();
        let (lo, hi) = series
            .iter()
            .flatten()
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let pad = (hi - lo).max(1e-6) * Y_PAD;
        let (lo, hi) = (lo - pad, hi + pad);
        let n = shown.len().max(2);
        let hover_ix = self
            .hover
            .map(|f| ((f * (n - 1) as f32).round() as usize).min(n - 1));
        // The day under the pointer, snapped to a trading day: each one's ₹100 and its change.
        let readout = hover_ix
            .and_then(|i| shown.get(i))
            .map(|p| {
                format!(
                    "{}: {}",
                    p.date.format("%-d %b %Y"),
                    cmp.symbols
                        .iter()
                        .zip(&p.values)
                        .map(|(s, v)| format!("{} ₹{v:.0} ({})", self.name(&c, s), fmt::pct(v / 100.0 - 1.0)))
                        .collect::<Vec<_>>()
                        .join(" · ")
                )
            })
            .unwrap_or_else(|| "Hover over the chart to read any day · Ctrl/⌘ + scroll or pinch to zoom · drag to move.".into());
        let (bounds, track) = (Rc::clone(&self.bounds), cx.theme().border);
        let lines = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                    let at = |i: usize, v: f64| {
                        point(
                            b.origin.x + b.size.width * (i as f32 / (n - 1) as f32),
                            b.origin.y + b.size.height * ((hi - v) / (hi - lo)) as f32,
                        )
                    };
                    // ₹100: where each line started.
                    let mut base = PathBuilder::stroke(tokens::LINE_THIN);
                    base.move_to(at(0, 100.0));
                    base.line_to(at(n - 1, 100.0));
                    if let Ok(p) = base.build() {
                        window.paint_path(p, track);
                    }
                    for (s, color) in series.iter().zip(&colors) {
                        let mut path = PathBuilder::stroke(tokens::LINE_BOLD);
                        path.move_to(at(0, s[0]));
                        s.iter()
                            .enumerate()
                            .skip(1)
                            .for_each(|(i, v)| path.line_to(at(i, *v)));
                        if let Ok(p) = path.build() {
                            window.paint_path(p, *color);
                        }
                    }
                    // Snapped to the nearest trading day, with a dot on each line.
                    if let Some(i) = hover_ix {
                        let x = at(i, hi).x;
                        let mut cursor = PathBuilder::stroke(tokens::LINE_THIN);
                        cursor.move_to(point(x, b.origin.y));
                        cursor.line_to(point(x, b.origin.y + b.size.height));
                        if let Ok(p) = cursor.build() {
                            window.paint_path(p, track);
                        }
                        let r = tokens::DOT / 2.0;
                        for (s, color) in series.iter().zip(&colors) {
                            let c = at(i, s[i]);
                            window.paint_quad(
                                fill(
                                    Bounds::from_corners(
                                        point(c.x - r, c.y - r),
                                        point(c.x + r, c.y + r),
                                    ),
                                    *color,
                                )
                                .corner_radii(tokens::DOT),
                            );
                        }
                    }
                });
            },
        )
        .size_full();
        let legend =
            h_flex()
                .flex_wrap()
                .gap_x_4()
                .text_sm()
                .children(cmp.symbols.iter().enumerate().map(|(i, s)| {
                    let end = cmp
                        .rebased
                        .last()
                        .and_then(|p| p.values.get(i))
                        .copied()
                        .unwrap_or(100.0);
                    h_flex()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .size(tokens::SWATCH)
                                .rounded_full()
                                .bg(tokens::series(i, cx)),
                        )
                        .child(format!("{} ₹{end:.0}", self.name(&c, s)))
                }));
        let chart = v_flex()
            .gap_1()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child("How each one grew"),
                    )
                    .child(crate::chart::zoom_buttons(
                        "compare-zoom",
                        cx,
                        move |v, cx| v.step(-crate::chart::ZOOM_STEP, all, cx),
                        move |v, cx| v.step(crate::chart::ZOOM_STEP, all, cx),
                        |v, cx| {
                            v.window = None;
                            cx.notify();
                        },
                    )),
            )
            .child(div().text_sm().text_color(muted).child(format!(
                "₹100 (or 100 in its own currency) put in on {}, dividends included.",
                cmp.first_date
            )))
            .child(legend)
            .child(div().text_sm().text_color(muted).child(readout))
            .child(
                div()
                    .id("compare-chart")
                    .test_support()
                    .w_full()
                    .h(tokens::PRICE_CHART_H)
                    .cursor_grab()
                    .child(lines)
                    // Ctrl/⌘ + wheel or a pinch zooms around the pointer, drag moves through time;
                    // a plain wheel scrolls the page.
                    .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                        let Some(dy) = crate::chart::zoom_request(ev) else {
                            return;
                        };
                        cx.stop_propagation();
                        this.zoom(dy, ev.position.x, all, cx);
                    }))
                    .on_pinch(cx.listener(move |this, ev: &PinchEvent, _, cx| {
                        cx.stop_propagation();
                        this.zoom(crate::chart::pinch_out_by(ev), ev.position.x, all, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, _| {
                            let (s, e) = this.window.unwrap_or((0, all));
                            this.drag = Some((f32::from(ev.position.x), s, e));
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                        if let Some((x0, s0, e0)) = this.drag.filter(|_| ev.dragging()) {
                            cx.stop_propagation();
                            let w = f32::from(this.bounds.get().size.width).max(1.0);
                            this.window = Some(crate::chart::pan_window(
                                s0,
                                e0,
                                all,
                                (f32::from(ev.position.x) - x0) / w,
                            ));
                        }
                        this.hover = Some(this.across(ev.position.x));
                        cx.notify();
                    }))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !hovered {
                            this.hover = None;
                            cx.notify();
                        }
                    })),
            );

        let mut body = v_flex()
            .w_full()
            .gap_4()
            .when(self.loading, |d| d.opacity(tokens::STALE_OPACITY))
            // What is being compared, in one line (0.23).
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!(
                "₹100 put in each on {}: which grew more, which fell less, and do they move together?",
                cmp.first_date.format("%-d %b %Y")
            )))
            .child(div().text_sm().text_color(muted).child(format!(
                "Over the last {years:.0} year{} ({} trading days all of them traded).",
                if years == 1.0 { "" } else { "s" },
                cmp.n_common_days
            )))
            .children(self.pick(&c))
            .child(self.company_cards(&c, cx))
            .child(div().font_weight(FontWeight::BOLD).child("Side by side"))
            .child(side)
            .child(v_flex().gap_1().children(words.into_iter().map(|w| div().child(format!("• {w}")))))
            .child(div().text_sm().text_color(muted).child(
                "Past growth is not a forecast. \"What to do\" is each one's own answer on the Instrument screen, today's news included.",
            ))
            .child(chart)
            .children(self.together(&c, cx))
            .child(
                Button::new("compare-maths")
                    .label(if self.show_maths { "Hide how this is worked out" } else { "How this is worked out" })
                    .outline()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_maths = !this.show_maths;
                        cx.notify();
                    })),
            );
        if self.show_maths {
            body = body.child(self.maths(&c, cx));
        }
        page.child(body)
    }
}

impl CompareView {
    /// "Do they still move together?": each pair's correlation over the trailing quarter, week
    /// by week, so a pair that used to move together and stopped shows it (0.23).
    fn together(&self, c: &api::Compared, cx: &mut Context<Self>) -> Option<gpui_kit::Div> {
        let muted = cx.theme().muted_foreground;
        let pairs = &c.comparison.rolling_correlation;
        if pairs.is_empty() {
            return None;
        }
        Some(
            v_flex()
                .gap_1()
                .child(div().font_weight(FontWeight::BOLD).child("Do they still move together?"))
                .child(div().text_sm().text_color(muted).child(
                    "How alike each pair's daily moves were over the past 3 months, week by week: near 1 they rise and fall together, near 0 they are unrelated. A pair that stops moving together protects you less when you hold both.",
                ))
                .children(pairs.iter().take(6).map(|p| {
                    let rho: Vec<f64> = p.points.iter().map(|(_, r)| *r).collect();
                    let (lo, hi) = rho
                        .iter()
                        .fold((f64::MAX, f64::MIN), |(l, h), r| (l.min(*r), h.max(*r)));
                    let now = rho.last().copied().unwrap_or(0.0);
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(div().w(tokens::SPARK_W).children(
                            (rho.len() >= 2).then(|| crate::ui::sparkline(&rho, false, cx)),
                        ))
                        .child(div().flex_1().min_w_0().text_sm().child(format!(
                            "{} and {}: {} now ({now:.2}); between {lo:.2} and {hi:.2} over the period.",
                            self.name(c, &p.a),
                            self.name(c, &p.b),
                            correlation_words(now)
                        )))
                })),
        )
    }

    /// One card per instrument: what to do today and why (news included), its month, and its
    /// record over the comparison.
    fn company_cards(&self, c: &api::Compared, cx: &mut Context<Self>) -> gpui_kit::Div {
        let muted = cx.theme().muted_foreground;
        h_flex().flex_wrap().items_start().gap_3().children(
            c.comparison.performance.iter().enumerate().map(|(i, p)| {
                let card = crate::ui::card(cx).w(tokens::CARD_W).child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .size(tokens::SWATCH)
                                .rounded_full()
                                .bg(tokens::series(i, cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(self.name(c, &p.symbol).to_string()),
                        ),
                );
                let card = match self.cards.get(&p.symbol) {
                    Some(Ok(sm)) => card
                        .children(sm.lean.as_ref().map(|l| {
                            v_flex()
                                .gap_1()
                                .child(
                                    h_flex().child(crate::ui::lean_badge(l.action, l.proven, cx)),
                                )
                                .children(l.exit.as_ref().map(|e| {
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(crate::ui::exit_line(l.action, e, &sm.currency))
                                }))
                                .child(div().text_sm().child(l.headline.clone()))
                                .children(l.driver.as_ref().map(|d| {
                                    crate::ui::news_reason(("cmp-news", i), d, l.news_driven, cx)
                                }))
                        }))
                        .child(crate::ui::sparkline(&sm.spark, false, cx)),
                    Some(Err(e)) => card.child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child(SharedString::from(e.clone())),
                    ),
                    None => card.child(
                        div()
                            .text_sm()
                            .text_color(muted)
                            .child("Reading today's answer…"),
                    ),
                };
                card.child(div().text_sm().text_color(muted).child(format!(
                    "{} a year · swings {:.0}% a year · worst fall −{:.0}%",
                    fmt::pct(p.annual_return),
                    p.annual_vol * 100.0,
                    p.max_drawdown * 100.0
                )))
            }),
        )
    }

    /// Which one to pick today: the best lean, then the shallower worst fall. Says plainly when
    /// none is a proven call.
    fn pick(&self, c: &api::Compared) -> Option<gpui_kit::Div> {
        let rank = |a: LeanAction| match a {
            LeanAction::BuyNow => 0,
            LeanAction::Wait => 1,
            LeanAction::Avoid => 2,
        };
        let mut scored: Vec<_> = c
            .comparison
            .performance
            .iter()
            .filter_map(|p| match self.cards.get(&p.symbol) {
                Some(Ok(api::Summary { lean: Some(l), .. })) => Some((p, l)),
                _ => None,
            })
            .collect();
        if scored.len() < 2 {
            return None;
        }
        scored.sort_by(|a, b| {
            rank(a.1.action)
                .cmp(&rank(b.1.action))
                .then(a.0.max_drawdown.total_cmp(&b.0.max_drawdown))
        });
        let (p, l) = scored[0];
        let name = self.name(c, &p.symbol);
        let text = match l.action {
            LeanAction::Avoid => {
                "None of these is worth buying today: every one leans Avoid.".to_string()
            }
            LeanAction::Wait if scored.iter().all(|s| s.1.action != LeanAction::BuyNow) => format!(
                "None leans Buy now today. If you must pick one, {name}: it waits like the rest but fell least at its worst (−{:.0}%).",
                p.max_drawdown * 100.0
            ),
            _ => {
                let buys = scored
                    .iter()
                    .filter(|s| s.1.action == LeanAction::BuyNow)
                    .count();
                format!(
                    "Today's pick: {name}. {}{}",
                    if buys == 1 {
                        "It is the only one that leans Buy now.".to_string()
                    } else {
                        format!(
                            "Of the {buys} that lean Buy now, it fell least at its worst (−{:.0}%).",
                            p.max_drawdown * 100.0
                        )
                    },
                    if l.proven {
                        ""
                    } else {
                        " Not a proven edge: a lean, with its record on the Instrument screen."
                    }
                )
            }
        };
        Some(div().font_weight(FontWeight::SEMIBOLD).child(text))
    }

    fn maths(&self, c: &api::Compared, cx: &mut Context<Self>) -> gpui_kit::Div {
        let cmp = &c.comparison;
        let muted = cx.theme().muted_foreground;
        let h = |s: &str| {
            div()
                .mt_3()
                .font_weight(FontWeight::BOLD)
                .child(s.to_string())
        };
        let note = |s: String| div().text_sm().text_color(muted).child(s);
        let cell = |w, s: String| div().w(w).flex_none().text_right().child(s);

        let perf = v_flex()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .text_color(muted)
                    .child(div().flex_1().child("Instrument"))
                    .child(cell(tokens::COL_NUM_L, "Total".into()))
                    .child(cell(tokens::COL_NUM_L, "A year".into()))
                    .child(cell(tokens::COL_NUM_L, "Volatility".into()))
                    .child(cell(tokens::COL_NUM, "Sharpe".into()))
                    .child(cell(tokens::COL_NUM_L, "Worst fall".into())),
            )
            .children(cmp.performance.iter().map(|p| {
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(p.symbol.clone()))
                    .child(cell(tokens::COL_NUM_L, fmt::pct(p.total_return)))
                    .child(cell(tokens::COL_NUM_L, fmt::pct(p.annual_return)))
                    .child(cell(
                        tokens::COL_NUM_L,
                        format!("{:.1}%", p.annual_vol * 100.0),
                    ))
                    .child(cell(tokens::COL_NUM, format!("{:.2}", p.sharpe)))
                    .child(cell(
                        tokens::COL_NUM_L,
                        format!("{:.1}%", p.max_drawdown * 100.0),
                    ))
            }));

        let values = match self.matrix {
            Matrix::Weekly => &cmp.correlation_weekly,
            Matrix::Daily => &cmp.correlation_daily,
            Matrix::Rank => &cmp.spearman_daily,
        };
        let basis = h_flex().gap_1().children(
            [
                (Matrix::Weekly, "Weekly"),
                (Matrix::Daily, "Daily"),
                (Matrix::Rank, "Rank"),
            ]
            .map(|(m, label)| {
                Button::new(label)
                    .label(label)
                    .ghost()
                    .compact()
                    .selected(self.matrix == m)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.matrix = m;
                        cx.notify();
                    }))
            }),
        );
        let heat = v_flex()
            .child(
                h_flex()
                    .gap_1()
                    .text_sm()
                    .child(div().w(tokens::COL_LABEL).flex_none())
                    .children(
                        cmp.symbols
                            .iter()
                            .map(|s| cell(tokens::COL_NUM_L, s.clone())),
                    ),
            )
            .children(cmp.symbols.iter().enumerate().map(|(i, row)| {
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .w(tokens::COL_LABEL)
                            .flex_none()
                            .text_sm()
                            .child(row.clone()),
                    )
                    .children(values.get(i).into_iter().flatten().map(|v| {
                        div()
                            .w(tokens::COL_NUM_L)
                            .flex_none()
                            .text_right()
                            .px_1()
                            .bg(tokens::heat(*v, cx))
                            .child(format!("{v:.2}"))
                    }))
            }));

        let pca = v_flex().children(cmp.pca.explained.iter().take(3).enumerate().map(
            |(i, share)| {
                div().child(format!(
                    "Factor {}: {:.0}% of all the movement",
                    i + 1,
                    share * 100.0
                ))
            },
        ));

        let pairs = v_flex()
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .text_color(muted)
                    .child(div().flex_1().child("Pair"))
                    .child(cell(tokens::COL_LABEL, "Correlation (wk / day)".into()))
                    .child(cell(tokens::COL_NAME, "Tied over the long run?".into()))
                    .child(cell(tokens::COL_NUM_L, "Half-life".into()))
                    .child(cell(tokens::COL_NUM_L, "Spread today".into())),
            )
            .children(cmp.pairs.iter().map(|p| {
                let ci = &p.cointegration;
                h_flex()
                    .gap_3()
                    .child(div().flex_1().child(format!("{} / {}", p.a, p.b)))
                    .child(cell(
                        tokens::COL_LABEL,
                        format!("{:.2} / {:.2}", p.correlation_weekly, p.correlation_daily),
                    ))
                    .child(cell(
                        tokens::COL_NAME,
                        format!(
                            "{:.2} vs {:.2}: {}",
                            ci.statistic,
                            ci.critical_values[1],
                            if ci.cointegrated_5pct {
                                "tied"
                            } else {
                                "not tied"
                            }
                        ),
                    ))
                    .child(cell(
                        tokens::COL_NUM_L,
                        ci.half_life_days
                            .filter(|_| ci.cointegrated_5pct)
                            .map_or("—".into(), |d| format!("{d:.0} days")),
                    ))
                    .child(cell(
                        tokens::COL_NUM_L,
                        if ci.cointegrated_5pct {
                            format!("{:.1} SD", ci.spread_z_now)
                        } else {
                            "—".into()
                        },
                    ))
            }));

        v_flex()
            .gap_1()
            .child(h("What the data says"))
            .child(note(format!(
                "{} common trading days · {} to {}",
                cmp.n_common_days, cmp.first_date, cmp.last_date
            )))
            .children(cmp.findings.iter().map(|f| div().child(format!("• {f}"))))
            .children(c.notes.iter().map(|n| note(n.clone())))
            .child(h("Performance over the common period"))
            .child(tokens::wide_table("perf-table", perf))
            .child(h("Correlation"))
            .child(note("1 = move together, 0 = unrelated, −1 = opposite.".into()))
            .child(basis)
            .child(tokens::wide_table("heatmap", heat))
            .child(h("How much is one shared factor?"))
            .child(pca)
            .child(note(
                "Factor 1 is usually \"the market\": when it explains most of the movement, these rise and fall together and holding all of them diversifies little.".into(),
            ))
            .child(h("Covariance shrinkage"))
            .child(note(format!(
                "Ledoit–Wolf moves the sample covariance {:.0}% of the way toward a simple target: sample covariances overfit noise, and shrinking makes portfolio risk steadier.",
                cmp.covariance_shrinkage * 100.0
            )))
            .child(h("Pairs (Engle–Granger, 5% level)"))
            .child(note(
                "Correlation is about daily moves; cointegration is about prices staying tied over the long run. A tied pair's gap keeps closing (the half-life says how fast).".into(),
            ))
            .child(tokens::wide_table("pairs-table", pairs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correlations_read_as_words() {
        assert_eq!(correlation_words(0.85), "move very closely together");
        assert_eq!(
            correlation_words(-0.45),
            "move somewhat in opposite directions"
        );
        assert_eq!(correlation_words(0.1), "move independently of each other");
    }

    #[test]
    fn an_equal_mix_of_unrelated_holdings_cuts_the_swing() {
        // Two holdings, 20% swing each, unrelated: the mix swings 20%/√2.
        let (mix, alone, cut) = equal_mix(&[vec![0.04, 0.0], vec![0.0, 0.04]]).unwrap();
        assert!((alone - 0.2).abs() < 1e-12);
        assert!((mix - 0.2 / 2f64.sqrt()).abs() < 1e-12);
        assert!(cut > 0.29 && cut < 0.3);
        assert!(equal_mix(&[vec![0.04]]).is_none());
    }

    /// A comparison built by the real (pure) code from two synthetic price series.
    fn compared() -> api::Compared {
        use chrono::NaiveDate;
        let day = |i: i64| NaiveDate::from_ymd_opt(2025, 1, 1).unwrap() + chrono::Duration::days(i);
        let series = |drift: f64| -> Vec<(NaiveDate, f64)> {
            (0..300)
                .map(|i| {
                    (
                        day(i),
                        100.0
                            * (1.0 + drift).powi(i as i32)
                            * (1.0 + 0.01 * ((i * 7 % 5) as f64 - 2.0)),
                    )
                })
                .collect()
        };
        api::Compared {
            comparison: gm_domain::analysis::multi::compare(&[
                ("A.NS".into(), series(0.001)),
                ("B.NS".into(), series(0.0005)),
            ])
            .unwrap(),
            names: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// The browser delivered one Enter twice: the second, finding the box cleared, cancelled the
    /// first's lookup and put "Type a name or symbol." in place of the whole comparison (30 Nov).
    #[gpui_kit::test]
    async fn an_add_that_cannot_load_leaves_the_chips_and_the_comparison(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::input::InputEvent;
        use gpui_kit::{AppContext as _, Bounds, Point, WindowBounds, WindowOptions, px, size};
        crate::settings::forget();
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::settings::init(cx);
        });
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Point::default(),
                    size: size(px(1200.), px(800.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| CompareView::new(window, cx))
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.symbols = vec!["A.NS".into(), "B.NS".into()];
                v.data = Some(Ok(compared()));
                v.loading = false;
                cx.notify();
            });
            let add = view.read(cx).add.clone();
            add.update(cx, |s, cx| s.set_value("INFY.NS", window, cx));
            for _ in 0..2 {
                add.update(cx, |_, cx| {
                    cx.emit(InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    })
                });
            }
        })
        .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let v = view.read(cx);
            // No server here, so INFY.NS can't be checked: it is not added (a symbol joins
            // only once its prices load), and the line says why.
            assert_eq!(
                v.symbols,
                ["A.NS", "B.NS"],
                "a symbol that didn't load isn't added"
            );
            assert!(
                matches!(v.data, Some(Ok(_))),
                "the comparison on screen is kept"
            );
            assert!(v.note.as_ref().is_some_and(|(_, bad)| *bad), "{:?}", v.note);
        });
    }
}
