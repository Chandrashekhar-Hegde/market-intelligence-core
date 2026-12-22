//! The self-learner (CHART-TO-QUANT §26-E, §27): recursive least squares with forgetting λ,
//! predicting the next 30 minutes' return at each half-hour mark from the last 30 minutes'
//! return, the day's return so far and the distance from VWAP in today's 1-minute σ. It trades
//! when the prediction's size exceeds the round-trip cost, and learns only from periods that
//! have ended.
//!
//! One copy for the study (`bin/s26`) and the app's shadow run. Every prediction is kept with
//! its outcome (`scored`), so the scorecard (`analysis::scorecard`) sees all of them, traded or
//! not. §27's guards live here: a blown-up model resets (`Rls::guard`).
use std::collections::{BTreeMap, VecDeque};

use serde::Serialize;
use statrs::distribution::{ContinuousCDF, Normal};

use super::replay::{Candle, Entry, Order, Side, Strategy};

/// IST, seconds east of UTC.
pub const IST: i64 = 19_800;
/// The half-hour marks it acts on: 09:45 to 14:45 (decided at the bar ending there).
pub const MARKS: [u32; 11] = [585, 615, 645, 675, 705, 735, 765, 795, 825, 855, 885];
/// The last bar before the 15:15 square-off starts at 15:14.
pub const SQUARE_OFF_BAR: u32 = 914;
/// The prior on P (a diffuse start: P₀ = PRIOR·I), as §26-E ran.
pub const PRIOR: f64 = 1e4;
/// §27's blow-up guard: a weight vector or trace(P) past this has wound up.
pub const BLOW_UP: f64 = 1e6;
/// P(up)'s scale is the root mean square of this many of the model's last errors.
pub const ERRORS_KEPT: usize = 500;
/// No P(up) before this many errors.
pub const ERRORS_MIN: usize = 30;

/// Minute of the IST day.
pub fn minute_of(t: i64) -> u32 {
    ((t + IST).rem_euclid(86_400) / 60) as u32
}

/// The IST day number.
pub fn day_of(t: i64) -> i64 {
    (t + IST).div_euclid(86_400)
}

/// Recursive least squares with forgetting factor `lambda` on four inputs.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rls {
    pub w: [f64; 4],
    pub p: [[f64; 4]; 4],
    pub lambda: f64,
}

impl Rls {
    pub fn new(lambda: f64) -> Self {
        let mut p = [[0.0; 4]; 4];
        for (i, row) in p.iter_mut().enumerate() {
            row[i] = PRIOR;
        }
        Rls {
            w: [0.0; 4],
            p,
            lambda,
        }
    }

    pub fn predict(&self, x: &[f64; 4]) -> f64 {
        (0..4).map(|i| self.w[i] * x[i]).sum()
    }

    /// One RLS step on (x, y): k = Px / (λ + xᵀPx), w += k(y − wᵀx), P = (P − k xᵀP) / λ.
    #[allow(clippy::needless_range_loop)]
    pub fn learn(&mut self, x: &[f64; 4], y: f64) {
        let px: Vec<f64> = (0..4)
            .map(|i| (0..4).map(|j| self.p[i][j] * x[j]).sum())
            .collect();
        let denom = self.lambda + (0..4).map(|i| x[i] * px[i]).sum::<f64>();
        let k: Vec<f64> = px.iter().map(|v| v / denom).collect();
        let err = y - self.predict(x);
        for i in 0..4 {
            self.w[i] += k[i] * err;
        }
        let xp: Vec<f64> = (0..4)
            .map(|j| (0..4).map(|i| x[i] * self.p[i][j]).sum())
            .collect();
        for i in 0..4 {
            for j in 0..4 {
                self.p[i][j] = (self.p[i][j] - k[i] * xp[j]) / self.lambda;
            }
        }
    }

    /// Finite, and neither ‖w‖ nor trace(P) past `BLOW_UP`.
    pub fn healthy(&self) -> bool {
        let norm = self.w.iter().map(|v| v * v).sum::<f64>().sqrt();
        let trace: f64 = (0..4).map(|i| self.p[i][i]).sum();
        self.w.iter().chain(self.p.iter().flatten()).all(|v| v.is_finite())
            && norm <= BLOW_UP
            && trace <= BLOW_UP
    }

    /// §27's remedy for a blow-up: back to the prior (true when it reset). The live run then
    /// re-warms it on recent sessions; λ is never re-tuned.
    pub fn guard(&mut self) -> bool {
        if self.healthy() {
            return false;
        }
        *self = Rls::new(self.lambda);
        true
    }
}

/// One prediction, scored once its 30 minutes ended.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Scored {
    /// When it was made (the mark bar's start, Unix seconds) and the mark (minute of the day).
    pub t: i64,
    pub mark: u32,
    pub pred: f64,
    /// Φ(pred ÷ RMS of the last `ERRORS_KEPT` errors); None before `ERRORS_MIN` errors.
    pub p_up: Option<f64>,
    /// The 30 minutes' return that followed (close to close).
    pub ret: f64,
    /// Its size beat the cost, so it traded.
    pub traded: bool,
}

/// The learner on one share's minutes (`volume[i]` beside bar i), as a replay strategy.
pub struct Learner<'a> {
    volume: &'a [f64],
    cost: f64,
    pub rls: Rls,
    day: i64,
    open: f64,
    pv: f64,
    v: f64,
    last_close: f64,
    r2: f64,
    n: f64,
    pending: Option<([f64; 4], f64, i64, u32, f64, Option<f64>)>,
    at_mark: BTreeMap<u32, f64>,
    errors: VecDeque<f64>,
    /// Every prediction with its outcome, oldest first.
    pub scored: Vec<Scored>,
    /// How many times the guard reset the model.
    pub resets: usize,
}

impl<'a> Learner<'a> {
    pub fn new(volume: &'a [f64], lambda: f64, cost: f64) -> Self {
        Learner {
            volume,
            cost,
            rls: Rls::new(lambda),
            day: 0,
            open: 0.0,
            pv: 0.0,
            v: 0.0,
            last_close: 0.0,
            r2: 0.0,
            n: 0.0,
            pending: None,
            at_mark: BTreeMap::new(),
            errors: VecDeque::new(),
            scored: Vec::new(),
            resets: 0,
        }
    }

    /// P(up) for a prediction, from the errors seen so far.
    fn p_up(&self, pred: f64) -> Option<f64> {
        if self.errors.len() < ERRORS_MIN {
            return None;
        }
        let rms = (self.errors.iter().map(|e| e * e).sum::<f64>() / self.errors.len() as f64).sqrt();
        let z = Normal::new(0.0, 1.0).ok()?;
        (rms > 0.0).then(|| z.cdf(pred / rms))
    }
}

impl Strategy for Learner<'_> {
    fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
        let c = seen.last()?;
        if day_of(c.t) != self.day {
            self.day = day_of(c.t);
            self.open = c.open;
            (self.pv, self.v, self.r2, self.n) = (0.0, 0.0, 0.0, 0.0);
            self.pending = None;
            self.at_mark.clear();
        } else if self.last_close > 0.0 {
            self.r2 += (c.close / self.last_close).ln().powi(2);
            self.n += 1.0;
        }
        self.last_close = c.close;
        let vol = self.volume[seen.len() - 1].max(1.0);
        self.pv += (c.high + c.low + c.close) / 3.0 * vol;
        self.v += vol;
        let m = minute_of(c.t) + 1;
        if !MARKS.contains(&m) && m != SQUARE_OFF_BAR + 1 {
            return None;
        }
        self.at_mark.insert(m, c.close);
        // The period that just ended teaches the model.
        if let Some((x, start, t, mark, pred, p_up)) = self.pending.take() {
            let y = c.close / start - 1.0;
            self.rls.learn(&x, y);
            if self.rls.guard() {
                self.resets += 1;
            }
            self.errors.push_back(y - pred);
            if self.errors.len() > ERRORS_KEPT {
                self.errors.pop_front();
            }
            self.scored.push(Scored {
                t,
                mark,
                pred,
                p_up,
                ret: y,
                traded: pred.abs() > self.cost,
            });
        }
        let before = *self.at_mark.get(&(m - 30))?;
        if !MARKS.contains(&m) || self.n < 10.0 {
            return None;
        }
        let sigma = (self.r2 / self.n).sqrt().max(1e-6);
        let x = [
            1.0,
            c.close / before - 1.0,
            c.close / self.open - 1.0,
            (c.close / (self.pv / self.v) - 1.0) / sigma * 1e-3,
        ];
        let pred = self.rls.predict(&x);
        self.pending = Some((x, c.close, c.t, m, pred, self.p_up(pred)));
        if pred.abs() <= self.cost {
            return None;
        }
        let side = if pred > 0.0 { Side::Long } else { Side::Short };
        // No protective stop (a level no price reaches), out 30 minutes later.
        let stop = if side == Side::Long { 0.0 } else { c.close * 1e6 };
        Some(Order {
            side,
            entry: Entry::NextOpen,
            stop,
            exit_by: c.t + 30 * 60,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On y = 2 + 3·x₁ exactly, RLS with λ = 1 finds the line, up to its prior's pull toward
    /// zero (P₀ = PRIOR·I is ridge with penalty 1/PRIOR; the exact identity is checked in
    /// `independent_checks`).
    #[test]
    fn rls_finds_an_exact_line() {
        let mut r = Rls::new(1.0);
        for i in 0..200 {
            let x1 = (i as f64 * 0.37).sin();
            r.learn(&[1.0, x1, 0.0, 0.0], 2.0 + 3.0 * x1);
        }
        assert!((r.w[0] - 2.0).abs() < 1e-5 && (r.w[1] - 3.0).abs() < 1e-5, "{:?}", r.w);
    }

    /// A weight pushed to infinity or a wound-up P is reset to the prior, and only then.
    #[test]
    fn the_guard_resets_a_blown_up_model_and_leaves_a_healthy_one() {
        let mut r = Rls::new(0.995);
        r.learn(&[1.0, 0.1, 0.0, 0.0], 0.01);
        let before = r.clone();
        assert!(!r.guard());
        assert_eq!(r, before);
        r.w[2] = f64::NAN;
        assert!(r.guard());
        assert_eq!(r, Rls::new(0.995));
        r.p[1][1] = 2.0 * BLOW_UP;
        assert!(r.guard());
        // With no excitation, λ < 1 winds P up: trace 4·1e4 / 0.995ⁿ passes 1e6 at n ≈ 642.
        let mut idle = Rls::new(0.995);
        let mut reset_at = None;
        for i in 0..2000 {
            idle.learn(&[0.0; 4], 0.0);
            if idle.guard() {
                reset_at = Some(i);
                break;
            }
        }
        assert!(reset_at.is_some_and(|i| (635..650).contains(&i)), "{reset_at:?}");
    }

    /// Every prediction is scored once its 30 minutes end, with the return that followed.
    #[test]
    fn every_prediction_is_scored_with_the_next_thirty_minutes() {
        // One session of minutes from 09:15 IST (03:45 UTC), rising 0.01% a minute.
        let start = 1_797_911_100; // 22 Dec 2026 09:15 IST
        let candles: Vec<Candle> = (0..360)
            .map(|i| {
                let p = 100.0 * (1.0001f64).powi(i);
                Candle {
                    t: start + 60 * i as i64,
                    end: start + 60 * (i as i64 + 1),
                    open: p,
                    high: p * 1.0002,
                    low: p * 0.9998,
                    close: p,
                }
            })
            .collect();
        let volume = vec![1000.0; candles.len()];
        let mut l = Learner::new(&volume, 0.995, 0.00126);
        for i in 0..candles.len() {
            l.decide(&candles[..=i]);
        }
        // 09:45 has no mark 30 minutes before it, so 10:15 … 14:45 predict (10); each is scored
        // at the next mark or the square-off.
        assert_eq!(l.scored.len(), 10, "{:?}", l.scored);
        let s = l.scored[0];
        assert_eq!(s.mark, 615);
        assert!((s.ret - (1.0001f64.powi(30) - 1.0)).abs() < 1e-12, "{}", s.ret);
        assert!(l.scored.iter().all(|s| s.p_up.is_none()), "no P(up) before 30 errors");
        assert_eq!(l.resets, 0);
    }
}
