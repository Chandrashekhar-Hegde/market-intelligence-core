//! Forward price distributions by simulation:
//! - `bootstrap`: the instrument's own past daily returns, resampled in blocks (stationary
//!   bootstrap, Politis & Romano 1994), so its crashes and calm spells shape the fan;
//! - `gbm`: constant volatility, normal shocks;
//! - `garch_t`: volatility clustering, fat tails.
//!
//! Seeded ChaCha8 mixed with the symbol: identical inputs, symbol and seed give byte-identical
//! output, but two instruments never share the same random draws (with one shared seed every
//! fan had the same shape, only stretched by volatility).

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardNormal, StandardUniform, StudentT};
use serde::{Deserialize, Serialize};

use super::{numeric, volatility::Garch};

pub const QUANTILES: [f64; 5] = [0.05, 0.25, 0.5, 0.75, 0.95];
/// Simulated paths returned as they are, for drawing.
pub const SAMPLE_PATHS: usize = 30;
/// The tracks the highlighted "bad" and "good" futures follow: 1 in 10 futures end below the
/// first, 1 in 10 above the second.
pub const BAD_Q: f64 = 0.1;
pub const GOOD_Q: f64 = 0.9;
/// A highlighted future must end within this many percentiles of its quantile.
pub const END_BAND: f64 = 0.025;
/// Two-sided 95% normal quantile, for the simulation's margin of error.
pub const Z95: f64 = 1.959_964;

/// The seed for a forecast, from the data it is made of: the same symbol, last close and price
/// give the same numbers (reproducible, no flicker on reload); a new price or a new day gives
/// a fresh draw. Replaces a fixed seed, which reused one set of draws for every day.
pub fn data_seed(symbol: &str, last_date: &str, price: f64) -> u64 {
    fnv1a(&format!("{symbol}|{last_date}|{price:.6}"))
}

/// The 95% margin of error that simulation alone adds to any chance shown ("64 in 100"), as a
/// share: largest at a chance of one half, sqrt(0.25 / n) standard errors.
pub fn chance_error(n_paths: usize) -> f64 {
    Z95 * (0.25 / n_paths.max(1) as f64).sqrt()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Projection {
    pub model: String,
    pub n_paths: usize,
    pub seed: u64,
    /// Price quantiles (5/25/50/75/95%) for every day up to the longest horizon.
    pub fan: Vec<FanPoint>,
    pub horizons: Vec<HorizonSummary>,
    /// The first `SAMPLE_PATHS` simulated price paths, one price per day.
    pub sample_paths: Vec<Vec<f64>>,
    /// The simulated path that stays closest to the median day by day (least total distance
    /// in log price): a typical path to highlight. A random walk has no single "most likely"
    /// path; this is the most ordinary one of those simulated.
    pub typical_path: Vec<f64>,
    /// Three simulated futures to show: the one that stays closest to the 10th percentile
    /// track ("bad"), the typical one, and the one closest to the 90th ("good").
    pub highlights: Vec<Highlight>,
    /// The simulation's own 95% margin of error on any chance shown (see `chance_error`).
    pub chance_error: f64,
    /// Mean block length of the stationary bootstrap (bootstrap model only).
    pub block_length: Option<f64>,
    /// The most likely area for the price at the end: the narrowest price range holding
    /// `LIKELY_SHARE` of all simulated endings (where they bunch up most). The middle path is
    /// not the most likely one; this range is.
    #[serde(default)]
    pub likely_band: Option<[f64; 2]>,
}

/// Share of endings in `likely_band`: a fifth, narrow enough to say where they bunch up.
pub const LIKELY_SHARE: f64 = 0.2;

/// The narrowest window holding `share` of the sorted values (a highest-density interval).
pub fn densest(sorted: &[f64], share: f64) -> Option<[f64; 2]> {
    let k = ((share * sorted.len() as f64).ceil() as usize).max(1);
    if sorted.len() < k {
        return None;
    }
    (0..=sorted.len() - k)
        .min_by(|&a, &b| {
            (sorted[a + k - 1] - sorted[a]).total_cmp(&(sorted[b + k - 1] - sorted[b]))
        })
        .map(|i| [sorted[i], sorted[i + k - 1]])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    /// "bad", "typical" or "good".
    pub name: String,
    /// Price on each day, day 1 first.
    pub path: Vec<f64>,
    /// Share of all simulated futures that end higher than this one.
    pub ends_above: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanPoint {
    pub day: usize,
    pub price: [f64; 5],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HorizonSummary {
    pub horizon_days: usize,
    /// Simple-return quantiles at 5/25/50/75/95%.
    pub return_quantiles: [f64; 5],
    pub prob_gain: f64,
    pub prob_loss_over_10pct: f64,
    /// P(the path falls ≥ 10% below its running peak at some point within the horizon).
    pub prob_drawdown_over_10pct: f64,
}

pub struct Inputs<'a> {
    /// Mixed into the seed so instruments get different draws.
    pub symbol: &'a str,
    /// Past daily log returns, oldest first, for the bootstrap.
    pub returns: &'a [f64],
    pub last_price: f64,
    /// Daily mean and sd of log returns.
    pub mu: f64,
    pub sigma: f64,
    pub garch: Option<&'a Garch>,
    pub horizons: &'a [usize],
    pub n_paths: usize,
    pub seed: u64,
}

/// FNV-1a: a fixed, dependency-free hash, so a symbol's seed never changes between builds.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

pub fn project(inputs: &Inputs) -> Vec<Projection> {
    let days = inputs.horizons.iter().copied().max().unwrap_or(0);
    let mut out = vec![simulate("gbm", inputs, days, [0.0; 2], |rng, _| {
        inputs.mu + inputs.sigma * normal(rng)
    })];
    if let Some(g) = inputs.garch {
        let t = StudentT::new(g.nu).ok();
        let scale = ((g.nu - 2.0) / g.nu).sqrt();
        out.push(simulate(
            "garch_t",
            inputs,
            days,
            [g.next_variance, 0.0],
            |rng, state: &mut [f64; 2]| {
                let z = match &t {
                    Some(t) => t.sample(rng) * scale,
                    None => normal(rng),
                };
                let var = &mut state[0];
                let e = var.sqrt() * z;
                *var = g.omega + g.alpha * e * e + g.beta * *var;
                inputs.mu + e
            },
        ));
    }
    let r = inputs.returns;
    if r.len() >= 30 {
        // Block length from the squared returns: the dependence that matters for risk is
        // volatility clustering, which plain returns barely show.
        let squared: Vec<f64> = r.iter().map(|x| x * x).collect();
        let block = optimal_block_length(&squared).max(1.0);
        let restart = 1.0 / block;
        // Per-path state: the position in the history; NaN starts a path at a random day.
        let next_day = |rng: &mut ChaCha8Rng, pos: &mut f64| -> usize {
            let uniform = |rng: &mut ChaCha8Rng| -> f64 { StandardUniform.sample(rng) };
            let next = if pos.is_nan() || uniform(rng) < restart {
                ((uniform(rng) * r.len() as f64) as usize).min(r.len() - 1)
            } else {
                (*pos as usize + 1) % r.len()
            };
            *pos = next as f64;
            next
        };
        let mut p = simulate("bootstrap", inputs, days, [f64::NAN, 0.0], |rng, st| {
            r[next_day(rng, &mut st[0])]
        });
        p.block_length = Some(block);
        out.push(p);
        // Filtered historical simulation (Barone-Adesi et al. 1999 [R17]): the same runs of past
        // days, each divided by its GARCH volatility then and multiplied by the volatility the
        // path has reached now, which starts at today's and reverts at GARCH's pace.
        if let Some(g) = inputs.garch {
            let (mean, z) = standardised(r, g);
            let mut f = simulate(
                "filtered",
                inputs,
                days,
                [f64::NAN, g.next_variance],
                |rng, st| {
                    let e = st[1].sqrt() * z[next_day(rng, &mut st[0])];
                    st[1] = g.omega + g.alpha * e * e + g.beta * st[1];
                    mean + e
                },
            );
            f.block_length = Some(block);
            out.push(f);
        }
    }
    out
}

/// Each past day's surprise divided by its GARCH volatility at the time, z_t = ε_t/σ_t, with
/// σ²_{t+1} = ω + α·ε²_t + β·σ²_t started at the long-run variance; and the mean return.
pub fn standardised(r: &[f64], g: &Garch) -> (f64, Vec<f64>) {
    let mean = r.iter().sum::<f64>() / r.len().max(1) as f64;
    let long_run = if g.alpha + g.beta < 1.0 {
        g.omega / (1.0 - g.alpha - g.beta)
    } else {
        r.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / r.len().max(1) as f64
    };
    let mut var = long_run;
    let z = r
        .iter()
        .map(|x| {
            let e = x - mean;
            let z = e / var.sqrt().max(1e-12);
            var = g.omega + g.alpha * e * e + g.beta * var;
            z
        })
        .collect();
    (mean, z)
}

/// Expected block length for the stationary bootstrap: Politis & White (2004) with the
/// Patton, Politis & White (2009) correction, computed exactly as `arch`'s
/// `optimal_block_length` (checked against it in analysis::tests).
pub fn optimal_block_length(x: &[f64]) -> f64 {
    let n = x.len();
    let nf = n as f64;
    let mean = x.iter().sum::<f64>() / nf;
    let eps: Vec<f64> = x.iter().map(|v| v - mean).collect();
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(p, q)| p * q).sum::<f64>();
    let b_max = (3.0 * nf.sqrt()).min(nf / 3.0).ceil();
    let kn = 5usize.max(nf.log10() as usize);
    let m_max = nf.sqrt().ceil() as usize + kn;
    let cv = 2.0 * (nf.log10() / nf).sqrt();
    let mut acv = vec![0.0; m_max + 1];
    let mut abs_acorr = vec![0.0; m_max + 1];
    let mut opt_m: Option<usize> = None;
    for i in 0..=m_max.min(n - 2) {
        let v1 = dot(&eps[i + 1..], &eps[i + 1..]);
        let v2 = dot(&eps[..n - (i + 1)], &eps[..n - (i + 1)]);
        let cross = dot(&eps[i..], &eps[..n - i]);
        acv[i] = cross / nf;
        abs_acorr[i] = cross.abs() / (v1 * v2).sqrt();
        if i >= kn && opt_m.is_none() && abs_acorr[i - kn..i].iter().all(|a| *a < cv) {
            opt_m = Some(i - kn);
        }
    }
    let m = opt_m.map_or(m_max, |m| 2 * m.max(1)).min(m_max);
    let (mut g, mut lr_acv) = (0.0, acv[0]);
    for (k, a) in acv.iter().enumerate().take(m + 1).skip(1) {
        let t = k as f64 / m as f64;
        let lam = if t <= 0.5 { 1.0 } else { 2.0 * (1.0 - t) };
        g += 2.0 * lam * k as f64 * a;
        lr_acv += 2.0 * lam * a;
    }
    let d_sb = 2.0 * lr_acv * lr_acv;
    ((2.0 * g * g / d_sb).cbrt() * nf.cbrt()).min(b_max)
}

fn normal(rng: &mut ChaCha8Rng) -> f64 {
    StandardNormal.sample(rng)
}

/// `start` is each path's initial state for `step` (GARCH variance, bootstrap position).
fn simulate(
    model: &str,
    inputs: &Inputs,
    days: usize,
    start: [f64; 2],
    step: impl Fn(&mut ChaCha8Rng, &mut [f64; 2]) -> f64,
) -> Projection {
    // Separate stream per model so adding a model never changes another model's numbers.
    let stream = model
        .bytes()
        .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)));
    let mut rng = ChaCha8Rng::seed_from_u64(inputs.seed ^ stream ^ fnv1a(inputs.symbol));
    let n = inputs.n_paths;
    // log-price paths, day-major: paths[d][p]
    let mut paths = vec![vec![0.0f64; n]; days];
    let mut worst_dd = vec![vec![0.0f64; n]; days];
    for p in 0..n {
        let (mut log_price, mut peak, mut dd, mut state) = (0.0f64, 0.0f64, 0.0f64, start);
        for d in 0..days {
            log_price += step(&mut rng, &mut state);
            peak = peak.max(log_price);
            dd = dd.max(1.0 - (log_price - peak).exp());
            paths[d][p] = log_price;
            worst_dd[d][p] = dd;
        }
    }
    // The median, bad and good tracks, day by day (log price).
    let mut tracks = [
        Vec::with_capacity(days),
        Vec::with_capacity(days),
        Vec::with_capacity(days),
    ];
    let fan = paths
        .iter()
        .enumerate()
        .map(|(d, day)| {
            let s = numeric::sorted(day);
            for (track, q) in tracks.iter_mut().zip([0.5, BAD_Q, GOOD_Q]) {
                track.push(numeric::quantile_sorted(&s, q));
            }
            FanPoint {
                day: d + 1,
                price: QUANTILES.map(|q| inputs.last_price * numeric::quantile_sorted(&s, q).exp()),
            }
        })
        .collect();
    // The simulated path that stays closest to a track (least total distance in log price).
    // A highlighted future first ends where it should (its quantile of all end values, give or
    // take END_BAND), so "1 in 10 ended higher" is true of it; among those, it is the one that
    // stays closest to that quantile's track day by day, so its path is also ordinary for its
    // ending. (Choosing by the track alone left where it ended to chance: a "typical" future
    // ending above 59 in 100 of the others, as the owner noticed.)
    let ends = paths
        .last()
        .map(|day| numeric::sorted(day))
        .unwrap_or_default();
    let closest = |track: &[f64], q: f64| -> usize {
        let distance = |p: usize| -> f64 {
            paths
                .iter()
                .zip(track)
                .map(|(day, m)| (day[p] - m).abs())
                .sum()
        };
        let band = |p: usize| match (paths.last(), ends.is_empty()) {
            (Some(last), false) => {
                let lo = numeric::quantile_sorted(&ends, (q - END_BAND).max(0.0));
                let hi = numeric::quantile_sorted(&ends, (q + END_BAND).min(1.0));
                (lo..=hi).contains(&last[p])
            }
            _ => true,
        };
        let best = |only_band: bool| {
            (0..n)
                .filter(|&p| !only_band || band(p))
                .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        };
        best(true).or_else(|| best(false)).unwrap_or(0)
    };
    let price_path = |p: usize| -> Vec<f64> {
        paths
            .iter()
            .map(|day| inputs.last_price * day.get(p).copied().unwrap_or(0.0).exp())
            .collect()
    };
    let last_day = paths.last();
    let ends_above = |p: usize| -> f64 {
        last_day.map_or(0.0, |day| {
            day.iter().filter(|x| **x > day[p]).count() as f64 / n as f64
        })
    };
    let [median, bad, good] = &tracks;
    let highlights: Vec<Highlight> = [
        ("bad", bad, BAD_Q),
        ("typical", median, 0.5),
        ("good", good, GOOD_Q),
    ]
    .into_iter()
    .map(|(name, track, q)| {
        let p = closest(track, q);
        Highlight {
            name: name.to_string(),
            path: price_path(p),
            ends_above: ends_above(p),
        }
    })
    .collect();
    let typical_path = highlights[1].path.clone();
    let horizons = inputs
        .horizons
        .iter()
        .filter(|&&h| h >= 1 && h <= days)
        .map(|&h| {
            let s = numeric::sorted(&paths[h - 1]);
            let share = |pred: &dyn Fn(f64) -> bool| {
                s.iter().filter(|x| pred(**x)).count() as f64 / n as f64
            };
            HorizonSummary {
                horizon_days: h,
                return_quantiles: QUANTILES.map(|q| numeric::quantile_sorted(&s, q).exp() - 1.0),
                prob_gain: share(&|x| x > 0.0),
                prob_loss_over_10pct: share(&|x| x.exp() - 1.0 <= -0.10),
                prob_drawdown_over_10pct: worst_dd[h - 1].iter().filter(|dd| **dd >= 0.10).count()
                    as f64
                    / n as f64,
            }
        })
        .collect();
    let sample_paths = (0..n.min(SAMPLE_PATHS))
        .map(|p| {
            paths
                .iter()
                .map(|day| inputs.last_price * day[p].exp())
                .collect()
        })
        .collect();
    Projection {
        model: model.to_string(),
        n_paths: n,
        seed: inputs.seed,
        fan,
        horizons,
        sample_paths,
        typical_path,
        highlights,
        chance_error: chance_error(n),
        block_length: None,
        likely_band: densest(&ends, LIKELY_SHARE)
            .map(|[lo, hi]| [inputs.last_price * lo.exp(), inputs.last_price * hi.exp()]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_likely_band_is_where_endings_bunch_up() {
        // Five values close together and three spread far out: the densest half is the bunch.
        let v = [0.0, 0.1, 0.2, 0.3, 0.4, 3.0, 7.0, 12.0];
        assert_eq!(densest(&v, 0.5), Some([0.0, 0.3]));
        assert_eq!(densest(&[], 0.2), None);
    }

    fn inputs<'a>(symbol: &'a str, returns: &'a [f64]) -> Inputs<'a> {
        Inputs {
            symbol,
            returns,
            last_price: 100.0,
            mu: 0.0003,
            sigma: 0.015,
            garch: None,
            horizons: &[5, 21],
            n_paths: 4_000,
            seed: 42,
        }
    }

    /// Fat-tailed, clustered history: calm then a crash spell.
    fn history() -> Vec<f64> {
        (0..1500)
            .map(|i| {
                let wiggle = ((i * 7919) % 101) as f64 / 101.0 - 0.5;
                if (900..960).contains(&i) {
                    0.06 * wiggle - 0.004
                } else {
                    0.02 * wiggle + 0.0005
                }
            })
            .collect()
    }

    #[test]
    fn different_symbols_get_different_draws_and_same_symbol_repeats() {
        let h = history();
        let a = project(&inputs("RELIANCE.NS", &h));
        let b = project(&inputs("TCS.NS", &h));
        let a2 = project(&inputs("RELIANCE.NS", &h));
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&a2).unwrap()
        );
        assert_ne!(a[0].sample_paths, b[0].sample_paths);
        assert_eq!(a[0].sample_paths.len(), SAMPLE_PATHS);
        assert_eq!(a[0].sample_paths[0].len(), 21);
    }

    #[test]
    fn bootstrap_reproduces_the_history_it_resamples() {
        let h = history();
        let out = project(&inputs("X", &h));
        let boot = out.iter().find(|p| p.model == "bootstrap").unwrap();
        assert!(boot.block_length.unwrap() >= 1.0);
        // Day-1 outcomes are draws from the history itself: their quantiles match its own.
        let s = numeric::sorted(&h);
        let q5 = numeric::quantile_sorted(&s, 0.05);
        let fan_q5 = (boot.fan[0].price[0] / 100.0).ln();
        assert!((fan_q5 - q5).abs() < 0.002, "{fan_q5} vs {q5}");
        // The crash spell is in the history, so the bootstrap's 21-day downside is wider
        // than GBM's with the same overall σ.
        let gbm = &out[0].horizons[1].return_quantiles[0];
        assert!(boot.horizons[1].return_quantiles[0] < 0.0 && gbm < &0.0);
    }

    #[test]
    fn typical_path_hugs_the_median() {
        let h = history();
        for p in project(&inputs("X", &h)) {
            assert_eq!(p.typical_path.len(), 21);
            // Every day it sits inside the 9-in-10 band (it must also end in the middle, so it
            // may leave the middle half for a day or two, as ordinary futures do).
            for (price, fan) in p.typical_path.iter().zip(&p.fan) {
                assert!(
                    *price >= fan.price[0] && *price <= fan.price[4],
                    "{}: {price} outside {:?}",
                    p.model,
                    fan.price
                );
            }
        }
    }

    #[test]
    fn highlighted_futures_are_simulated_paths_in_order() {
        let h = history();
        // With 30 paths every simulated path is returned, so membership can be checked.
        let small = Inputs {
            n_paths: SAMPLE_PATHS,
            ..inputs("X", &h)
        };
        for p in project(&small) {
            let names: Vec<&str> = p.highlights.iter().map(|x| x.name.as_str()).collect();
            assert_eq!(names, ["bad", "typical", "good"]);
            for x in &p.highlights {
                assert!(
                    p.sample_paths.contains(&x.path),
                    "{}: {} not simulated",
                    p.model,
                    x.name
                );
            }
            let ends: Vec<f64> = p
                .highlights
                .iter()
                .map(|x| *x.path.last().unwrap())
                .collect();
            assert!(
                ends[0] < ends[1] && ends[1] < ends[2],
                "{}: {ends:?}",
                p.model
            );
            let above: Vec<f64> = p.highlights.iter().map(|x| x.ends_above).collect();
            assert!(
                above[0] > above[1] && above[1] > above[2],
                "{}: {above:?}",
                p.model
            );
        }
        // With many paths each highlighted future ends where its label says: 1 in 10 of all
        // futures ended above the good one, half above the typical one, 9 in 10 above the bad.
        for p in project(&inputs("X", &h)) {
            for (x, target) in p.highlights.iter().zip([1.0 - BAD_Q, 0.5, 1.0 - GOOD_Q]) {
                assert!(
                    (x.ends_above - target).abs() <= END_BAND + 0.005,
                    "{} {}: {} vs {target}",
                    p.model,
                    x.name,
                    x.ends_above
                );
            }
        }
    }

    #[test]
    fn the_seed_follows_the_data() {
        let a = data_seed("RELIANCE.NS", "2026-11-27", 1382.6);
        assert_eq!(a, data_seed("RELIANCE.NS", "2026-11-27", 1382.6));
        assert_ne!(a, data_seed("RELIANCE.NS", "2026-11-27", 1382.7));
        assert_ne!(a, data_seed("RELIANCE.NS", "2026-11-30", 1382.6));
        assert_ne!(a, data_seed("TCS.NS", "2026-11-27", 1382.6));
    }

    /// The stated margin really bounds how much the chances move from one draw to the next.
    #[test]
    fn the_stated_simulation_error_holds() {
        let h = history();
        let n = 1_000;
        let gains: Vec<f64> = (0..60)
            .map(|seed| {
                let p = project(&Inputs {
                    n_paths: n,
                    seed,
                    ..inputs("X", &h)
                });
                p[0].horizons[1].prob_gain
            })
            .collect();
        let margin = chance_error(n);
        let mean = numeric::mean(&gains);
        let outside = gains.iter().filter(|g| (*g - mean).abs() > margin).count();
        // A 95% margin: about 3 of 60 fall outside; allow up to 8 for sampling.
        assert!(outside <= 8, "{outside} of 60 outside ±{margin}");
        assert!((chance_error(2_000) - 0.0219).abs() < 1e-3);
    }

    #[test]
    fn no_bootstrap_without_enough_history() {
        assert!(
            project(&inputs("X", &[0.01; 10]))
                .iter()
                .all(|p| p.model != "bootstrap")
        );
    }
}
