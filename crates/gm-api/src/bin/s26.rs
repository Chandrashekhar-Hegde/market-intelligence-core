//! CHART-TO-QUANT §26, run as written there before any result was seen (0.38, #381).
//!
//! `cargo run --release -p gm-api --bin s26 -- a <minutes dir>` (the Upstox cache,
//! `target/upstox/1m`); writes `target/s26/a.md` and `a.json`.
//!
//! **A. Can we say where noise reaches?** At 10:15 each day, for each share, a stop d =
//! σ_T·Φ⁻¹(1 − q/2) for q = 10%, 20%, 30% (the reflection principle), σ_T for 10:15–15:15 from HAR
//! (Corsi 2009) or a constant σ, both fitted only on earlier days and scaled by the share's
//! time-of-day profile. Watched by minute lows/highs (plain formula) and by closes only (the stop
//! moved out by BGK's 0.5826·σ_1m). Scored by year: the share touched against q; the 15:15 close
//! inside a 90% range; Brier on fixed 0.5%, 1%, 2% stops, HAR against the constant.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{Datelike, TimeZone};
use gm_domain::analysis::learner::{IST, Learner, MARKS, SQUARE_OFF_BAR, day_of, minute_of};
use gm_domain::analysis::numeric;
use serde_json::json;
use statrs::distribution::{ContinuousCDF, Normal};

/// 10:15 and 15:15 IST, minutes after midnight: the window A forecasts.
const FROM: u32 = 615;
const TO: u32 = 915;
/// HAR is fitted once this many days are behind it; the profile looks back this far.
const MIN_FIT: usize = 60;
const PROFILE_DAYS: usize = 60;
/// Broadie, Glasserman & Kou (1997): −ζ(1/2)/√(2π).
const BGK: f64 = 0.5826;

/// One minute: minute of the IST day and its prices.
#[derive(Clone, Copy)]
struct Min {
    minute: u32,
    high: f64,
    low: f64,
    close: f64,
}

/// One share's sessions: (year, minutes in order).
fn sessions(dir: &Path) -> anyhow::Result<Vec<(i32, Vec<Min>)>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let mut days: BTreeMap<i64, (i32, Vec<Min>)> = BTreeMap::new();
    let tz = chrono::FixedOffset::east_opt(IST as i32).expect("IST");
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
            if v.len() != 6 || v[4] <= 0.0 || v[2] < v[3] {
                continue;
            }
            let t = v[0] as i64;
            let minute = ((t + IST).rem_euclid(86_400) / 60) as u32;
            // 09:15 to 15:29 bars only: the session, not the closing auction's prints.
            if !(555..930).contains(&minute) {
                continue;
            }
            let year = tz.timestamp_opt(t, 0).single().map_or(0, |d| d.year());
            days.entry((t + IST).div_euclid(86_400))
                .or_insert_with(|| (year, Vec::new()))
                .1
                .push(Min {
                    minute,
                    high: v[2],
                    low: v[3],
                    close: v[4],
                });
        }
    }
    Ok(days.into_values().filter(|(_, m)| m.len() > 300).collect())
}

/// Realised variance of the whole day and of the window 10:15–15:15, from log returns over
/// `step` minutes (1 for A; 5 for A2, against microstructure noise).
fn variances(m: &[Min], step: u32) -> (f64, f64) {
    let on_grid: Vec<&Min> = m.iter().filter(|b| (b.minute - 554) % step == 0).collect();
    let (mut all, mut window) = (0.0, 0.0);
    for w in on_grid.windows(2) {
        let r2 = (w[1].close / w[0].close).ln().powi(2);
        all += r2;
        if w[1].minute > FROM && w[1].minute < TO {
            window += r2;
        }
    }
    (all, window)
}

/// Tallies of one cell: forecasts made and touches seen.
#[derive(Default, Clone, Copy)]
struct Tally {
    n: usize,
    hit: usize,
}

fn a(dir: &Path, step: u32, name: &str) -> anyhow::Result<()> {
    let z = Normal::new(0.0, 1.0)?;
    let qs = [0.10, 0.20, 0.30];
    let fixed: [f64; 3] = [0.005, 0.01, 0.02];
    let z90 = z.inverse_cdf(0.95);
    // (year, model, q, side, watch) → tally; (year, model) → close in range; Brier sums.
    let mut touch: BTreeMap<(i32, &str, usize, &str, &str), Tally> = BTreeMap::new();
    let mut range: BTreeMap<(i32, &str), Tally> = BTreeMap::new();
    let mut brier: BTreeMap<(i32, &str), (f64, usize)> = BTreeMap::new();
    // A3: each share-day's largest move against a long and a short, in units of HAR's σ_T.
    let mut excursions: Vec<(i32, f64, f64)> = Vec::new();
    let mut shares: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    shares.sort();
    for (k, share) in shares.iter().enumerate() {
        let days = sessions(share)?;
        let var: Vec<(f64, f64)> = days.iter().map(|(_, m)| variances(m, step)).collect();
        let rv: Vec<f64> = var.iter().map(|v| v.0).collect();
        for d in (22 + MIN_FIT)..days.len() {
            // HAR on days before d only: rv_t on rv_{t−1}, the last 5 and the last 22.
            let har_row = |t: usize| {
                vec![
                    1.0,
                    rv[t - 1],
                    numeric::mean(&rv[t - 5..t]),
                    numeric::mean(&rv[t - 22..t]),
                ]
            };
            let rows: Vec<Vec<f64>> = (22..d).map(har_row).collect();
            let y: Vec<f64> = rv[22..d].to_vec();
            let Some(fit) = numeric::ols(&rows, &y) else {
                continue;
            };
            let x = har_row(d);
            let har = fit.coef.iter().zip(&x).map(|(b, x)| b * x).sum::<f64>();
            let constant = numeric::mean(&rv[..d]);
            let past = &var[d - PROFILE_DAYS..d];
            let profile =
                past.iter().map(|v| v.1).sum::<f64>() / past.iter().map(|v| v.0).sum::<f64>();
            let (year, m) = &days[d];
            let Some(at) = m.iter().position(|b| b.minute == FROM - 1) else {
                continue;
            };
            let entry = m[at].close;
            let window: Vec<&Min> = m[at + 1..].iter().filter(|b| b.minute < TO).collect();
            let Some(last) = window.last() else {
                continue;
            };
            if last.minute != TO - 1 {
                continue;
            }
            let minutes = f64::from(TO - FROM);
            for (model, v) in [("HAR", har), ("constant σ", constant)] {
                if v.is_nan() || v <= 0.0 {
                    continue;
                }
                let sigma = (v * profile).sqrt();
                let sigma_1m = sigma / minutes.sqrt();
                if model == "HAR" {
                    let low = window.iter().map(|b| b.low).fold(f64::MAX, f64::min);
                    let high = window.iter().map(|b| b.high).fold(f64::MIN, f64::max);
                    excursions.push((
                        *year,
                        (entry / low).ln().max(0.0) / sigma,
                        (high / entry).ln().max(0.0) / sigma,
                    ));
                }
                for (qi, q) in qs.iter().enumerate() {
                    let dist = sigma * z.inverse_cdf(1.0 - q / 2.0);
                    let shifted = dist + BGK * sigma_1m;
                    let low = entry * (-dist).exp();
                    let high = entry * dist.exp();
                    let (low_c, high_c) = (entry * (-shifted).exp(), entry * shifted.exp());
                    let seen = [
                        ("long", "lows", window.iter().any(|b| b.low <= low)),
                        ("short", "highs", window.iter().any(|b| b.high >= high)),
                        ("long", "closes", window.iter().any(|b| b.close <= low_c)),
                        ("short", "closes", window.iter().any(|b| b.close >= high_c)),
                    ];
                    for (side, watch, hit) in seen {
                        let w = if watch == "closes" {
                            "closes"
                        } else {
                            "lows/highs"
                        };
                        let t = touch.entry((*year, model, qi, side, w)).or_default();
                        t.n += 1;
                        t.hit += usize::from(hit);
                    }
                }
                let r = range.entry((*year, model)).or_default();
                r.n += 1;
                r.hit += usize::from((last.close / entry).ln().abs() <= z90 * sigma);
                let b = brier.entry((*year, model)).or_default();
                for f in fixed {
                    for (dist, hit) in [
                        (
                            -(1.0 - f).ln(),
                            window.iter().any(|x| x.low <= entry * (1.0 - f)),
                        ),
                        (
                            (1.0 + f).ln(),
                            window.iter().any(|x| x.high >= entry * (1.0 + f)),
                        ),
                    ] {
                        let p = (2.0 * z.cdf(-dist / sigma)).min(1.0);
                        b.0 += (p - f64::from(u8::from(hit))).powi(2);
                        b.1 += 1;
                    }
                }
            }
        }
        eprintln!("A {}/{} {}", k + 1, shares.len(), share.display());
    }
    let years: Vec<i32> = range
        .keys()
        .map(|k| k.0)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut md = String::from(
        "## A. Touch chance against q, by year (share-days)\n\n| Model | Watched | Side | q |",
    );
    for y in &years {
        md += &format!(" {y} |");
    }
    md += " Within ±5 points every year |\n|---|---|---|---|";
    md += &"---|".repeat(years.len() + 1);
    md += "\n";
    let mut cells = Vec::new();
    for model in ["HAR", "constant σ"] {
        for w in ["lows/highs", "closes"] {
            for side in ["long", "short"] {
                for (qi, q) in qs.iter().enumerate() {
                    md += &format!("| {model} | {w} | {side} | {:.0}% |", q * 100.0);
                    let mut ok = true;
                    for y in &years {
                        let t = touch
                            .get(&(*y, model, qi, side, w))
                            .copied()
                            .unwrap_or_default();
                        let rate = t.hit as f64 / t.n.max(1) as f64;
                        ok &= (rate - q).abs() <= 0.05;
                        md += &format!(" {:.1}% ({}) |", rate * 100.0, t.n);
                        cells.push(json!({"year": y, "model": model, "watch": w, "side": side, "q": q, "n": t.n, "touched": rate}));
                    }
                    md += if ok { " yes |\n" } else { " no |\n" };
                }
            }
        }
    }
    md += "\n## A. The 15:15 close inside the 90% range, and Brier on fixed stops\n\n| Model | Year | Days | Inside 90% | Brier |\n|---|---|---|---|---|\n";
    let mut other = Vec::new();
    for model in ["HAR", "constant σ"] {
        for y in &years {
            let r = range.get(&(*y, model)).copied().unwrap_or_default();
            let b = brier.get(&(*y, model)).copied().unwrap_or((0.0, 0));
            let inside = r.hit as f64 / r.n.max(1) as f64;
            let score = b.0 / b.1.max(1) as f64;
            md += &format!(
                "| {model} | {y} | {} | {:.1}% | {score:.4} |\n",
                r.n,
                inside * 100.0
            );
            other.push(json!({"year": y, "model": model, "days": r.n, "inside_90": inside, "brier": score}));
        }
    }
    if name == "a3" {
        // k(q): the multiple 2022–23's share-days reached with frequency q (both sides pooled).
        let mut fit: Vec<f64> = excursions
            .iter()
            .filter(|e| e.0 <= 2023)
            .flat_map(|e| [e.1, e.2])
            .collect();
        fit.sort_by(f64::total_cmp);
        md += "\n## A3. The multiple fitted on 2022–23, judged on 2024–26 (lows and highs, both sides)\n\n| q | k(q) fitted | Brownian Φ⁻¹(1 − q/2) |";
        let test_years: Vec<i32> = years.iter().copied().filter(|y| *y >= 2024).collect();
        for y in &test_years {
            md += &format!(" {y} |");
        }
        md += " Within ±5 points every year |\n|---|---|---|";
        md += &"---|".repeat(test_years.len() + 1);
        md += "\n";
        for q in qs {
            let k = numeric::quantile_sorted(&fit, 1.0 - q);
            md += &format!(
                "| {:.0}% | {k:.3} | {:.3} |",
                q * 100.0,
                z.inverse_cdf(1.0 - q / 2.0)
            );
            let mut ok = true;
            for y in &test_years {
                let days: Vec<&(i32, f64, f64)> = excursions.iter().filter(|e| e.0 == *y).collect();
                let hits = days
                    .iter()
                    .map(|e| usize::from(e.1 >= k) + usize::from(e.2 >= k))
                    .sum::<usize>();
                let rate = hits as f64 / (2 * days.len()).max(1) as f64;
                ok &= (rate - q).abs() <= 0.05;
                md += &format!(" {:.1}% |", rate * 100.0);
            }
            md += if ok { " yes |\n" } else { " no |\n" };
        }
    }
    std::fs::create_dir_all("target/s26")?;
    std::fs::write(format!("target/s26/{name}.md"), &md)?;
    std::fs::write(
        format!("target/s26/{name}.json"),
        serde_json::to_string_pretty(&json!({"touch": cells, "range_brier": other}))?,
    )?;
    println!("{md}");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// B, C, D and F: trading rules through the replay engine, judged by §26's bar.

use gm_domain::analysis::replay::{self, Candle, Entry, Order, Side, Strategy};

/// One share's session minutes as candles, with each minute's volume beside it.
fn load(dir: &Path) -> anyhow::Result<(Vec<Candle>, Vec<f64>)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let (mut c, mut v) = (Vec::new(), Vec::new());
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let x: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
            if x.len() != 6 || x[4] <= 0.0 || x[2] < x[3] {
                continue;
            }
            let t = x[0] as i64;
            if !(555..930).contains(&minute_of(t)) {
                continue;
            }
            c.push(Candle {
                t,
                end: t + 60,
                open: x[1],
                high: x[2],
                low: x[3],
                close: x[4],
            });
            v.push(x[5]);
        }
    }
    Ok((c, v))
}

/// An order with no protective stop (a stop no price reaches), out at `exit_by`.
fn plain(side: Side, close: f64, exit_by: i64) -> Order {
    let stop = if side == Side::Long { 0.0 } else { close * 1e6 };
    Order {
        side,
        entry: Entry::NextOpen,
        stop,
        exit_by,
    }
}

fn side_of(x: f64) -> Option<Side> {
    (x > 0.0)
        .then_some(Side::Long)
        .or((x < 0.0).then_some(Side::Short))
}

/// B: the first half hour's return (previous close to 09:45) sets the side at 14:45.
struct Momentum {
    long_only: bool,
    day: i64,
    prev_close: f64,
    last_close: f64,
    signal: Option<f64>,
}
impl Strategy for Momentum {
    fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
        let c = seen.last()?;
        if day_of(c.t) != self.day {
            self.day = day_of(c.t);
            self.prev_close = self.last_close;
            self.signal = None;
        }
        self.last_close = c.close;
        match minute_of(c.t) {
            584 if self.prev_close > 0.0 => self.signal = Some(c.close / self.prev_close - 1.0),
            884 => {
                let side = side_of(self.signal?)?;
                if self.long_only && side == Side::Short {
                    return None;
                }
                return Some(plain(side, c.close, c.t + 30 * 60));
            }
            _ => {}
        }
        None
    }
}

/// C: each half-hour slot traded in the direction of the same slot on earlier days.
struct Slots {
    days: usize,
    day: i64,
    start: BTreeMap<u32, f64>,
    history: BTreeMap<u32, std::collections::VecDeque<f64>>,
}
impl Strategy for Slots {
    fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
        let c = seen.last()?;
        if day_of(c.t) != self.day {
            self.day = day_of(c.t);
            self.start.clear();
        }
        let m = minute_of(c.t);
        // A slot that started at s closes at the bar starting s + 29: record its return.
        if let Some(s) = MARKS.iter().find(|s| **s + 29 == m)
            && let Some(p) = self.start.remove(s)
        {
            let h = self.history.entry(*s).or_default();
            h.push_back(c.close / p - 1.0);
            if h.len() > self.days {
                h.pop_front();
            }
        }
        let s = MARKS.iter().find(|s| **s == m + 1)?;
        self.start.insert(*s, c.close);
        let h = self.history.get(s)?;
        if h.len() < self.days {
            return None;
        }
        let side = side_of(h.iter().sum::<f64>())?;
        Some(plain(side, c.close, c.t + 30 * 60))
    }
}

/// D: the shares picked at each (day, mark) by the cross-section, decided at the bar before.
struct Picked {
    picks: std::collections::HashMap<(i64, u32), Side>,
}
impl Strategy for Picked {
    fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
        let c = seen.last()?;
        let side = *self.picks.get(&(day_of(c.t), minute_of(c.t) + 1))?;
        Some(plain(side, c.close, c.t + 30 * 60))
    }
}

/// F: the noise-area breakout with a VWAP trail (Zarattini, Aziz & Barbon 2024).
struct NoiseArea<'a> {
    volume: &'a [f64],
    day: i64,
    open: f64,
    prev_close: f64,
    last_close: f64,
    pv: f64,
    v: f64,
    today: Vec<(u32, f64)>,
    history: BTreeMap<u32, std::collections::VecDeque<f64>>,
}
impl NoiseArea<'_> {
    /// Brings the day's state up to the last bar seen; the bounds at this bar if it is a check.
    fn update(&mut self, seen: &[Candle]) -> Option<(f64, f64, f64)> {
        let c = seen.last()?;
        if day_of(c.t) != self.day {
            for (m, x) in self.today.drain(..) {
                let h = self.history.entry(m).or_default();
                h.push_back(x);
                if h.len() > 14 {
                    h.pop_front();
                }
            }
            self.day = day_of(c.t);
            self.prev_close = self.last_close;
            self.open = c.open;
            (self.pv, self.v) = (0.0, 0.0);
        }
        self.last_close = c.close;
        let vol = self.volume[seen.len() - 1].max(1.0);
        self.pv += (c.high + c.low + c.close) / 3.0 * vol;
        self.v += vol;
        let m = minute_of(c.t);
        self.today.push((m, (c.close / self.open - 1.0).abs()));
        if !MARKS.contains(&(m + 1)) || self.prev_close <= 0.0 {
            return None;
        }
        let h = self.history.get(&m).filter(|h| h.len() == 14)?;
        let sigma = h.iter().sum::<f64>() / 14.0;
        let upper = self.open.max(self.prev_close) * (1.0 + sigma);
        let lower = self.open.min(self.prev_close) * (1.0 - sigma);
        Some((upper, lower, self.pv / self.v))
    }
}
impl Strategy for NoiseArea<'_> {
    fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
        let (upper, lower, vwap) = self.update(seen)?;
        let c = seen.last()?;
        let exit_by = c.t + i64::from(SQUARE_OFF_BAR - minute_of(c.t)) * 60;
        if c.close > upper {
            let stop = if vwap < c.close {
                upper.max(vwap)
            } else {
                upper
            };
            Some(Order {
                side: Side::Long,
                entry: Entry::NextOpen,
                stop,
                exit_by,
            })
        } else if c.close < lower {
            let stop = if vwap > c.close {
                lower.min(vwap)
            } else {
                lower
            };
            Some(Order {
                side: Side::Short,
                entry: Entry::NextOpen,
                stop,
                exit_by,
            })
        } else {
            None
        }
    }
    fn trail(&mut self, seen: &[Candle], side: Side, stop: f64) -> f64 {
        let Some((upper, lower, vwap)) = self.update(seen) else {
            return stop;
        };
        let c = seen.last().map_or(0.0, |c| c.close);
        match side {
            Side::Long if vwap < c => upper.max(vwap),
            Side::Long => upper,
            Side::Short if vwap > c => lower.min(vwap),
            Side::Short => lower,
        }
    }
}

/// A rule's trades: (day, year, return after costs).
type Trades = Vec<(i64, i32, f64)>;

fn intraday(dir: &Path) -> anyhow::Result<()> {
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    // The signal test, before any level: no day limit, one position at a time.
    let level = replay::Level {
        risk_share: 0.005,
        day_loss: 1.0,
        leverage: 1.0,
    };
    let tz = chrono::FixedOffset::east_opt(IST as i32).expect("IST");
    let year = |t: i64| tz.timestamp_opt(t, 0).single().map_or(0, |d| d.year());
    let mut shares: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    shares.sort();
    // D, pass 1: every share's last-30-minute return at each mark, then the extremes.
    let mut at_mark: BTreeMap<(i64, u32), Vec<(usize, f64)>> = BTreeMap::new();
    for (k, share) in shares.iter().enumerate() {
        let (c, _) = load(share)?;
        let mut by_minute: std::collections::HashMap<(i64, u32), f64> = Default::default();
        for x in &c {
            by_minute.insert((day_of(x.t), minute_of(x.t)), x.close);
        }
        for (&(d, m), &close) in &by_minute {
            if MARKS.contains(&(m + 1))
                && let Some(before) = by_minute.get(&(d, m - 30))
            {
                at_mark
                    .entry((d, m + 1))
                    .or_default()
                    .push((k, close / before - 1.0));
            }
        }
    }
    let mut picks: Vec<[std::collections::HashMap<(i64, u32), Side>; 2]> =
        (0..shares.len()).map(|_| Default::default()).collect();
    for (key, mut v) in at_mark {
        if v.len() < 50 {
            continue;
        }
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (k, _) in &v[..10] {
            picks[*k][0].insert(key, Side::Long);
        }
        for (k, _) in &v[v.len() - 10..] {
            picks[*k][1].insert(key, Side::Short);
        }
    }
    let names = [
        "B. Momentum, both sides",
        "B. Momentum, long only",
        "C. Same slot yesterday",
        "C. Same slot, last 5 days",
        "D. Losers bought",
        "D. Winners shorted",
        "F. Noise-area breakout",
        "E. Learner, λ 0.99",
        "E. Learner, λ 0.995",
        "E. Learner, λ 0.999",
    ];
    let mut trades: Vec<Trades> = vec![Vec::new(); names.len()];
    for (k, share) in shares.iter().enumerate() {
        let (c, v) = load(share)?;
        let mut runs: Vec<Box<dyn Strategy + '_>> = vec![
            Box::new(Momentum {
                long_only: false,
                day: 0,
                prev_close: 0.0,
                last_close: 0.0,
                signal: None,
            }),
            Box::new(Momentum {
                long_only: true,
                day: 0,
                prev_close: 0.0,
                last_close: 0.0,
                signal: None,
            }),
            Box::new(Slots {
                days: 1,
                day: 0,
                start: Default::default(),
                history: Default::default(),
            }),
            Box::new(Slots {
                days: 5,
                day: 0,
                start: Default::default(),
                history: Default::default(),
            }),
            Box::new(Picked {
                picks: std::mem::take(&mut picks[k][0]),
            }),
            Box::new(Picked {
                picks: std::mem::take(&mut picks[k][1]),
            }),
            Box::new(NoiseArea {
                volume: &v,
                day: 0,
                open: 0.0,
                prev_close: 0.0,
                last_close: 0.0,
                pv: 0.0,
                v: 0.0,
                today: Vec::new(),
                history: Default::default(),
            }),
            Box::new(Learner::new(&v, 0.99, cost)),
            Box::new(Learner::new(&v, 0.995, cost)),
            Box::new(Learner::new(&v, 0.999, cost)),
        ];
        for (r, s) in runs.iter_mut().enumerate() {
            let out = replay::run(&c, s.as_mut(), cost, level);
            trades[r].extend(out.trades.iter().filter(|t| !t.at_end).map(|t| {
                let at = c[t.entry_bar].t;
                (day_of(at), year(at), t.ret)
            }));
        }
        eprintln!("rules {}/{}", k + 1, shares.len());
    }
    // E as registered: λ chosen on 2022 alone, then judged on 2023–26 (3 of 4 years up).
    let mean_in = |r: usize, keep: &dyn Fn(i32) -> bool| {
        let x: Vec<f64> = trades[r]
            .iter()
            .filter(|t| keep(t.1))
            .map(|t| t.2)
            .collect();
        (numeric::mean(&x), x.len())
    };
    let chosen = (7..10)
        .max_by(|a, b| {
            mean_in(*a, &|y| y == 2022)
                .0
                .total_cmp(&mean_in(*b, &|y| y == 2022).0)
        })
        .expect("three");
    let mut by_day: BTreeMap<i64, (i32, f64, usize)> = BTreeMap::new();
    for (d, y, r) in trades[chosen].iter().filter(|t| t.1 >= 2023) {
        let x = by_day.entry(*d).or_insert((*y, 0.0, 0));
        x.1 += r;
        x.2 += 1;
    }
    let daily: Vec<f64> = by_day.values().map(|x| x.1 / x.2 as f64).collect();
    let up = (2023..=2026)
        .filter(|y| {
            let v: Vec<f64> = by_day
                .values()
                .filter(|x| x.0 == *y)
                .map(|x| x.1 / x.2 as f64)
                .collect();
            !v.is_empty() && numeric::mean(&v) > 0.0
        })
        .count();
    let (m, n) = mean_in(chosen, &|y| y >= 2023);
    let t = numeric::t_stat(&daily);
    let e_line = format!(
        "\nE: λ chosen on 2022 = {} (2022 average trade {:+.3}%, {} trades). On 2023–26: {n} trades, average {:+.3}%, t {t:.1} over {} days, {up}/4 years up. Passes: {}.\n",
        names[chosen],
        mean_in(chosen, &|y| y == 2022).0 * 100.0,
        mean_in(chosen, &|y| y == 2022).1,
        m * 100.0,
        daily.len(),
        if t >= gm_api::tries::bar() && up >= 3 {
            "yes"
        } else {
            "no"
        },
    );
    judge(&names, &trades, cost)?;
    println!("{e_line}");
    let mut md = std::fs::read_to_string("target/s26/intraday.md")?;
    md += &e_line;
    std::fs::write("target/s26/intraday.md", md)?;
    Ok(())
}

/// §26's bar for each rule, written to target/s26/intraday.md.
fn judge(names: &[&str], trades: &[Trades], cost: f64) -> anyhow::Result<()> {
    use gm_domain::analysis::{evaluate, setup};
    let bar = gm_api::tries::bar();
    let z = Normal::new(0.0, 1.0)?;
    // Each rule's daily means (the average trade that day), by day.
    let daily: Vec<BTreeMap<i64, (i32, f64)>> = trades
        .iter()
        .map(|t| {
            let mut by: BTreeMap<i64, (i32, f64, usize)> = BTreeMap::new();
            for (d, y, r) in t {
                let e = by.entry(*d).or_insert((*y, 0.0, 0));
                e.1 += r;
                e.2 += 1;
            }
            by.into_iter()
                .map(|(d, (y, s, n))| (d, (y, s / n as f64)))
                .collect()
        })
        .collect();
    let sharpe = |x: &[f64]| numeric::mean(x) / numeric::variance(x).sqrt().max(1e-12);
    let srs: Vec<f64> = daily
        .iter()
        .map(|d| sharpe(&d.values().map(|v| v.1).collect::<Vec<_>>()))
        .collect();
    let var_sr = numeric::variance(&srs);
    let ts: Vec<f64> = daily
        .iter()
        .map(|d| numeric::t_stat(&d.values().map(|v| v.1).collect::<Vec<_>>()))
        .collect();
    let p: Vec<f64> = ts.iter().map(|t| 2.0 * (1.0 - z.cdf(t.abs()))).collect();
    let holm = evaluate::holm(&p, evaluate::FAMILY_ALPHA);
    // PBO across the rules: their daily means on the days any traded (0 when a rule didn't).
    let all_days: std::collections::BTreeSet<i64> =
        daily.iter().flat_map(|d| d.keys().copied()).collect();
    let perf: Vec<Vec<f64>> = all_days
        .iter()
        .map(|d| {
            daily
                .iter()
                .map(|x| x.get(d).map_or(0.0, |v| v.1))
                .collect()
        })
        .collect();
    let pbo = evaluate::pbo(&perf, 10).unwrap_or(f64::NAN);
    let mut md = format!(
        "## B, C, D, F (cost {:.3}% a round trip; bar |t| ≥ {bar:.2}; PBO across these rules {pbo:.2})\n\n| Rule | Trades | Days | Average trade | t (days) | 2022 | 2023 | 2024 | 2025 | 2026 | Years up | Deflated Sharpe | Placebo p | Holm | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        cost * 100.0
    );
    let mut rows = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let x: Vec<f64> = daily[i].values().map(|v| v.1).collect();
        let n = x.len();
        let mean_d = numeric::mean(&x);
        let sd = numeric::variance(&x).sqrt().max(1e-12);
        let skew = x.iter().map(|v| ((v - mean_d) / sd).powi(3)).sum::<f64>() / n.max(1) as f64;
        let kurt = x.iter().map(|v| ((v - mean_d) / sd).powi(4)).sum::<f64>() / n.max(1) as f64;
        let dsr = setup::deflated_sharpe(srs[i], n, skew, kurt, 21, var_sr);
        let by_year = |y: i32| {
            let v: Vec<f64> = daily[i]
                .values()
                .filter(|v| v.0 == y)
                .map(|v| v.1)
                .collect();
            if v.is_empty() {
                f64::NAN
            } else {
                numeric::mean(&v)
            }
        };
        let years: Vec<f64> = (2022..=2026).map(by_year).collect();
        let up = years.iter().filter(|m| **m > 0.0).count();
        let rets: Vec<f64> = trades[i].iter().map(|t| t.2).collect();
        let mean_t = numeric::mean(&rets);
        // Placebo: the same entries and exits, each side at random.
        let pool: Vec<f64> = rets.iter().flat_map(|r| [*r, -(r + cost) - cost]).collect();
        let placebo = evaluate::placebo_p(mean_t, &pool, rets.len(), 199, 26).unwrap_or(1.0);
        let pass = ts[i] >= bar && holm[i] && up >= 4 && dsr >= 0.95 && pbo < 0.2 && placebo < 0.01;
        md += &format!(
            "| {name} | {} | {n} | {:+.3}% | {:.1} | {} | {up}/5 | {dsr:.2} | {placebo:.3} | {} | {} |\n",
            rets.len(),
            mean_t * 100.0,
            ts[i],
            years
                .iter()
                .map(|m| format!("{:+.3}%", m * 100.0))
                .collect::<Vec<_>>()
                .join(" | "),
            if holm[i] { "yes" } else { "no" },
            if pass { "**yes**" } else { "no" },
        );
        rows.push(json!({"rule": name, "trades": rets.len(), "days": n, "mean_trade": mean_t, "t_days": ts[i],
            "years": years, "years_up": up, "dsr": dsr, "placebo_p": placebo, "holm": holm[i], "passes": pass}));
    }
    std::fs::create_dir_all("target/s26")?;
    std::fs::write("target/s26/intraday.md", &md)?;
    std::fs::write(
        "target/s26/intraday.json",
        serde_json::to_string_pretty(
            &json!({"bar": bar, "pbo": pbo, "cost": cost, "rules": rows}),
        )?,
    )?;
    println!("{md}");
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// G: the swing stop on the lean's Buy now days, against seven alternatives and no stop.

/// One session of one share: (session index, open, high, low, close, previous close, value).
type Day = (usize, f64, f64, f64, f64, f64, f64);

fn swing(dir: &Path) -> anyhow::Result<()> {
    use gm_domain::analysis::lean::{self, State};
    use gm_domain::analysis::timeframe;
    let cost = gm_domain::asset::EQUITY_DELIVERY.rate;
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    files.sort();
    let dates: Vec<chrono::NaiveDate> = files
        .iter()
        .filter_map(|f| f.file_stem()?.to_str()?.parse().ok())
        .collect();
    let mut series: std::collections::HashMap<String, Vec<Day>> = Default::default();
    let mut names: std::collections::HashMap<String, String> = Default::default();
    for (k, f) in files.iter().enumerate() {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if let Some(name) = v.get(7).filter(|x| !x.is_empty()) {
                names.insert(v[0].to_string(), name.to_string());
            }
            if let (Some(o), Some(h), Some(l), Some(c), Some(pc), Some(vol)) =
                (n(1), n(2), n(3), n(4), n(5), n(6))
                && c > 0.0
                && pc > 0.0
                && h >= l
            {
                series
                    .entry(v[0].to_string())
                    .or_default()
                    .push((k, o, h, l, c, pc, c * vol));
            }
        }
    }
    series.retain(|s, _| !gm_domain::analysis::screen::is_etf(s, names.get(s).map(String::as_str)));
    let month_starts: Vec<usize> = (1..dates.len())
        .filter(|&i| dates[i].month() != dates[i - 1].month() && dates[i].year() >= 2016)
        .collect();
    let last = dates.len() - 1;
    let names_g = [
        "Today's: the 200-day average or 4%, whichever is closer",
        "No stop",
        "Fixed 8%",
        "2× ATR(14)",
        "3× ATR(14)",
        "Trailing 10%",
        "Trailing 15%",
        "Trailing 20%",
        "Chandelier: 3× ATR under the highest high",
    ];
    // Per variant: (month start session, return after costs).
    let mut out: Vec<Vec<(usize, f64)>> = vec![Vec::new(); names_g.len()];
    for rows in series.values() {
        if rows.len() < 300 {
            continue;
        }
        // Split-adjusted closes chained from NSE's previous close; the day's factor adjusts its
        // open, high and low the same way.
        let mut level = vec![rows[0].4; rows.len()];
        for k in 1..rows.len() {
            let r = gm_domain::quality::real_move(rows[k].4, rows[k].5).exp();
            level[k] = level[k - 1] * if r.is_finite() && r > 0.0 { r } else { 1.0 };
        }
        let f: Vec<f64> = rows.iter().zip(&level).map(|(r, l)| l / r.4).collect();
        let candles: Vec<Candle> = rows
            .iter()
            .zip(&f)
            .map(|(r, f)| Candle {
                t: r.0 as i64,
                end: r.0 as i64 + 1,
                open: r.1 * f,
                high: r.2 * f,
                low: r.3 * f,
                close: r.4 * f,
            })
            .collect();
        let atr = timeframe::atr_wilder(&candles, 14);
        let pats = lean::patterns(&level);
        let at: std::collections::HashMap<usize, usize> =
            rows.iter().enumerate().map(|(i, r)| (r.0, i)).collect();
        for &s in &month_starts {
            let Some(&i) = at.get(&s) else { continue };
            let Some(p) = pats[i] else { continue };
            let buy = p[0] == State::For
                && p[1] == State::For
                && p[2] == State::For
                && p[3] != State::Against;
            if !buy || i < lean::TREND_DAYS || s + lean::HORIZON > last || !atr[i].is_finite() {
                continue;
            }
            let mut v: Vec<f64> = rows[i - 20..i].iter().map(|r| r.6).collect();
            v.sort_by(f64::total_cmp);
            if v[10] < 1e7 {
                continue;
            }
            let entry = level[i];
            let avg200 = numeric::mean(&level[i + 1 - lean::TREND_DAYS..=i]);
            let a = atr[i];
            // (initial stop, trailing share under the highest high, chandelier multiple)
            let plans: [(f64, Option<f64>, Option<f64>); 9] = [
                (avg200.max(entry * 0.96), None, None),
                (0.0, None, None),
                (entry * 0.92, None, None),
                (entry - 2.0 * a, None, None),
                (entry - 3.0 * a, None, None),
                (entry * 0.90, Some(0.10), None),
                (entry * 0.85, Some(0.15), None),
                (entry * 0.80, Some(0.20), None),
                (entry - 3.0 * a, None, Some(3.0)),
            ];
            let days: Vec<usize> = (i + 1..rows.len())
                .take_while(|&k| rows[k].0 <= s + lean::HORIZON)
                .collect();
            for (g, (stop0, trail, chand)) in plans.iter().enumerate() {
                let (mut stop, mut high) = (*stop0, entry);
                let mut exit = days.last().map_or(entry, |&k| candles[k].close);
                for &k in &days {
                    let c = &candles[k];
                    if c.open <= stop {
                        exit = c.open;
                        break;
                    }
                    if c.low <= stop {
                        exit = stop;
                        break;
                    }
                    high = high.max(c.high);
                    if let Some(x) = trail {
                        stop = stop.max(high * (1.0 - x));
                    }
                    if let Some(m) = chand {
                        stop = stop.max(high - m * a);
                    }
                }
                out[g].push((s, exit / entry - 1.0 - cost));
            }
        }
    }
    // Judged against today's stop: the difference each month, by period, and the worst 5%.
    let bar = gm_api::tries::bar();
    let periods = [
        (2016, 2017),
        (2018, 2019),
        (2020, 2021),
        (2022, 2023),
        (2024, 2026),
    ];
    let monthly = |g: usize| -> BTreeMap<usize, f64> {
        let mut by: BTreeMap<usize, (f64, usize)> = BTreeMap::new();
        for (s, r) in &out[g] {
            let e = by.entry(*s).or_default();
            e.0 += r;
            e.1 += 1;
        }
        by.into_iter()
            .map(|(s, (t, n))| (s, t / n as f64))
            .collect()
    };
    let base = monthly(0);
    let worst = |g: usize| {
        let x: Vec<f64> = numeric::sorted(&out[g].iter().map(|x| x.1).collect::<Vec<_>>());
        numeric::quantile_sorted(&x, 0.05)
    };
    let mut md = format!(
        "## G. The swing stop on Buy now days (NSE, month starts 2016 on, 21 sessions, {:.2}% a round trip; bar t ≥ {bar:.2})\n\n| Stop | Trades | Average trade | Worst 5% | Against today's, a month | t (months) | 2016–17 | 2018–19 | 2020–21 | 2022–23 | 2024–26 | Replaces today's |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        cost * 100.0
    );
    let mut rows_json = Vec::new();
    for (g, name) in names_g.iter().enumerate() {
        let m = monthly(g);
        let diff: Vec<(usize, f64)> = m
            .iter()
            .filter_map(|(s, r)| Some((*s, r - base.get(s)?)))
            .collect();
        let d: Vec<f64> = diff.iter().map(|x| x.1).collect();
        let t = if g == 0 { 0.0 } else { numeric::t_stat(&d) };
        let by_period: Vec<f64> = periods
            .iter()
            .map(|(a, b)| {
                let v: Vec<f64> = diff
                    .iter()
                    .filter(|(s, _)| (*a..=*b).contains(&dates[*s].year()))
                    .map(|x| x.1)
                    .collect();
                numeric::mean(&v)
            })
            .collect();
        let up = by_period.iter().filter(|x| **x > 0.0).count();
        let rets: Vec<f64> = out[g].iter().map(|x| x.1).collect();
        let replaces = g > 0 && t >= bar && up >= 4 && worst(g) >= worst(0);
        md += &format!(
            "| {name} | {} | {:+.2}% | {:+.1}% | {:+.3}% | {t:.1} | {} | {} |\n",
            rets.len(),
            numeric::mean(&rets) * 100.0,
            worst(g) * 100.0,
            numeric::mean(&d) * 100.0,
            by_period
                .iter()
                .map(|x| format!("{:+.2}%", x * 100.0))
                .collect::<Vec<_>>()
                .join(" | "),
            if g == 0 {
                "—"
            } else if replaces {
                "**yes**"
            } else {
                "no"
            },
        );
        rows_json.push(json!({"stop": name, "trades": rets.len(), "mean": numeric::mean(&rets), "worst5": worst(g),
            "vs_today": numeric::mean(&d), "t_months": t, "periods": by_period, "replaces": replaces}));
    }
    std::fs::create_dir_all("target/s26")?;
    std::fs::write("target/s26/swing.md", &md)?;
    std::fs::write(
        "target/s26/swing.json",
        serde_json::to_string_pretty(&json!({"bar": bar, "cost": cost, "stops": rows_json}))?,
    )?;
    println!("{md}");
    Ok(())
}

/// §27: the learner (§26-E, λ 0.995 frozen) scored on every prediction from 2023 on, traded or
/// not, with the whole scorecard, the heat maps and the drift alarm's constants.
fn learner(dir: &Path) -> anyhow::Result<()> {
    use gm_domain::analysis::scorecard::{self, Row};
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let level = replay::Level {
        risk_share: 0.005,
        day_loss: 1.0,
        leverage: 1.0,
    };
    let tz = chrono::FixedOffset::east_opt(IST as i32).expect("IST");
    let year = |t: i64| tz.timestamp_opt(t, 0).single().map_or(0, |d| d.year());
    let mut shares: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    shares.sort();
    let names: Vec<String> = shares
        .iter()
        .map(|p| {
            p.file_name()
                .map_or(String::new(), |n| n.to_string_lossy().into_owned())
        })
        .collect();
    let (mut rows, mut resets) = (Vec::new(), 0);
    for (k, share) in shares.iter().enumerate() {
        let (c, v) = load(share)?;
        let mut l = Learner::new(&v, 0.995, cost);
        replay::run(&c, &mut l, cost, level);
        resets += l.resets;
        rows.extend(l.scored.iter().filter(|s| year(s.t) >= 2023).map(|s| Row {
            day: day_of(s.t),
            year: year(s.t),
            mark: s.mark,
            share: k,
            pred: s.pred,
            p_up: s.p_up,
            ret: s.ret,
            cost,
        }));
        eprintln!("learner {}/{}", k + 1, shares.len());
    }
    let pooled = scorecard::card(&rows, 27).ok_or_else(|| anyhow::anyhow!("no predictions"))?;
    let years: Vec<i32> = (2023..=2026).collect();
    let by_year: Vec<(i32, scorecard::Card)> = years
        .iter()
        .filter_map(|y| {
            let r: Vec<Row> = rows.iter().filter(|r| r.year == *y).copied().collect();
            scorecard::card(&r, 27).map(|c| (*y, c))
        })
        .collect();
    let hhmm = |m: u32| format!("{:02}:{:02}", m / 60, m % 60);
    let heat_mark_year = scorecard::heat(&rows, |r| hhmm(r.mark), |r| r.year.to_string());
    let dec = scorecard::strength_deciles(&rows);
    let ranked: Vec<Row> = rows.clone();
    let mut decile_of = std::collections::HashMap::new();
    for (i, r) in ranked.iter().enumerate() {
        decile_of.insert((r.day, r.mark, r.share), dec[i]);
    }
    let heat_strength_mark = scorecard::heat(
        &rows,
        |r| format!("decile {:02}", decile_of[&(r.day, r.mark, r.share)]),
        |r| hhmm(r.mark),
    );
    let heat_share_year =
        scorecard::heat(&rows, |r| names[r.share].clone(), |r| r.year.to_string());
    // The drift alarm's constants (§27, fixed before the shadow run): per-prediction log loss
    // minus the base rate's, its mean and standard deviation on 2023–26; h = 5 sd.
    let base = pooled.up.rate;
    let clip = |p: f64| p.clamp(1e-15, 1.0 - 1e-15);
    let ll = |p: f64, up: bool| {
        -(if up {
            clip(p).ln()
        } else {
            (1.0 - clip(p)).ln()
        })
    };
    let diffs: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.p_up.map(|p| ll(p, r.up()) - ll(base, r.up())))
        .collect();
    let (d_mean, d_sd) = (numeric::mean(&diffs), numeric::variance(&diffs).sqrt());
    // Holding the bar: the tries ledger's t, and the hit rate's lower bound over the base rate
    // in at least 3 of the 4 years.
    let bar = gm_api::tries::bar();
    let years_above = by_year
        .iter()
        .filter(|(_, c)| c.hit.low > c.majority)
        .count();
    let edge = pooled.t_clustered.is_some_and(|t| t >= bar) && years_above >= 3;
    let pct = |x: f64| format!("{:.2}%", x * 100.0);
    let ci = |r: &scorecard::Rate| {
        format!(
            "{:.2}% ({:.2}–{:.2}%, n {})",
            r.rate * 100.0,
            r.low * 100.0,
            r.high * 100.0,
            r.n
        )
    };
    let mut md = format!(
        "# §27: the learner's scorecard (λ 0.995, 2023–26, every prediction)\n\n{} predictions on {} shares; the guard reset the model {resets} times.\n\n",
        pooled.n,
        shares.len()
    );
    md += "| | Pooled | 2023 | 2024 | 2025 | 2026 |\n|---|---|---|---|---|---|\n";
    let line = |name: &str, f: &dyn Fn(&scorecard::Card) -> String| {
        let mut l = format!("| {name} | {} |", f(&pooled));
        for (_, c) in &by_year {
            l += &format!(" {} |", f(c));
        }
        l + "\n"
    };
    md += &line("P(up)", &|c| ci(&c.up));
    md += &line("P(up | called up)", &|c| ci(&c.up_given_called_up));
    md += &line("P(up | called down)", &|c| ci(&c.up_given_called_down));
    md += &line("P(called up | up)", &|c| ci(&c.called_up_given_up));
    md += &line("Hit rate", &|c| ci(&c.hit));
    md += &line("Always the commoner side", &|c| pct(c.majority));
    md += &line("p (hit rate vs that)", &|c| {
        format!("{:.3}", c.hit_p_vs_majority)
    });
    md += &line("Balanced accuracy", &|c| pct(c.balanced_accuracy));
    md += &line("Matthews correlation", &|c| format!("{:+.4}", c.mcc));
    md += &line("Precision / recall / specificity / F1", &|c| {
        format!(
            "{:.3} / {:.3} / {:.3} / {:.3}",
            c.precision, c.recall, c.specificity, c.f1
        )
    });
    md += &line("Brier (base rate's)", &|c| {
        format!("{:.5} ({:.5})", c.brier, c.brier_base)
    });
    md += &line("Brier skill", &|c| format!("{:+.4}", c.brier_skill));
    md += &line("Log loss (base rate's)", &|c| {
        format!("{:.5} ({:.5})", c.log_loss, c.log_loss_base)
    });
    md += &line("ROC AUC", &|c| format!("{:.4}", c.auc));
    md += &line("Information coefficient", &|c| format!("{:+.4}", c.ic));
    md += &line("Out-of-sample R²", &|c| format!("{:+.5}", c.r2_oos));
    md += &line("Traded calls", &|c| c.trades.to_string());
    md += &line("Traded hit rate", &|c| ci(&c.traded_hit));
    md += &line("Average traded after 0.126%", &|c| {
        format!("{:+.3}%", c.mean_after_cost * 100.0)
    });
    md += &line("t (clustered by day)", &|c| {
        c.t_clustered.map_or("–".into(), |t| format!("{t:.1}"))
    });
    md += &line("Placebo p", &|c| {
        c.placebo_p.map_or("–".into(), |p| format!("{p:.3}"))
    });
    let t = &pooled.truth;
    md += &format!(
        "\n## The truth table (pooled)\n\n| | Rose | Fell |\n|---|---|---|\n| Called up (traded) | {} | {} |\n| Called down (traded) | {} | {} |\n| No trade (within the cost) | {} | {} |\n",
        t.up_up, t.up_down, t.down_up, t.down_down, t.none_up, t.none_down
    );
    md += "\n## Reliability (deciles of P(up), pooled)\n\n| Forecast | Rose | n |\n|---|---|---|\n";
    for b in &pooled.reliability {
        md += &format!("| {} | {} | {} |\n", pct(b.forecast), ci(&b.seen), b.seen.n);
    }
    let grid = |cells: &[scorecard::Cell], title: &str| {
        let cols: Vec<String> = {
            let mut c: Vec<String> = cells.iter().map(|c| c.col.clone()).collect();
            c.sort();
            c.dedup();
            c
        };
        let mut rows_k: Vec<String> = cells.iter().map(|c| c.row.clone()).collect();
        rows_k.sort();
        rows_k.dedup();
        let mut s = format!(
            "\n## Heat map: {title} (hit rate; traded average after costs)\n\n|  | {} |\n|---|{}\n",
            cols.join(" | "),
            "---|".repeat(cols.len())
        );
        for r in &rows_k {
            s += &format!("| {r} |");
            for c in &cols {
                match cells.iter().find(|x| &x.row == r && &x.col == c) {
                    Some(x) => {
                        s += &format!(
                            " {:.1}%; {} |",
                            x.hit.rate * 100.0,
                            x.mean_after_cost
                                .map_or("–".into(), |m| format!("{:+.3}%", m * 100.0))
                        )
                    }
                    None => s += " – |",
                }
            }
            s += "\n";
        }
        s
    };
    md += &grid(&heat_mark_year, "half-hour mark × year");
    md += &grid(&heat_strength_mark, "prediction-strength decile × mark");
    md += &format!(
        "\n## The drift alarm's constants (fixed here, before the shadow run)\n\nPer-prediction log loss minus the base rate's: mean {d_mean:+.6}, sd {d_sd:.6} over {} predictions. Page's CUSUM: k = 0, h = 5 sd = {:.6}.\n",
        diffs.len(),
        5.0 * d_sd
    );
    md += &format!(
        "\n## Against the bar\n\nClustered t {:.1} against the ledger's {bar:.2}; the hit rate's lower bound beat the commoner side in {years_above} of 4 years. An edge: {}.\n",
        pooled.t_clustered.unwrap_or(f64::NAN),
        if edge { "yes" } else { "no" }
    );
    std::fs::create_dir_all("target/s26")?;
    std::fs::write("target/s26/learner.md", &md)?;
    std::fs::write(
        "target/s26/learner.json",
        serde_json::to_string_pretty(&json!({
            "pooled": pooled, "by_year": by_year, "resets": resets,
            "heat_mark_year": heat_mark_year, "heat_strength_mark": heat_strength_mark,
            "heat_share_year": heat_share_year,
            "drift": {"mean": d_mean, "sd": d_sd, "k": 0.0, "h": 5.0 * d_sd, "n": diffs.len()},
            "bar": bar, "years_above": years_above, "edge": edge,
        }))?,
    )?;
    println!("{md}");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(args.get(2).map_or("target/upstox/1m", String::as_str));
    match args.get(1).map(String::as_str) {
        Some("a") => a(&dir, 1, "a"),
        Some("a2") => a(&dir, 5, "a2"),
        Some("a3") => a(&dir, 5, "a3"),
        Some("intraday") => intraday(&dir),
        Some("swing") => swing(&dir),
        Some("learner") => learner(&dir),
        _ => {
            anyhow::bail!(
                "usage: s26 a|a2|a3|intraday|learner [minutes dir] | swing [NSE daily files dir]"
            )
        }
    }
}
