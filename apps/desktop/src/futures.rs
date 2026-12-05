//! Possible futures: the recent past on the left, the simulated spread of prices ahead on the
//! right, with three futures picked out (a bad one, the typical one, a good one). Tabs choose how
//! far ahead, from one day to five years; hover reads any day.
use std::{cell::Cell, collections::HashMap, rc::Rc};

use gpui_kit::component::{
    ActiveTheme as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    Bounds, ContentMask, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseMoveEvent, ParentElement as _, PathBuilder, PinchEvent, Pixels, Render, ScrollEvent,
    StatefulInteractiveElement as _, Styled as _, Task, TestSupportExt as _, Window, canvas, div,
    fill, point,
};

use gpui_kit::prelude::FluentBuilder as _;

use crate::{api, fmt, tokens};

/// Tabs: label and trading days ahead.
pub const TABS: [(&str, usize); 6] = [
    ("1D", 1),
    ("1W", 5),
    ("1M", 21),
    ("3M", 63),
    ("1Y", 250),
    ("5Y", 1250),
];
/// Ranges are tested on past days up to three months; beyond, history has too few separate
/// periods to check them.
const TESTED_DAYS: usize = 63;
/// The past shown: as many days as the future, but never fewer than a month of sessions.
const MIN_PAST: usize = 21;
/// Past sessions drawn as candles up to this many; a longer past is a line.
const MAX_CANDLES: usize = 130;
/// The share of the width given to the future; the past gets the rest.
const FUTURE_SHARE: f32 = 0.5;
/// A candle's body takes this share of its slot.
const CANDLE_FILL: f32 = 0.7;
/// Room above and below the drawn range, as a share of it.
const Y_PAD: f64 = 0.05;
/// Trading days in a year, for "in N years of history".
const DAYS_A_YEAR: usize = 250;
/// Steps drawn between today and the fan's first day: spread grows with the square root of
/// time, so the first stretch is a curve, not a straight line (it is all of the 1-day fan).
const CONE_STEPS: usize = 16;

/// The futures moved with the live price: every simulated price times `scale` (the live price
/// over the price they were simulated from), so the fan follows each trade between re-runs.
fn scaled(f: &api::Futures, scale: f64) -> api::Futures {
    let mut f = f.clone();
    let p = &mut f.projection;
    p.fan
        .iter_mut()
        .for_each(|x| x.price.iter_mut().for_each(|v| *v *= scale));
    p.sample_paths
        .iter_mut()
        .chain(p.highlights.iter_mut().map(|h| &mut h.path))
        .for_each(|path| path.iter_mut().for_each(|v| *v *= scale));
    f
}

/// Prices between `from` (now) and `to` (on day `d1`) along the square-root-of-time curve:
/// (fractional day, price) for each step, `to` itself excluded.
fn cone(from: f64, to: f64, d1: usize) -> Vec<(f64, f64)> {
    (1..CONE_STEPS)
        .map(|s| {
            let t = s as f64 / CONE_STEPS as f64;
            (t * d1 as f64, from * (to / from).powf(t.sqrt()))
        })
        .collect()
}

pub struct FuturesView {
    symbol: String,
    price: f64,
    bars: Vec<api::Bar>,
    pub(crate) days: usize,
    cache: HashMap<usize, Result<api::Futures, String>>,
    /// The fan last drawn: kept on screen (dimmed) while another period loads, so the page
    /// never collapses and jumps.
    last: Option<api::Futures>,
    /// How past 9-in-10 ranges from this history held at each period: (days, held, tested).
    tested: Vec<(usize, f64, usize)>,
    /// Where the mouse is across the chart (0 to 1), while it is over it.
    hover: Option<f32>,
    /// The latest live price, which the drawn fan follows until the next re-run.
    live: Option<f64>,
    /// Wheel movement not yet turned into a range step.
    wheel: f32,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _task: Option<Task<()>>,
}

impl FuturesView {
    pub fn new() -> Self {
        Self {
            symbol: String::new(),
            price: 0.0,
            bars: Vec::new(),
            // Screenshots pick a tab by its name (GM_DESKTOP_FUTURES=5Y); a month otherwise.
            days: std::env::var("GM_DESKTOP_FUTURES")
                .ok()
                .and_then(|n| TABS.iter().find(|(t, _)| *t == n))
                .map_or(TABS[2].1, |(_, d)| *d),
            cache: HashMap::new(),
            last: None,
            tested: Vec::new(),
            hover: None,
            live: None,
            wheel: 0.0,
            bounds: Rc::default(),
            _task: None,
        }
    }

    /// A new instrument or price: forget the old fans and fetch the chosen one.
    pub fn set(
        &mut self,
        symbol: String,
        price: f64,
        bars: Vec<api::Bar>,
        tested: Vec<(usize, f64, usize)>,
        cx: &mut Context<Self>,
    ) {
        self.tested = tested;
        if symbol == self.symbol && price == self.price {
            return;
        }
        if symbol != self.symbol {
            self.last = None;
            self.live = None;
        }
        (self.symbol, self.price, self.bars) = (symbol, price, bars);
        self.cache.clear();
        self.load(cx);
    }

    pub fn select(&mut self, days: usize, cx: &mut Context<Self>) {
        self.days = days;
        if !self.cache.contains_key(&days) {
            self.load(cx);
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        if self.symbol.is_empty() {
            return;
        }
        let (symbol, price, days) = (self.symbol.clone(), self.price, self.days);
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = api::futures(&symbol, price, days).await;
            this.update(cx, |view, cx| {
                if view.symbol == symbol {
                    view.cache.insert(days, result);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Wheel or pinch movement, added up into one range step at a time.
    fn step_range(&mut self, dy: f32, cx: &mut Context<Self>) {
        self.wheel += dy;
        let at = TABS.iter().position(|(_, d)| *d == self.days).unwrap_or(2);
        let next = if self.wheel >= crate::chart::ZOOM_STEP {
            (at + 1).min(TABS.len() - 1)
        } else if self.wheel <= -crate::chart::ZOOM_STEP {
            at.saturating_sub(1)
        } else {
            return;
        };
        self.wheel = 0.0;
        if next != at {
            self.select(TABS[next].1, cx);
        }
    }

    /// The price the futures start from (0 before any instrument).
    /// A live trade: the fan on screen moves with it.
    pub(crate) fn set_live(&mut self, price: f64, cx: &mut Context<Self>) {
        if price > 0.0 && self.live != Some(price) {
            self.live = Some(price);
            cx.notify();
        }
    }

    pub(crate) fn anchored_at(&self) -> f64 {
        self.price
    }

    pub(crate) fn shown(&self) -> Option<&api::Futures> {
        self.cache.get(&self.days)?.as_ref().ok()
    }

    #[cfg(test)]
    pub(crate) fn preload(&mut self, symbol: &str, price: f64, f: api::Futures) {
        (self.symbol, self.price) = (symbol.into(), price);
        self.cache.insert(f.days, Ok(f));
    }

    fn past(&self) -> &[api::Bar] {
        let n = self.days.max(MIN_PAST).min(self.bars.len());
        &self.bars[self.bars.len() - n..]
    }
}

/// The answer in two lines: the chance of ending above today's price, then where 90% of
/// futures end and where they bunch up most.
pub(crate) fn answer(f: &api::Futures, price: f64) -> Vec<String> {
    let p = &f.projection;
    let gain = p
        .horizons
        .iter()
        .find(|h| h.horizon_days == f.days)
        .or(p.horizons.last())
        .map_or(0.5, |h| h.prob_gain);
    let (lo, hi) = (
        ((gain - p.chance_error) * 100.0).max(0.0),
        ((gain + p.chance_error) * 100.0).min(100.0),
    );
    let mut out = vec![format!(
        "{:.0}% chance it ends above today's {} in {}: {} of {} simulated futures did (running the simulation again would give {lo:.0}–{hi:.0}%).",
        gain * 100.0,
        fmt::price(price),
        label(f.days),
        fmt::count((gain * p.n_paths as f64).round() as usize),
        fmt::count(p.n_paths),
    )];
    if let Some(end) = p.fan.last() {
        out.push(format!(
            "90% of futures end between {} and {}{}.",
            fmt::price(end.price[0]),
            fmt::price(end.price[4]),
            p.likely_band.map_or(String::new(), |[lo, hi]| format!(
                "; they bunch up most between {} and {} (the most likely area)",
                fmt::price(lo),
                fmt::price(hi)
            ))
        ));
    }
    out
}

/// Today's market (bull or bear, calm or stormy) and whether knowing it has ever helped here.
pub(crate) fn regime_line(f: &api::Futures) -> String {
    use gm_domain::analysis::regime::State;
    let Some(g) = &f.regime else {
        return "Today's trend: too little history to tell.".into();
    };
    let state = match g.state {
        State::Uptrend => "Uptrend",
        State::Downtrend => "Downtrend",
    };
    let calm = if g.vol_ratio > 1.25 {
        format!("stormy, swinging {:.1}× its usual", g.vol_ratio)
    } else if g.vol_ratio < 0.8 {
        format!("calm, swinging {:.1}× its usual", g.vol_ratio)
    } else {
        "swinging about as usual".to_string()
    };
    let side = if g.trend >= 0.0 {
        format!("{} above", fmt::pct(g.trend.exp_m1()))
    } else {
        format!("{} below", fmt::pct((-g.trend).exp_m1()))
    };
    let now = format!(
        "{state} now (for {} days): {side} its 200-day average, {} over 3 months, {calm}.",
        g.days_in_state,
        fmt::pct(g.return_3m.exp_m1()),
    );
    let past = match &g.check {
        None => " Its effect isn't tested beyond 3 months, so it doesn't tilt this forecast."
            .to_string(),
        Some(c) => format!(
            " In past {}s the price ended {} higher {:.0}% of the time, against {:.0}% for all periods. Tested on {} periods it hadn't seen, knowing the trend {}, so {}.",
            state.to_lowercase(),
            label(c.horizon_days),
            c.ends_higher_in_state * 100.0,
            c.ends_higher_all * 100.0,
            c.n_test,
            if c.used {
                "forecast better than ignoring it"
            } else if c.p_holm < 0.2 {
                "did no better than ignoring it (close, but not enough to rely on)"
            } else {
                "did no better than ignoring it"
            },
            if c.used {
                "this forecast's growth is set from past days like today's"
            } else {
                "the forecast isn't tilted by it"
            }
        ),
    };
    now + &past
}

/// How the swings are drawn: today's volatility, or the past's as it was, with the test.
pub(crate) fn swings_line(f: &api::Futures) -> String {
    match &f.filtered {
        Some(c) if f.projection.model == "filtered" => format!(
            "Swings are sized to how much it is moving today (each past day resized to today's level): on {} past periods its 90% range held {:.0}% of the time, against {:.0}% for replaying the past unchanged.",
            c.n,
            c.held_filtered * 100.0,
            c.held_past * 100.0
        ),
        Some(c) => format!(
            "Swings replay the past unchanged: on {} past periods its 90% range held {:.0}% of the time, against {:.0}% when sized to today's moves, which isn't better here.",
            c.n,
            c.held_past * 100.0,
            c.held_filtered * 100.0
        ),
        None => "Swings replay the past unchanged (sizing them to today's moves is tested only up to 3 months).".to_string(),
    }
}

/// The forecast's own numbers in plain words: what data, how the futures are drawn, what growth,
/// how precise, whether ranges like it held on unseen past periods, and what it cannot see.
pub(crate) fn made_from(f: &api::Futures, tested: &[(usize, f64, usize)]) -> Vec<String> {
    let p = &f.projection;
    let mut out = vec![format!(
        "Made from {} trading days of this instrument's prices{}.",
        fmt::count(f.history_days),
        match (&f.first_date, &f.last_date) {
            (Some(a), Some(b)) => format!(", {a} to {b}"),
            _ => String::new(),
        }
    )];
    out.push(match p.block_length {
        Some(b) => format!(
            "Each future replays real past days from that history in runs averaging {b:.0} days, so calm and stormy spells stay together the way they happened. (Method: the stationary bootstrap, Politis and Romano 1994, with the run length set from the data.)"
        ),
        None => format!(
            "The history is too short to replay, so each future is drawn from a fitted model ({}).",
            p.model
        ),
    });
    let rate = f
        .drift_annual
        .map(|d| format!(", {} a year", fmt::pct(d.exp_m1())))
        .unwrap_or_default();
    out.push(if f.drift_from == "own history" {
        format!("Its average growth is its own past rate{rate}.")
    } else {
        format!(
            "Its average growth is set to {}'s long-run rate{rate}; its swings stay its own. Over ten years one company's growth can't be told apart from its market's, so using its own past rate would be a guess.",
            f.drift_from
        )
    });
    out.push(format!(
        "{} simulated futures: running them again would move each percentage by up to about {:.0} points either way (95% of reruns stay within that). How much history there is matters more; see the check below.",
        fmt::count(p.n_paths),
        p.chance_error * 100.0
    ));
    if let Some((_, held, n)) = tested.iter().find(|(d, _, n)| *d == f.days && *n > 0) {
        out.push(format!(
            "Checked: 90% ranges taken from this instrument's own earlier {} periods held {:.0}% of the time on {n} later periods they hadn't seen (the aim is 90%). This fan replays the same history{}.",
            unit(f.days),
            held * 100.0,
            if f.drift_from == "own history" { "" } else { ", with the index's growth" }
        ));
    }
    out.push(
        "What it can't see: anything this history hasn't shown, such as a new kind of crisis, fraud or price rigging, a change in the business, or news after today. It assumes the future looks like a reshuffle of the past."
            .into(),
    );
    out
}

/// The period as one word, for "1 separate 5-year period".
fn unit(days: usize) -> &'static str {
    match days {
        1 => "1-day",
        5 => "1-week",
        21 => "1-month",
        63 => "3-month",
        250 => "1-year",
        _ => "5-year",
    }
}

fn label(days: usize) -> &'static str {
    match days {
        1 => "1 day",
        5 => "1 week",
        21 => "1 month",
        63 => "3 months",
        250 => "1 year",
        _ => "5 years",
    }
}

/// The geometry shared by painting and hover: where a day and a price sit on the chart.
#[derive(Clone, Copy)]
struct Frame {
    past: usize,
    days: usize,
    lo: f64,
    hi: f64,
}

impl Frame {
    fn new(past: &[api::Bar], f: &api::Futures, price: f64) -> Self {
        let p = &f.projection;
        let mut lo = price.ln();
        let mut hi = lo;
        let mut take = |v: f64| {
            if v > 0.0 {
                lo = lo.min(v.ln());
                hi = hi.max(v.ln());
            }
        };
        past.iter().for_each(|b| {
            take(b.low);
            take(b.high);
        });
        p.fan.iter().for_each(|x| {
            take(x.price[0]);
            take(x.price[4]);
        });
        p.highlights
            .iter()
            .flat_map(|h| &h.path)
            .for_each(|v| take(*v));
        let pad = (hi - lo).max(1e-6) * Y_PAD;
        Self {
            past: past.len(),
            days: f.days,
            lo: lo - pad,
            hi: hi + pad,
        }
    }

    /// Across the chart (0 to 1) for past session `i` (0 = oldest shown).
    fn x_past(&self, i: usize) -> f32 {
        (1.0 - FUTURE_SHARE) * (i as f32 + 0.5) / self.past.max(1) as f32
    }

    /// Across the chart for trading day `d` ahead (0 = now; fractions allowed).
    fn x_future(&self, d: f64) -> f32 {
        (1.0 - FUTURE_SHARE) + FUTURE_SHARE * d as f32 / self.days.max(1) as f32
    }

    /// Down the chart (0 = top) for a price, on a log scale so a 5-year fan stays readable.
    fn y(&self, price: f64) -> f32 {
        ((self.hi - price.max(f64::MIN_POSITIVE).ln()) / (self.hi - self.lo)) as f32
    }
}

pub(crate) fn paint_line(
    b: Bounds<Pixels>,
    pts: &[(f32, f32)],
    width: Pixels,
    color: Hsla,
    window: &mut Window,
) {
    let at = |(x, y): (f32, f32)| {
        point(
            b.origin.x + b.size.width * x,
            b.origin.y + b.size.height * y,
        )
    };
    let mut path = PathBuilder::stroke(width);
    let Some(first) = pts.first() else { return };
    path.move_to(at(*first));
    pts[1..].iter().for_each(|p| path.line_to(at(*p)));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub(crate) fn paint_band(
    b: Bounds<Pixels>,
    upper: &[(f32, f32)],
    lower: &[(f32, f32)],
    color: Hsla,
    window: &mut Window,
) {
    let at = |(x, y): (f32, f32)| {
        point(
            b.origin.x + b.size.width * x,
            b.origin.y + b.size.height * y,
        )
    };
    let mut path = PathBuilder::fill();
    let Some(first) = upper.first() else { return };
    path.move_to(at(*first));
    upper[1..]
        .iter()
        .chain(lower.iter().rev())
        .for_each(|p| path.line_to(at(*p)));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl Render for FuturesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.shown().is_some() && std::env::var("GM_DESKTOP_SECTION").as_deref() == Ok("futures")
        {
            crate::ready(window, cx, "instrument");
        }
        let t = cx.theme();
        let (muted, danger) = (t.muted_foreground, t.danger);
        let pal = tokens::palette(cx);
        let tabs = h_flex().gap_1().children(TABS.map(|(name, days)| {
            Button::new(format!("futures-{name}"))
                .label(name)
                .ghost()
                .compact()
                .selected(self.days == days)
                .on_click(cx.listener(move |this, _, _, cx| this.select(days, cx)))
        }));
        // One fixed status slot: while a period loads (or fails) the last fan stays on screen,
        // dimmed, so nothing below moves.
        if let Some(f) = self.shown() {
            self.last = Some(f.clone());
        }
        let (status, color) = match self.cache.get(&self.days) {
            Some(Ok(_)) => (String::new(), muted),
            Some(Err(e)) => (
                format!("Couldn't simulate {}: {e}", label(self.days)),
                danger,
            ),
            None => (format!("Simulating {}…", label(self.days)), muted),
        };
        let stale = self.shown().is_none();
        let head = v_flex().gap_1().child(tabs).child(
            div()
                .id("futures-status")
                .test_support()
                .h(tokens::STATUS_H)
                .text_sm()
                .text_color(color)
                .child(status),
        );
        let Some(f) = self.last.clone() else {
            return head.child(div().w_full().h(tokens::FUTURES_H));
        };
        let scale = self
            .live
            .filter(|l| self.price > 0.0 && *l > 0.0)
            .map_or(1.0, |l| l / self.price);
        let moved = scaled(&f, scale);
        let now = self.price * scale;
        let p = &moved.projection;
        let past = self.past().to_vec();
        let frame = Frame::new(&past, &moved, now);
        let when = label(f.days);
        let end = |name: &str| {
            p.highlights
                .iter()
                .find(|h| h.name == name)
                .and_then(|h| h.path.last().map(|v| (*v, h.ends_above)))
        };
        let pct = |share: f64| format!("{:.0}%", share * 100.0);
        let err = p.chance_error * 100.0;
        let _ = (err, when);
        // The answer first, then today's market, then how the swings are drawn.
        let mut head = head.children(answer(&f, self.price).into_iter().enumerate().map(
            |(i, l)| {
                div()
                    .when(i == 0, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(l)
            },
        ));
        head = head
            .child(div().text_sm().child(regime_line(&f)))
            .child(div().text_sm().text_color(muted).child(swings_line(&f)));
        // Always one line, tested or not, so switching periods never adds or removes a line.
        head = head.child(if f.days > TESTED_DAYS {
            let periods = f.history_days / f.days;
            div().text_sm().text_color(danger).child(format!(
                "Not tested: only {periods} separate {} period{} in {} years of history, so read this as a sketch, not a forecast.",
                unit(f.days),
                if periods == 1 { "" } else { "s" },
                f.history_days / DAYS_A_YEAR
            ))
        } else {
            div().text_sm().text_color(muted).child(
                "Tested: ranges built this way were checked on past periods they hadn't seen (below).",
            )
        });
        // Three examples among all the simulated futures, each labelled with what is true of it:
        // where it ends among all of them (it was picked to end there).
        let n = fmt::count(p.n_paths);
        let legend = v_flex()
            .gap_0p5()
            .text_sm()
            .child(div().text_color(muted).child(format!(
                "Three of the {n} simulated futures. No single path is likely: together they show the spread, and the bands hold 50% and 90% of all futures on each day."
            )))
            .children(
                [
                    ("good", pal.up),
                    ("typical", pal.zero),
                    ("bad", pal.down),
                ]
                .into_iter()
                .filter_map(|(name, color)| {
                    let (v, above) = end(name)?;
                    let text = match name {
                        "good" => format!(
                            "A good future: ends at {}. Only {} of all futures ended higher.",
                            fmt::price(v),
                            pct(above)
                        ),
                        "typical" => format!(
                            "The median future: ends at {}. Half the futures ended higher and half lower ({} higher).",
                            fmt::price(v),
                            pct(above)
                        ),
                        _ => format!(
                            "A bad future: ends at {}. Only {} ended lower.",
                            fmt::price(v),
                            pct(1.0 - above)
                        ),
                    };
                    Some(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(div().w(tokens::RANGE_BAR_H).h(tokens::LINE_BOLD).flex_none().bg(color))
                            .child(div().flex_1().min_w_0().child(text)),
                    )
                }),
            );
        // What the mouse points at: a past session, or a day ahead with its spread.
        // What the mouse points at, snapped to a past session or a day ahead: where it sits
        // across the chart, the prices to mark there, and the words.
        let snapped: Option<(f32, Vec<f64>, String)> = self.hover.and_then(|fx| {
            if fx < 1.0 - FUTURE_SHARE {
                let i = (((fx / (1.0 - FUTURE_SHARE)) * past.len() as f32) as usize)
                    .min(past.len().saturating_sub(1));
                past.get(i).map(|b| {
                    (
                        frame.x_past(i),
                        vec![b.close],
                        format!(
                            "{}: closed at {} ({} from then to now)",
                            b.date,
                            fmt::price(b.close),
                            fmt::pct(now / b.close - 1.0)
                        ),
                    )
                })
            } else {
                let d = ((fx - (1.0 - FUTURE_SHARE)) / FUTURE_SHARE * f.days as f32).round() as usize;
                let x = p.fan.iter().min_by_key(|x| x.day.abs_diff(d.max(1)))?;
                let rs = |v: f64| format!("{} ({})", fmt::price(v), fmt::pct(v / now - 1.0));
                Some((
                    frame.x_future(x.day as f64),
                    x.price.to_vec(),
                    format!(
                        "In {} trading day{}: 90% of futures end between {} and {}; half between {} and {}; the middle one at {}.",
                        x.day,
                        if x.day == 1 { "" } else { "s" },
                        rs(x.price[0]),
                        rs(x.price[4]),
                        rs(x.price[1]),
                        rs(x.price[3]),
                        rs(x.price[2])
                    ),
                ))
            }
        });
        let hover = snapped.as_ref().map(|s| s.2.clone());
        let marks = snapped.as_ref().map(|s| (s.0, s.1.clone()));

        let (proj, price, bounds) = (p.clone(), now, Rc::clone(&self.bounds));
        let (fg, bg) = (cx.theme().foreground, cx.theme().background);
        let chart = canvas(
            move |b, _, _| bounds.set(b),
            move |b, _, window, _| {
                // The faint futures may run past the 9-in-10 band: keep them inside the chart.
                window.with_content_mask(Some(ContentMask { bounds: b }), |window| {
                    let fr = frame;
                    let today = (fr.x_future(0.0), fr.y(price));
                    // The past: candles while they are wide enough to read, a line after that.
                    if past.len() <= MAX_CANDLES {
                        let slot = b.size.width * ((1.0 - FUTURE_SHARE) / past.len().max(1) as f32);
                        for (i, bar) in past.iter().enumerate() {
                            let x = b.origin.x + b.size.width * fr.x_past(i);
                            let y = |v: f64| b.origin.y + b.size.height * fr.y(v);
                            let color = if bar.close >= bar.open {
                                pal.up
                            } else {
                                pal.down
                            };
                            let half = slot * (CANDLE_FILL / 2.0);
                            let (top, bottom) =
                                (y(bar.open.max(bar.close)), y(bar.open.min(bar.close)));
                            window.paint_quad(fill(
                                Bounds::from_corners(
                                    point(x - half, top),
                                    point(x + half, bottom.max(top + tokens::LINE_THIN)),
                                ),
                                color,
                            ));
                            window.paint_quad(fill(
                                Bounds::from_corners(
                                    point(x - tokens::LINE_THIN / 2.0, y(bar.high)),
                                    point(x + tokens::LINE_THIN / 2.0, y(bar.low)),
                                ),
                                color,
                            ));
                        }
                    } else {
                        let pts: Vec<_> = past
                            .iter()
                            .enumerate()
                            .map(|(i, bar)| (fr.x_past(i), fr.y(bar.close)))
                            .collect();
                        paint_line(b, &pts, tokens::LINE_THIN, pal.zero, window);
                    }
                    // The fan: 9-in-10 band, middle half, then the faint futures and the three.
                    // The first stretch bends along the square root of time.
                    let first_day = proj.fan.first().map_or(1, |x| x.day);
                    let bend = |to: f64| {
                        cone(price, to, first_day)
                            .into_iter()
                            .map(|(d, v)| (fr.x_future(d), fr.y(v)))
                    };
                    let track = |k: usize| -> Vec<(f32, f32)> {
                        std::iter::once(today)
                            .chain(proj.fan.first().into_iter().flat_map(|x| bend(x.price[k])))
                            .chain(
                                proj.fan
                                    .iter()
                                    .map(|x| (fr.x_future(x.day as f64), fr.y(x.price[k]))),
                            )
                            .collect()
                    };
                    paint_band(b, &track(4), &track(0), pal.fan_outer, window);
                    paint_band(b, &track(3), &track(1), pal.fan_inner, window);
                    let along = |path: &[f64]| -> Vec<(f32, f32)> {
                        std::iter::once(today)
                            .chain(path.first().into_iter().flat_map(|v| bend(*v)))
                            .chain(
                                proj.fan
                                    .iter()
                                    .zip(path)
                                    .map(|(x, v)| (fr.x_future(x.day as f64), fr.y(*v))),
                            )
                            .collect()
                    };
                    for path in &proj.sample_paths {
                        paint_line(b, &along(path), tokens::LINE_THIN, pal.path, window);
                    }
                    for h in &proj.highlights {
                        let color = match h.name.as_str() {
                            "good" => pal.up,
                            "bad" => pal.down,
                            _ => pal.zero,
                        };
                        paint_line(b, &along(&h.path), tokens::LINE_BOLD, color, window);
                    }
                    // Today, and the mouse.
                    let x0 = b.origin.x + b.size.width * fr.x_future(0.0);
                    window.paint_quad(fill(
                        Bounds::from_corners(
                            point(x0, b.origin.y),
                            point(x0 + tokens::LINE_THIN, b.origin.y + b.size.height),
                        ),
                        pal.track,
                    ));
                    if let Some((fx, prices)) = &marks {
                        let x = b.origin.x + b.size.width * *fx;
                        window.paint_quad(fill(
                            Bounds::from_corners(
                                point(x, b.origin.y),
                                point(x + tokens::LINE_THIN, b.origin.y + b.size.height),
                            ),
                            pal.mid,
                        ));
                        // A dot on each price the words read out.
                        let r = tokens::DOT / 2.0;
                        for v in prices {
                            let y = b.origin.y + b.size.height * fr.y(*v);
                            let dot =
                                Bounds::from_corners(point(x - r, y - r), point(x + r, y + r));
                            window.paint_quad(fill(dot, fg).corner_radii(tokens::DOT));
                            let inner = Bounds::from_corners(
                                point(x - r / 2.0, y - r / 2.0),
                                point(x + r / 2.0, y + r / 2.0),
                            );
                            window.paint_quad(fill(inner, bg).corner_radii(tokens::DOT));
                        }
                    }
                });
            },
        )
        .size_full();
        head.child(legend)
            .child(
                div()
                    .h(tokens::HINT_H)
                    .overflow_hidden()
                    .text_sm()
                    .text_color(muted)
                    .child(hover.unwrap_or_else(|| "Hover over the chart to read any day · Ctrl/⌘ + scroll or pinch for a longer or shorter range.".into())),
            )
            .child(
                div()
                    .id("futures-chart")
                    .test_support()
                    .relative()
                    .w_full()
                    .h(tokens::FUTURES_H)
                    .when(stale, |d| d.opacity(tokens::STALE_OPACITY))
                    .child(chart)
                    // Zooming in time (Ctrl/⌘ + wheel or a pinch): out for a longer range, in for
                    // a shorter one, once per ZOOM_STEP so a trackpad flick doesn't skip ranges.
                    // A plain wheel scrolls the page.
                    .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                        cx.stop_propagation();
                        this.step_range(crate::chart::pinch_out_by(ev), cx);
                    }))
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        let Some(dy) = crate::chart::zoom_request(ev) else { return };
                        cx.stop_propagation();
                        this.step_range(dy, cx);
                    }))

                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        let b = this.bounds.get();
                        let w = f32::from(b.size.width).max(1.0);
                        this.hover = Some(((f32::from(ev.position.x) - f32::from(b.origin.x)) / w).clamp(0.0, 1.0));
                        cx.notify();
                    }))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !hovered {
                            this.hover = None;
                            cx.notify();
                        }
                    })),
            )
            .child(div().text_sm().text_color(muted).child(
                "Each faint line is one simulated future. The shaded bands hold 90% and 50% of all futures on each day.",
            ))
            .child(
                v_flex()
                    .mt_2()
                    .gap_1()
                    .text_sm()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("How this forecast is made"))
                    .children(made_from(&f, &self.tested).into_iter().map(|l| {
                        h_flex()
                            .gap_2()
                            .items_start()
                            .child(div().flex_none().child("•"))
                            .child(div().flex_1().min_w_0().child(l))
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_domain::analysis::montecarlo::{Inputs, project};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AppContext as _, Point as P, TestAppContext, WindowBounds, WindowOptions, px, size,
    };

    fn fake(days: usize) -> api::Futures {
        let returns: Vec<f64> = (0..400)
            .map(|i| ((i * 37) % 11) as f64 / 500.0 - 0.01)
            .collect();
        let projection = project(&Inputs {
            symbol: "X",
            returns: &returns,
            last_price: 100.0,
            mu: 0.0,
            sigma: 0.01,
            garch: None,
            horizons: &[days],
            n_paths: 200,
            seed: 1,
        })
        .pop()
        .unwrap();
        api::Futures {
            days,
            history_days: returns.len(),
            drift_from: "own history".into(),
            drift_annual: Some(0.08),
            first_date: Some("2016-11-28".into()),
            last_date: Some("2026-11-27".into()),
            projection,
            regime: None,
            filtered: None,
        }
    }

    fn regime(up: bool, used: bool, days: Option<usize>) -> api::RegimeNow {
        use gm_domain::analysis::regime::{RegimeCheck, State};
        api::RegimeNow {
            state: if up { State::Uptrend } else { State::Downtrend },
            days_in_state: 34,
            trend: if up { 0.058 } else { -0.07 },
            return_3m: if up { 0.077 } else { -0.11 },
            vol_ratio: if up { 0.7 } else { 1.6 },
            check: days.map(|h| RegimeCheck {
                horizon_days: h,
                ends_higher_in_state: if up { 0.61 } else { 0.48 },
                ends_higher_all: 0.58,
                n_in_state: 900,
                mean_daily_in_state: 0.0006,
                mean_daily_all: 0.0004,
                n_test: 50,
                brier_regime: 0.24,
                brier_plain: 0.25,
                p_value: if used { 0.004 } else { 0.2 },
                p_holm: if used { 0.02 } else { 0.41 },
                better_first_half: used,
                used,
            }),
        }
    }

    #[test]
    fn the_forecast_says_its_answer_then_todays_market_then_how_it_swings() {
        let mut f = fake(21);
        let answer = answer(&f, 100.0).join(" ");
        assert!(
            answer.contains("% chance it ends above today's"),
            "{answer}"
        );
        assert!(answer.contains("of 200 simulated futures did"), "{answer}");
        assert!(
            answer.contains("running the simulation again would give"),
            "{answer}"
        );
        assert!(!answer.contains('±'), "{answer}");
        assert!(answer.contains("90% of futures end between"), "{answer}");
        assert!(answer.contains("the most likely area"), "{answer}");

        // A bull market whose regime beat ignoring it: said, and used.
        f.regime = Some(regime(true, true, Some(21)));
        let up = regime_line(&f);
        assert!(up.starts_with("Uptrend now (for 34 days): +5.97% above its 200-day average, +8.00% over 3 months, calm"), "{up}");
        assert!(
            up.contains("ended 1 month higher 61% of the time, against 58%"),
            "{up}"
        );
        assert!(
            up.contains("forecast better than ignoring it")
                && up.contains("growth is set from past days like today's"),
            "{up}"
        );

        // A bear market whose regime did no better: said, with its record, and not used.
        f.regime = Some(regime(false, false, Some(21)));
        let down = regime_line(&f);
        assert!(
            down.starts_with("Downtrend now")
                && down.contains("below its 200-day average")
                && down.contains("stormy"),
            "{down}"
        );
        assert!(
            down.contains("did no better than ignoring it")
                && !down.contains("p = ")
                && down.contains("isn't tilted"),
            "{down}"
        );

        // Beyond 3 months nothing is tested.
        f.regime = Some(regime(true, false, None));
        assert!(regime_line(&f).contains("isn't tested beyond 3 months"));

        // Swings: which model, and why.
        f.filtered = Some(gm_domain::analysis::filtered::FilteredCheck {
            horizon_days: 21,
            n: 117,
            held_filtered: 0.9,
            held_past: 0.85,
            better: true,
        });
        f.projection.model = "filtered".into();
        assert!(
            swings_line(&f).contains("sized to how much it is moving today")
                && swings_line(&f).contains("held 90%")
        );
        f.projection.model = "bootstrap".into();
        assert!(swings_line(&f).starts_with("Swings replay the past unchanged"));
    }

    #[test]
    fn the_first_stretch_spreads_with_the_square_root_of_time() {
        // From 100 to 110 over one day: a quarter of the way in, half the move (√¼ = ½).
        let c = cone(100.0, 110.0, 1);
        assert_eq!(c.len(), CONE_STEPS - 1);
        let (d, v) = c[CONE_STEPS / 4 - 1];
        assert!((d - 0.25).abs() < 1e-9);
        assert!((v - 100.0 * 1.1f64.powf(0.5)).abs() < 1e-9, "{v}");
        assert!(c.windows(2).all(|w| w[1].1 > w[0].1), "it keeps rising");
    }

    #[test]
    fn the_fan_moves_with_the_live_price() {
        let f = fake(21);
        let up = scaled(&f, 1.02);
        assert!((up.projection.fan[0].price[2] - f.projection.fan[0].price[2] * 1.02).abs() < 1e-9);
        assert!(
            up.projection
                .highlights
                .iter()
                .zip(&f.projection.highlights)
                .all(|(a, b)| {
                    a.path
                        .iter()
                        .zip(&b.path)
                        .all(|(x, y)| (x - y * 1.02).abs() < 1e-9)
                })
        );
    }

    #[test]
    fn the_forecast_explains_itself_with_its_own_numbers() {
        let mut f = fake(21);
        f.projection.block_length = Some(17.4);
        let lines = made_from(&f, &[(21, 0.84, 93), (63, 0.8, 31)]);
        let all = lines.join(" ");
        assert!(all.contains("400 trading days"), "{all}");
        assert!(all.contains("2016-11-28 to 2026-11-27"), "{all}");
        assert!(all.contains("runs averaging 17 days"), "{all}");
        assert!(all.contains("its own past rate, +8.33% a year"), "{all}");
        assert!(
            all.contains("200 simulated futures") && all.contains("about 7 points either way"),
            "{all}"
        );
        assert!(
            all.contains("earlier 1-month periods held 84% of the time on 93"),
            "{all}"
        );
        assert!(all.contains("can't see"), "{all}");
        // A period with no check says nothing about one; an index's growth is named.
        let mut y = fake(250);
        y.drift_from = "NIFTY 50".into();
        let all = made_from(&y, &[(21, 0.84, 93)]).join(" ");
        assert!(!all.contains("Checked:"), "{all}");
        assert!(all.contains("set to NIFTY 50's long-run rate"), "{all}");
    }

    /// A page that scrolls, with something above the futures and nothing much below: the case
    /// where a collapsing chart would pull the page up.
    struct Page {
        futures: gpui_kit::Entity<FuturesView>,
        scroll: gpui_kit::ScrollHandle,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .id("page")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .child(
                    v_flex()
                        .child(div().h(px(600.)))
                        .child(self.futures.clone()),
                )
        }
    }

    /// Every period, whether ready, still loading or failed, leaves the page and the tabs exactly
    /// where they were (the owner saw the page jump and snap back when changing period).
    #[gpui_kit::test]
    async fn changing_period_never_moves_the_page(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, page) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: P::default(),
                    size: size(px(1000.), px(700.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| {
                let futures = cx.new(|_| {
                    let mut v = FuturesView::new();
                    v.preload("X", 100.0, fake(21));
                    v.preload("X", 100.0, fake(63));
                    v.cache.insert(5, Err("server unreachable".into()));
                    v
                });
                cx.new(|_| Page {
                    futures,
                    scroll: gpui_kit::ScrollHandle::new(),
                })
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // Scrolled down so the tabs sit near the top and the chart fills the view: if the
            // chart collapsed while loading, the page would be too short to stay here.
            let max = page.read(cx).scroll.max_offset().y;
            assert!(
                max > px(560.),
                "the page must be taller than the window: {max:?}"
            );
            page.read(cx)
                .scroll
                .set_offset(gpui_kit::point(px(0.), px(-560.)));
            window.render_frame(cx);
            let before = page.read(cx).scroll.offset();
            let tab_at = window.find("futures-1M").bounds();
            let chart = window.find("futures-chart").bounds();
            // 3M is ready, 1W failed, 1Y and 5Y are still loading (no server in tests).
            for (tab, days) in [
                ("futures-3M", 63),
                ("futures-1W", 5),
                ("futures-1Y", 250),
                ("futures-5Y", 1250),
                ("futures-1D", 1),
                ("futures-1M", 21),
            ] {
                window.click(tab, cx);
                window.render_frame(cx);
                assert_eq!(page.read(cx).futures.read(cx).days, days);
                assert_eq!(
                    page.read(cx).scroll.offset(),
                    before,
                    "{tab}: the page moved"
                );
                assert_eq!(
                    window.find("futures-1M").bounds(),
                    tab_at,
                    "{tab}: the tabs moved"
                );
                assert_eq!(
                    window.find("futures-chart").bounds().size,
                    chart.size,
                    "{tab}: the chart changed size"
                );
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    async fn choosing_a_tab_changes_the_fan(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: P::default(),
                    size: size(px(1000.), px(700.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| {
                cx.new(|_| {
                    let mut v = FuturesView::new();
                    v.preload("X", 100.0, fake(21));
                    v.preload("X", 100.0, fake(250));
                    v
                })
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let month = view.read(cx).shown().unwrap().projection.fan.len();
            assert_eq!(month, 21);
            window.click("futures-1Y", cx);
            let v = view.read(cx);
            assert_eq!(v.days, 250);
            assert_eq!(v.shown().unwrap().projection.fan.last().unwrap().day, 250);
            assert_ne!(v.shown().unwrap().projection.fan.len(), month);
        })
        .unwrap();
    }

    #[gpui_kit::test]
    async fn the_wheel_steps_through_ranges(cx: &mut TestAppContext) {
        use gpui_kit::{ScrollDelta, point};
        cx.update(gpui_kit::init);
        let (window, view) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: P::default(),
                    size: size(px(1000.), px(900.)),
                })),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| {
                cx.new(|_| {
                    let mut v = FuturesView::new();
                    for d in [21, 63] {
                        v.preload("X", 100.0, fake(d));
                    }
                    v
                })
            })
            .expect("window")
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            // A plain wheel scrolls the page and leaves the range alone.
            window.scroll(
                "futures-chart",
                ScrollDelta::Pixels(point(px(0.), px(-300.))),
                cx,
            );
            assert_eq!(view.read(cx).days, 21);
            // Ctrl + wheel: a little does nothing; a full step down zooms out to the next range.
            crate::chart::test_util::ctrl_scroll(window, "futures-chart", -30., cx);
            assert_eq!(view.read(cx).days, 21);
            crate::chart::test_util::ctrl_scroll(window, "futures-chart", -90., cx);
            assert_eq!(view.read(cx).days, 63);
            crate::chart::test_util::ctrl_scroll(window, "futures-chart", 120., cx);
            assert_eq!(view.read(cx).days, 21);
        })
        .unwrap();
    }
}
