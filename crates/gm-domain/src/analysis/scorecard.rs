//! The scorecard (CHART-TO-QUANT §27): every number that says how good a direction forecast is.
//! - **Probabilities:** P(up); P(up | predicted up), P(up | predicted down), P(predicted up | up).
//! - **Accuracy:** hit rate against always guessing the more common direction, balanced accuracy,
//!   Matthews correlation.
//! - **The truth table:** predicted up / down / no trade against what happened, with precision,
//!   recall, specificity and F1.
//! - **Probability quality:** Brier, its skill against the base rate, log loss, a reliability
//!   table, ROC AUC.
//! - **Size:** Spearman information coefficient, out-of-sample R² against zero, the traded
//!   average after costs with its t clustered by day, and the placebo p.
//!
//! Every rate carries a Wilson 95% interval (`signals::wilson`). A move of exactly zero counts as
//! down. Generic over rows, so the learner, the calibrated stop and the intraday signals share it.
use std::collections::BTreeMap;

use serde::Serialize;
use statrs::distribution::{ContinuousCDF, Normal};

use super::{evaluate, numeric, signals};

/// Bins in the reliability table (deciles of the forecast probability).
pub const RELIABILITY_BINS: usize = 10;
/// Log loss clips probabilities to [ε, 1 − ε].
pub const LOG_LOSS_EPS: f64 = 1e-15;
/// Placebo draws (seeded).
pub const PLACEBO_DRAWS: usize = 200;

/// One forecast and what followed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Row {
    /// The day (any integer key: the IST day number) and its year.
    pub day: i64,
    pub year: i32,
    /// The slot it was made at (minute of the day) and which instrument (an index).
    pub mark: u32,
    pub share: usize,
    /// The forecast return; its sign is the call.
    pub pred: f64,
    /// The forecast probability of a rise, when the model gives one.
    pub p_up: Option<f64>,
    /// The return that followed.
    pub ret: f64,
    /// The round-trip cost: a call is traded when |pred| > cost.
    pub cost: f64,
}

impl Row {
    pub fn up(&self) -> bool {
        self.ret > 0.0
    }
    pub fn called_up(&self) -> bool {
        self.pred > 0.0
    }
    pub fn traded(&self) -> bool {
        self.pred.abs() > self.cost
    }
    /// The traded result after costs: the call's side times the return, less the cost.
    pub fn result(&self) -> f64 {
        let side = if self.called_up() { 1.0 } else { -1.0 };
        side * self.ret - self.cost
    }
}

/// A rate with its Wilson 95% interval.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Rate {
    pub hits: usize,
    pub n: usize,
    pub rate: f64,
    pub low: f64,
    pub high: f64,
}

pub fn rate(hits: usize, n: usize) -> Rate {
    if n == 0 {
        return Rate {
            hits,
            n,
            rate: f64::NAN,
            low: f64::NAN,
            high: f64::NAN,
        };
    }
    let (low, high) = signals::wilson(hits, n);
    Rate {
        hits,
        n,
        rate: hits as f64 / n as f64,
        low,
        high,
    }
}

/// One reliability bin: the average forecast against the share that rose.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Bin {
    pub forecast: f64,
    pub seen: Rate,
}

/// Predicted up / down / no trade (rows) against rose / fell (columns).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Truth {
    pub up_up: usize,
    pub up_down: usize,
    pub down_up: usize,
    pub down_down: usize,
    pub none_up: usize,
    pub none_down: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
    pub n: usize,
    pub up: Rate,
    pub up_given_called_up: Rate,
    pub up_given_called_down: Rate,
    pub called_up_given_up: Rate,
    pub hit: Rate,
    /// One-sided p of the hit rate against always guessing the more common direction.
    pub hit_p_vs_majority: f64,
    pub majority: f64,
    pub balanced_accuracy: f64,
    pub mcc: f64,
    pub truth: Truth,
    pub precision: f64,
    pub recall: f64,
    pub specificity: f64,
    pub f1: f64,
    /// Over the rows with a probability.
    pub with_p: usize,
    pub brier: f64,
    pub brier_base: f64,
    pub brier_skill: f64,
    pub log_loss: f64,
    pub log_loss_base: f64,
    pub auc: f64,
    pub reliability: Vec<Bin>,
    pub ic: f64,
    pub r2_oos: f64,
    /// The traded calls.
    pub trades: usize,
    pub traded_hit: Rate,
    pub mean_after_cost: f64,
    pub t_clustered: Option<f64>,
    pub placebo_p: Option<f64>,
}

/// Ranks from 1, ties averaged.
pub fn ranks(x: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..x.len()).collect();
    idx.sort_by(|a, b| x[*a].total_cmp(&x[*b]));
    let mut r = vec![0.0; x.len()];
    let mut i = 0;
    while i < idx.len() {
        let mut j = i;
        while j + 1 < idx.len() && x[idx[j + 1]] == x[idx[i]] {
            j += 1;
        }
        let avg = (i + j) as f64 / 2.0 + 1.0;
        for k in i..=j {
            r[idx[k]] = avg;
        }
        i = j + 1;
    }
    r
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let (ma, mb) = (numeric::mean(a), numeric::mean(b));
    let cov: f64 = a.iter().zip(b).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let va: f64 = a.iter().map(|x| (x - ma).powi(2)).sum();
    let vb: f64 = b.iter().map(|y| (y - mb).powi(2)).sum();
    cov / (va * vb).sqrt()
}

/// Spearman's rank correlation.
pub fn spearman(a: &[f64], b: &[f64]) -> f64 {
    pearson(&ranks(a), &ranks(b))
}

/// ROC AUC of scores `s` for labels `y` (Mann–Whitney, ties counted half).
pub fn auc(s: &[f64], y: &[bool]) -> f64 {
    let r = ranks(s);
    let pos = y.iter().filter(|v| **v).count() as f64;
    let neg = y.len() as f64 - pos;
    let sum: f64 = r.iter().zip(y).filter(|(_, v)| **v).map(|(r, _)| r).sum();
    (sum - pos * (pos + 1.0) / 2.0) / (pos * neg)
}

/// Matthews correlation of a 2×2 table (tp, fp, fn, tn).
pub fn mcc(tp: f64, fp: f64, fneg: f64, tn: f64) -> f64 {
    let d = ((tp + fp) * (tp + fneg) * (tn + fp) * (tn + fneg)).sqrt();
    if d == 0.0 {
        0.0
    } else {
        (tp * tn - fp * fneg) / d
    }
}

/// The scorecard of `rows`; None when empty.
pub fn card(rows: &[Row], seed: u64) -> Option<Card> {
    if rows.is_empty() {
        return None;
    }
    let n = rows.len();
    let ups = rows.iter().filter(|r| r.up()).count();
    let mut t = Truth::default();
    for r in rows {
        match (r.traded(), r.called_up(), r.up()) {
            (false, _, true) => t.none_up += 1,
            (false, _, false) => t.none_down += 1,
            (true, true, true) => t.up_up += 1,
            (true, true, false) => t.up_down += 1,
            (true, false, true) => t.down_up += 1,
            (true, false, false) => t.down_down += 1,
        }
    }
    // Direction (sign of the forecast, traded or not) as a binary call: positive = up.
    let tp = rows.iter().filter(|r| r.called_up() && r.up()).count();
    let fp = rows.iter().filter(|r| r.called_up() && !r.up()).count();
    let fneg = rows.iter().filter(|r| !r.called_up() && r.up()).count();
    let tn = n - tp - fp - fneg;
    let (tpf, fpf, fnf, tnf) = (tp as f64, fp as f64, fneg as f64, tn as f64);
    let hits = tp + tn;
    let base = ups as f64 / n as f64;
    let majority = base.max(1.0 - base);
    let z = Normal::new(0.0, 1.0).ok()?;
    let se = (n as f64 * majority * (1.0 - majority)).sqrt();
    let hit_p = if se > 0.0 {
        1.0 - z.cdf((hits as f64 - n as f64 * majority) / se)
    } else {
        f64::NAN
    };
    let precision = tpf / (tpf + fpf);
    let recall = tpf / (tpf + fnf);
    let specificity = tnf / (tnf + fpf);
    let f1 = 2.0 * precision * recall / (precision + recall);
    // Probabilities.
    let probs: Vec<(f64, bool)> = rows
        .iter()
        .filter_map(|r| r.p_up.map(|p| (p, r.up())))
        .collect();
    let yv = |b: bool| if b { 1.0 } else { 0.0 };
    let pbase = probs.iter().filter(|p| p.1).count() as f64 / probs.len().max(1) as f64;
    let mean_of =
        |f: &dyn Fn(&(f64, bool)) -> f64| probs.iter().map(f).sum::<f64>() / probs.len() as f64;
    let clip = |p: f64| p.clamp(LOG_LOSS_EPS, 1.0 - LOG_LOSS_EPS);
    let ll = |p: f64, y: bool| {
        -(if y {
            clip(p).ln()
        } else {
            (1.0 - clip(p)).ln()
        })
    };
    let (brier, brier_base, log_loss, log_loss_base, auc_v, reliability) = if probs.is_empty() {
        (f64::NAN, f64::NAN, f64::NAN, f64::NAN, f64::NAN, Vec::new())
    } else {
        let mut sorted = probs.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let per = sorted.len().div_ceil(RELIABILITY_BINS);
        let bins = sorted
            .chunks(per.max(1))
            .map(|c| Bin {
                forecast: c.iter().map(|p| p.0).sum::<f64>() / c.len() as f64,
                seen: rate(c.iter().filter(|p| p.1).count(), c.len()),
            })
            .collect();
        let s: Vec<f64> = probs.iter().map(|p| p.0).collect();
        let y: Vec<bool> = probs.iter().map(|p| p.1).collect();
        (
            mean_of(&|p| (p.0 - yv(p.1)).powi(2)),
            mean_of(&|p| (pbase - yv(p.1)).powi(2)),
            mean_of(&|p| ll(p.0, p.1)),
            mean_of(&|p| ll(pbase, p.1)),
            auc(&s, &y),
            bins,
        )
    };
    let pred: Vec<f64> = rows.iter().map(|r| r.pred).collect();
    let ret: Vec<f64> = rows.iter().map(|r| r.ret).collect();
    let sse: f64 = rows.iter().map(|r| (r.ret - r.pred).powi(2)).sum();
    let sst: f64 = rows.iter().map(|r| r.ret * r.ret).sum();
    let traded: Vec<&Row> = rows.iter().filter(|r| r.traded()).collect();
    let res: Vec<f64> = traded.iter().map(|r| r.result()).collect();
    let days: Vec<i64> = traded.iter().map(|r| r.day).collect();
    let mean_after_cost = numeric::mean(&res);
    // Placebo: the same number of calls with a random side on any row, less the same cost.
    let cost = traded.first().map_or(0.0, |r| r.cost);
    let pool: Vec<f64> = rows
        .iter()
        .flat_map(|r| [r.ret - cost, -r.ret - cost])
        .collect();
    Some(Card {
        n,
        up: rate(ups, n),
        up_given_called_up: rate(tp, tp + fp),
        up_given_called_down: rate(fneg, fneg + tn),
        called_up_given_up: rate(tp, tp + fneg),
        hit: rate(hits, n),
        hit_p_vs_majority: hit_p,
        majority,
        balanced_accuracy: (recall + specificity) / 2.0,
        mcc: mcc(tpf, fpf, fnf, tnf),
        truth: t,
        precision,
        recall,
        specificity,
        f1,
        with_p: probs.len(),
        brier,
        brier_base,
        brier_skill: 1.0 - brier / brier_base,
        log_loss,
        log_loss_base,
        auc: auc_v,
        reliability,
        ic: spearman(&pred, &ret),
        r2_oos: 1.0 - sse / sst,
        trades: traded.len(),
        traded_hit: rate(
            traded.iter().filter(|r| r.called_up() == r.up()).count(),
            traded.len(),
        ),
        mean_after_cost,
        t_clustered: evaluate::clustered_t(&res, &days),
        placebo_p: evaluate::placebo_p(mean_after_cost, &pool, traded.len(), PLACEBO_DRAWS, seed),
    })
}

/// One heat-map cell.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    pub row: String,
    pub col: String,
    pub hit: Rate,
    /// The traded calls' average after costs, when any traded.
    pub mean_after_cost: Option<f64>,
    pub trades: usize,
}

/// Hit rate and traded average after costs for each (row, column) key.
pub fn heat(
    rows: &[Row],
    row_key: impl Fn(&Row) -> String,
    col_key: impl Fn(&Row) -> String,
) -> Vec<Cell> {
    let mut by: BTreeMap<(String, String), Vec<&Row>> = BTreeMap::new();
    for r in rows {
        by.entry((row_key(r), col_key(r))).or_default().push(r);
    }
    by.into_iter()
        .map(|((row, col), v)| {
            let res: Vec<f64> = v
                .iter()
                .filter(|r| r.traded())
                .map(|r| r.result())
                .collect();
            Cell {
                row,
                col,
                hit: rate(
                    v.iter().filter(|r| r.called_up() == r.up()).count(),
                    v.len(),
                ),
                mean_after_cost: (!res.is_empty()).then(|| numeric::mean(&res)),
                trades: res.len(),
            }
        })
        .collect()
}

/// The decile (1–10) of each row's |pred|, for the strength heat map.
pub fn strength_deciles(rows: &[Row]) -> Vec<usize> {
    let size: Vec<f64> = rows.iter().map(|r| r.pred.abs()).collect();
    let r = ranks(&size);
    let n = rows.len() as f64;
    r.iter()
        .map(|x| ((x - 1.0) / n * 10.0).floor() as usize + 1)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pred: f64, ret: f64, p: Option<f64>) -> Row {
        Row {
            day: 1,
            year: 2024,
            mark: 615,
            share: 0,
            pred,
            p_up: p,
            ret,
            cost: 0.001,
        }
    }

    /// A hand-counted table: calls up, up, down, down, none (pred 0.0005), with outcomes
    /// up, down, down, up, up.
    #[test]
    fn the_truth_table_and_rates_match_hand_counts() {
        let rows = [
            row(0.01, 0.02, Some(0.8)),
            row(0.01, -0.01, Some(0.7)),
            row(-0.01, -0.02, Some(0.2)),
            row(-0.01, 0.01, Some(0.4)),
            row(0.0005, 0.003, Some(0.55)),
        ];
        let c = card(&rows, 1).unwrap();
        assert_eq!(
            c.truth,
            Truth {
                up_up: 1,
                up_down: 1,
                down_up: 1,
                down_down: 1,
                none_up: 1,
                none_down: 0
            }
        );
        // Direction by sign: tp 2 (rows 0, 4), fp 1, fn 1, tn 1.
        assert_eq!((c.hit.hits, c.hit.n), (3, 5));
        assert_eq!((c.up.hits, c.up.n), (3, 5));
        assert!((c.precision - 2.0 / 3.0).abs() < 1e-12);
        assert!((c.recall - 2.0 / 3.0).abs() < 1e-12);
        assert!((c.specificity - 0.5).abs() < 1e-12);
        // MCC = (2·1 − 1·1) / √(3·3·2·2) = 1/6.
        assert!((c.mcc - 1.0 / 6.0).abs() < 1e-12, "{}", c.mcc);
        // Brier: (0.2² + 0.7² + 0.2² + 0.6² + 0.45²) / 5.
        let brier = (0.04 + 0.49 + 0.04 + 0.36 + 0.2025) / 5.0;
        assert!((c.brier - brier).abs() < 1e-12, "{}", c.brier);
        // AUC: positives score 0.8, 0.4, 0.55 against negatives 0.7, 0.2: 4 of 6 pairs ordered.
        assert!((c.auc - 4.0 / 6.0).abs() < 1e-12, "{}", c.auc);
        // Traded, after the 0.1% cost: up then up +1.9%, up then down −1.1%, down then down
        // +1.9%, down then up −1.1%.
        assert_eq!(c.trades, 4);
        assert!(
            (c.mean_after_cost - 0.004).abs() < 1e-12,
            "{}",
            c.mean_after_cost
        );
        assert_eq!((c.traded_hit.hits, c.traded_hit.n), (2, 4));
    }

    /// A forecast equal to the outcome scores perfectly; a constant one has no skill.
    #[test]
    fn a_perfect_forecast_is_perfect_and_a_constant_one_has_no_skill() {
        let perfect: Vec<Row> = (0..100)
            .map(|i| {
                let r = if i % 3 == 0 { 0.01 } else { -0.01 };
                row(r, r, Some(if r > 0.0 { 1.0 } else { 0.0 }))
            })
            .collect();
        let c = card(&perfect, 1).unwrap();
        assert_eq!(c.hit.rate, 1.0);
        assert!((c.mcc - 1.0).abs() < 1e-12 && (c.auc - 1.0).abs() < 1e-12);
        assert!(c.brier < 1e-20 && (c.r2_oos - 1.0).abs() < 1e-12);
        let flat: Vec<Row> = perfect
            .iter()
            .map(|r| Row {
                p_up: Some(0.34),
                ..*r
            })
            .collect();
        let f = card(&flat, 1).unwrap();
        assert!(f.brier_skill.abs() < 1e-12, "{}", f.brier_skill);
    }

    #[test]
    fn ranks_average_ties_and_strength_deciles_run_one_to_ten() {
        assert_eq!(ranks(&[3.0, 1.0, 3.0, 2.0]), vec![3.5, 1.0, 3.5, 2.0]);
        let rows: Vec<Row> = (0..50).map(|i| row(i as f64 * 1e-4, 0.0, None)).collect();
        let d = strength_deciles(&rows);
        assert_eq!((d[0], d[49]), (1, 10));
        assert!(d.iter().all(|x| (1..=10).contains(x)));
    }
}
