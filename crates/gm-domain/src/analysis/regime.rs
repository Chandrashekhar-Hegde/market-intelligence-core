//! Bull or bear: which regime the market is in today, and whether knowing it has ever helped.
//!
//! **Model.** A statistical jump model (Nystrup, Lindström & Madsen 2020 [R2]; Shu, Yu & Mulvey
//! 2024 [R3]) splits the days into two regimes by minimising
//! `Σ‖x_t − θ_{s_t}‖² + λ·#switches`.
//! - **Features** `x_t`, known at day t's close and standardised: the 21-day return, the 21-day
//!   downside deviation, and the log distance from the 200-day average.
//! - **Persistence:** the jump penalty λ makes regimes last, unlike a plain HMM, whose states
//!   flicker.
//! - **Labels:** past labels are assigned online (each day from that day's features and the
//!   previous label), never by smoothing with later data, so no label sees the future.
//!
//! **Test.** For each period, walk forward over separate windows. At each date the regime
//! forecast is the share of earlier windows that started in the same regime and ended higher;
//! the plain forecast is the share of all earlier windows that did.
//! - **Choosing λ:** picked on the first half of dates. The second half is the test: the
//!   Diebold–Mariano test on the Brier scores, one-sided, Holm-corrected across periods.
//! - **When it counts:** the regime may move a forecast only where it beat the plain one on the
//!   test half and also did on the first half. Otherwise it is shown, with its record, and
//!   moves nothing (Huang et al. 2020 [R5] found trend predictability weak asset by asset).
use serde::{Deserialize, Serialize};

use super::{
    TestResult, numeric,
    validation::{CHANCE_HORIZONS, WARMUP, diebold_mariano},
};

/// Days in the trend feature's moving average (the usual 200-day line).
const MA_DAYS: usize = 200;
/// Days in the return and downside-deviation features (a trading month).
const FEATURE_DAYS: usize = 21;
/// Jump penalties tried, in squared standard deviations of the features. A typical distance
/// between days is about 3 (three standardised features), so these run from "switch easily"
/// to "switch only on a large, lasting change". λ is chosen on the first half of the test
/// (Shu, Yu & Mulvey 2024 choose it by time-series cross-validation).
pub const LAMBDAS: [f64; 4] = [1.0, 4.0, 16.0, 64.0];
/// Days of trailing history behind each online label (a year).
const ONLINE_DAYS: usize = 250;
/// Alternations of labelling and re-centring when fitting (converges in a few on real data).
const FIT_ITERS: usize = 25;
/// The model is refitted this often in the walk-forward (about a year).
const REFIT_EVERY: usize = 250;
/// A regime forecast needs at least this many earlier windows in that regime; otherwise it is
/// the plain forecast.
const MIN_SAME: usize = 20;
/// Family-wise error rate across the periods tested (Holm 1979).
pub const FAMILY_ALPHA: f64 = 0.05;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Uptrend,
    Downtrend,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegimeCheck {
    pub horizon_days: usize,
    /// Today: the share of all past windows that started in today's regime and ended higher,
    /// and the share of all past windows that ended higher.
    pub ends_higher_in_state: f64,
    pub ends_higher_all: f64,
    /// Past windows that started in today's regime.
    pub n_in_state: usize,
    /// The average daily log return over windows that started in today's regime, and over all.
    pub mean_daily_in_state: f64,
    pub mean_daily_all: f64,
    /// Walk-forward on the test half: separate forecasts and Brier scores (lower is better).
    pub n_test: usize,
    pub brier_regime: f64,
    pub brier_plain: f64,
    /// One-sided p (the regime forecast is better), before and after Holm's correction.
    pub p_value: f64,
    pub p_holm: f64,
    /// Better on the first half as well (the half λ was chosen on).
    pub better_first_half: bool,
    /// Whether the forecast may be tilted by the regime at this period.
    pub used: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Regime {
    pub state: State,
    /// Trading days today's regime has lasted.
    pub days_in_state: usize,
    /// Log distance of the price from its 200-day average (0.06 is about 6% above).
    pub trend: f64,
    /// The last 63 sessions' log return (about 3 months).
    pub return_3m: f64,
    /// The last 21 sessions' volatility against the last 250's: above 1 is stormier than usual.
    pub vol_ratio: f64,
    pub lambda: f64,
    pub checks: Vec<RegimeCheck>,
}

type X = [f64; 3];

/// Features for each day with enough history (None before), each from data up to that day.
fn features(returns: &[f64]) -> Vec<Option<X>> {
    let mut log_price = vec![0.0];
    for r in returns {
        log_price.push(log_price[log_price.len() - 1] + r);
    }
    (0..returns.len())
        .map(|i| {
            // Day i's close is log_price[i + 1].
            if i + 1 < MA_DAYS {
                return None;
            }
            let window = &returns[i + 1 - FEATURE_DAYS..=i];
            let r21: f64 = window.iter().sum();
            let down = (window.iter().map(|r| r.min(0.0).powi(2)).sum::<f64>()
                / FEATURE_DAYS as f64)
                .sqrt();
            let ma = log_price[i + 2 - MA_DAYS..=i + 1].iter().sum::<f64>() / MA_DAYS as f64;
            Some([r21, down, log_price[i + 1] - ma])
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Model {
    mean: X,
    sd: X,
    centres: [X; 2],
    lambda: f64,
    /// Which centre is the uptrend (the higher 21-day return).
    up: usize,
}

impl Model {
    fn z(&self, x: &X) -> X {
        std::array::from_fn(|k| (x[k] - self.mean[k]) / self.sd[k])
    }

    fn cost(&self, z: &X, s: usize) -> f64 {
        (0..3).map(|k| (z[k] - self.centres[s][k]).powi(2)).sum()
    }

    /// Day i's label as known at its close: the last label of the best labelling of the
    /// trailing `ONLINE_DAYS` up to day i (Nystrup et al.'s online inference). Nothing after
    /// day i is used.
    fn label_at(&self, xs: &[X], i: usize) -> usize {
        let from = (i + 1).saturating_sub(ONLINE_DAYS);
        let zs: Vec<X> = xs[from..=i].iter().map(|x| self.z(x)).collect();
        *viterbi(self, &zs).last().expect("non-empty window")
    }

    fn online(&self, xs: &[X]) -> Vec<usize> {
        (0..xs.len()).map(|i| self.label_at(xs, i)).collect()
    }
}

/// Fits the two-regime jump model: alternate the best labelling for given centres (dynamic
/// programming over the whole sample) and the centres for given labels (their means).
fn fit(xs: &[X], lambda: f64) -> Option<Model> {
    if xs.len() < 2 * MA_DAYS {
        return None;
    }
    let col = |k: usize| xs.iter().map(|x| x[k]).collect::<Vec<_>>();
    let mean: X = std::array::from_fn(|k| numeric::mean(&col(k)));
    let sd: X = std::array::from_fn(|k| numeric::variance(&col(k)).sqrt().max(1e-12));
    let mut m = Model {
        mean,
        sd,
        centres: [[0.0; 3]; 2],
        lambda,
        up: 0,
    };
    let zs: Vec<X> = xs.iter().map(|x| m.z(x)).collect();
    // Start from "above or below the 200-day average".
    let mut labels: Vec<usize> = zs.iter().map(|z| usize::from(z[2] <= 0.0)).collect();
    for _ in 0..FIT_ITERS {
        for (s, centre) in m.centres.iter_mut().enumerate() {
            let members: Vec<&X> = zs
                .iter()
                .zip(&labels)
                .filter(|(_, l)| **l == s)
                .map(|(z, _)| z)
                .collect();
            if !members.is_empty() {
                *centre = std::array::from_fn(|k| {
                    members.iter().map(|z| z[k]).sum::<f64>() / members.len() as f64
                });
            }
        }
        let next = viterbi(&m, &zs);
        if next == labels {
            break;
        }
        labels = next;
    }
    m.up = usize::from(m.centres[1][0] > m.centres[0][0]);
    Some(m)
}

/// The labelling minimising Σ cost + λ·switches over the whole sample.
fn viterbi(m: &Model, zs: &[X]) -> Vec<usize> {
    let n = zs.len();
    let mut total = [m.cost(&zs[0], 0), m.cost(&zs[0], 1)];
    let mut from = vec![[0usize; 2]; n];
    for t in 1..n {
        let mut next = [0.0; 2];
        for s in 0..2 {
            let stay = total[s];
            let jump = total[1 - s] + m.lambda;
            let (best, prev) = if stay <= jump {
                (stay, s)
            } else {
                (jump, 1 - s)
            };
            next[s] = best + m.cost(&zs[t], s);
            from[t][s] = prev;
        }
        total = next;
    }
    let mut s = usize::from(total[1] < total[0]);
    let mut out = vec![0; n];
    for t in (0..n).rev() {
        out[t] = s;
        s = from[t][s];
    }
    out
}

/// Walk-forward forecasts of "ends higher over h days", by regime and plain, at separate
/// windows from WARMUP on: (regime forecast, plain forecast, outcome) per window.
fn walk(returns: &[f64], feats: &[Option<X>], h: usize, lambda: f64) -> Vec<(f64, f64, f64)> {
    let first = feats
        .iter()
        .position(Option::is_some)
        .unwrap_or(returns.len());
    let xs: Vec<X> = feats[first..]
        .iter()
        .map(|x| x.expect("contiguous"))
        .collect();
    let mut cum = vec![0.0];
    for r in returns {
        cum.push(cum[cum.len() - 1] + r);
    }
    // A window starting after day s's close covers returns s+1 ..= s+h.
    let gain = |s: usize| cum[s + h + 1] > cum[s + 1];
    let mut out = Vec::new();
    let mut labels: Vec<usize> = Vec::new();
    let mut fitted_at = 0usize;
    let mut model: Option<Model> = None;
    let mut t = WARMUP.max(first + 2 * MA_DAYS);
    while t + h < returns.len() {
        if model.is_none() || t - fitted_at >= REFIT_EVERY {
            // Refit on data before t. Past labels stay as they were known then (each from an
            // earlier model, so still causal); new days are labelled with the new model.
            model = fit(&xs[..t - first], lambda);
            fitted_at = t;
        }
        let Some(m) = &model else {
            t += h;
            continue;
        };
        // Extend the online labels to day t.
        while labels.len() <= t - first {
            let i = labels.len();
            labels.push(usize::from(m.label_at(&xs, i) == m.up));
        }
        let now = labels[t - first];
        let (mut all, mut all_up, mut same, mut same_up) = (0usize, 0usize, 0usize, 0usize);
        // Every window that ended by day t (s + h <= t), from the first labelled day.
        for s in first..=t.saturating_sub(h) {
            let up = usize::from(gain(s));
            all += 1;
            all_up += up;
            if labels[s - first] == now {
                same += 1;
                same_up += up;
            }
        }
        let plain = all_up as f64 / all.max(1) as f64;
        let regime = if same >= MIN_SAME {
            same_up as f64 / same as f64
        } else {
            plain
        };
        out.push((regime, plain, f64::from(u8::from(gain(t)))));
        t += h;
    }
    out
}

fn brier(rows: &[(f64, f64, f64)], pick: impl Fn(&(f64, f64, f64)) -> f64) -> f64 {
    rows.iter().map(|r| (pick(r) - r.2).powi(2)).sum::<f64>() / rows.len().max(1) as f64
}

/// One-sided p that the regime forecast's Brier score is lower.
fn one_sided(rows: &[(f64, f64, f64)]) -> f64 {
    let d: Vec<f64> = rows
        .iter()
        .map(|r| (r.0 - r.2).powi(2) - (r.1 - r.2).powi(2))
        .collect();
    if d.iter().all(|x| x.abs() < 1e-15) {
        return 1.0;
    }
    let TestResult { statistic, .. } = diebold_mariano(&d);
    // statistic < 0: the regime forecast had the lower loss.
    statrs_normal_cdf(statistic)
}

fn statrs_normal_cdf(z: f64) -> f64 {
    use statrs::distribution::{ContinuousCDF, Normal};
    Normal::standard().cdf(z)
}

/// Today's regime and, for each period, whether knowing it has helped. None for a history too
/// short to test (under about three years).
pub fn assess(returns: &[f64]) -> Option<Regime> {
    let feats = features(returns);
    let first = feats.iter().position(Option::is_some)?;
    let xs: Vec<X> = feats[first..]
        .iter()
        .map(|x| x.expect("contiguous"))
        .collect();
    // λ: the best Brier on the first half of the monthly walk-forward.
    let half = |rows: &[(f64, f64, f64)]| rows.len() / 2;
    let lambda = LAMBDAS
        .iter()
        .copied()
        .filter_map(|l| {
            let rows = walk(returns, &feats, 21, l);
            (rows.len() >= 20).then(|| (l, brier(&rows[..half(&rows)], |r| r.0)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?
        .0;
    let model = fit(&xs, lambda)?;
    let labels: Vec<bool> = model
        .online(&xs)
        .into_iter()
        .map(|s| s == model.up)
        .collect();
    let now_up = *labels.last()?;
    let days_in_state = labels.iter().rev().take_while(|l| **l == now_up).count();

    let mut cum = vec![0.0];
    for r in returns {
        cum.push(cum[cum.len() - 1] + r);
    }
    let mut checks: Vec<RegimeCheck> = CHANCE_HORIZONS
        .iter()
        .filter_map(|&h| {
            let rows = walk(returns, &feats, h, lambda);
            if rows.len() < 20 {
                return None;
            }
            let (a, b) = rows.split_at(half(&rows));
            // Today: every past window, by the regime it started in (all labels known now).
            let (mut n_all, mut up_all, mut n_in, mut up_in) = (0usize, 0usize, 0usize, 0usize);
            let (mut sum_all, mut sum_in) = (0.0, 0.0);
            for s in first..returns.len().saturating_sub(h) {
                let ret = cum[s + h + 1] - cum[s + 1];
                let up = usize::from(ret > 0.0);
                n_all += 1;
                up_all += up;
                sum_all += ret;
                if labels[s - first] == now_up {
                    n_in += 1;
                    up_in += up;
                    sum_in += ret;
                }
            }
            Some(RegimeCheck {
                horizon_days: h,
                ends_higher_in_state: up_in as f64 / n_in.max(1) as f64,
                ends_higher_all: up_all as f64 / n_all.max(1) as f64,
                n_in_state: n_in,
                mean_daily_in_state: sum_in / (n_in.max(1) * h) as f64,
                mean_daily_all: sum_all / (n_all.max(1) * h) as f64,
                n_test: b.len(),
                brier_regime: brier(b, |r| r.0),
                brier_plain: brier(b, |r| r.1),
                p_value: one_sided(b),
                p_holm: 1.0,
                better_first_half: brier(a, |r| r.0) < brier(a, |r| r.1),
                used: false,
            })
        })
        .collect();
    // Holm: sort by p; the k-th smallest is compared with α/(m − k).
    let m = checks.len();
    let mut order: Vec<usize> = (0..m).collect();
    order.sort_by(|&a, &b| checks[a].p_value.total_cmp(&checks[b].p_value));
    let mut running: f64 = 0.0;
    for (k, &i) in order.iter().enumerate() {
        running = running.max(((m - k) as f64 * checks[i].p_value).min(1.0));
        checks[i].p_holm = running;
    }
    for c in &mut checks {
        c.used = c.p_holm < FAMILY_ALPHA && c.better_first_half && c.brier_regime < c.brier_plain;
    }

    let n = returns.len();
    let last = |k: usize| &returns[n.saturating_sub(k)..];
    let vol = |x: &[f64]| numeric::variance(x).sqrt();
    Some(Regime {
        state: if now_up {
            State::Uptrend
        } else {
            State::Downtrend
        },
        days_in_state,
        trend: xs.last()?[2],
        return_3m: last(63).iter().sum(),
        vol_ratio: vol(last(21)) / vol(last(250)).max(1e-12),
        lambda,
        checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, Normal};

    /// Twenty years of alternating calm rises and stormy falls, a year each.
    const BLOCKS: usize = 20;
    fn planted(seed: u64) -> (Vec<f64>, Vec<bool>) {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let up = Normal::new(0.0015, 0.008).unwrap();
        let down = Normal::new(-0.0025, 0.02).unwrap();
        let (mut r, mut truth) = (Vec::new(), Vec::new());
        for block in 0..BLOCKS {
            let rising = block % 2 == 0;
            for _ in 0..250 {
                r.push(if rising {
                    up.sample(&mut rng)
                } else {
                    down.sample(&mut rng)
                });
                truth.push(rising);
            }
        }
        (r, truth)
    }

    #[test]
    fn the_jump_model_finds_planted_regimes_without_looking_ahead() {
        let (r, truth) = planted(7);
        let feats = features(&r);
        let first = feats.iter().position(Option::is_some).unwrap();
        let xs: Vec<X> = feats[first..].iter().map(|x| x.unwrap()).collect();
        let m = fit(&xs, 16.0).unwrap();
        let labels: Vec<bool> = m.online(&xs).into_iter().map(|s| s == m.up).collect();
        let agree = labels
            .iter()
            .zip(&truth[first..])
            .filter(|(a, b)| a == b)
            .count() as f64
            / labels.len() as f64;
        // Online labels lag a switch by a few weeks (the features are a month and 200 days
        // long), so about a tenth of each year is labelled late; the rest is right.
        assert!(agree > 0.75, "agreement {agree:.2}");
        // Persistent: far fewer switches than a label per day would give.
        let switches = labels.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(switches < 4 * BLOCKS, "{switches} switches");
    }

    #[test]
    fn knowing_a_real_regime_helps_and_is_used() {
        let (r, _) = planted(11);
        let g = assess(&r).unwrap();
        let month = g.checks.iter().find(|c| c.horizon_days == 21).unwrap();
        assert!(month.brier_regime < month.brier_plain, "{month:?}");
        assert!(month.used, "{month:?}");
        // The last of the blocks is a fall.
        assert_eq!(g.state, State::Downtrend);
    }

    #[test]
    fn on_a_random_walk_the_regime_is_shown_but_never_used() {
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let d = Normal::new(0.0004, 0.011).unwrap();
        for seed in 0..3u64 {
            let mut rng2 = ChaCha8Rng::seed_from_u64(seed + 100);
            let r: Vec<f64> = (0..2500)
                .map(|i| d.sample(if i % 2 == 0 { &mut rng } else { &mut rng2 }))
                .collect();
            let g = assess(&r).unwrap();
            assert!(g.checks.iter().all(|c| !c.used), "{:?}", g.checks);
        }
    }
}
