//! Statistical mechanics (0.19, #267): many traders, one distribution.
//!
//! - **Maximum entropy:** knowing only a series' mean and variance, the least-committal
//!   (maximum-entropy) distribution is the bell curve (Jaynes 1957). How far the real
//!   distribution's entropy falls below that maximum, the negentropy, is how much structure the
//!   moves have beyond their "temperature" (volatility).
//! - **Permutation entropy** (Bandt & Pompe 2002): how disordered the order of moves is. The
//!   share of each up/down pattern of three days, as an entropy scaled to 1 for fully random
//!   order.
use serde::{Deserialize, Serialize};

/// Days in each permutation pattern: 3 gives 6 patterns, which ten years fill many times over
/// (Bandt & Pompe 2002 recommend orders 3 to 7 with n ≫ order!).
pub const PE_ORDER: usize = 3;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatMech {
    /// Permutation entropy of order 3, scaled to [0, 1]; 1 is fully random order.
    pub perm_entropy: f64,
    /// Entropy below a bell curve's of the same variance (nats); 0 for a bell curve.
    pub negentropy: f64,
}

pub fn statmech(returns: &[f64]) -> Option<StatMech> {
    Some(StatMech {
        perm_entropy: permutation_entropy(returns, PE_ORDER)?,
        negentropy: negentropy(returns)?,
    })
}

/// Normalised permutation entropy: each window of `order` values is replaced by the order of
/// its ranks (a stable sort, ties in order of appearance), and the entropy of those patterns'
/// shares is divided by ln(order!). As `ordpy.permutation_entropy(dx=order)`.
pub fn permutation_entropy(x: &[f64], order: usize) -> Option<f64> {
    if order < 2 || x.len() < order + 1 {
        return None;
    }
    // Ordered, so the float sum below is the same on every run (a HashMap's order is random).
    let mut counts: std::collections::BTreeMap<Vec<usize>, usize> = Default::default();
    for w in x.windows(order) {
        let mut idx: Vec<usize> = (0..order).collect();
        idx.sort_by(|&a, &b| w[a].total_cmp(&w[b]));
        *counts.entry(idx).or_default() += 1;
    }
    let n = (x.len() - order + 1) as f64;
    let h: f64 = counts
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            -p * p.ln()
        })
        .sum();
    let fact: f64 = (2..=order).map(|k| k as f64).product();
    Some(h / fact.ln())
}

/// Vasicek's (1976) spacing estimate of differential entropy, with window
/// m = ⌊√n + ½⌋ and the order statistics held at the ends: the mean of
/// ln(n / 2m · (X_(i+m) − X_(i−m))). As `scipy.stats.differential_entropy(method="vasicek")`.
pub fn vasicek_entropy(x: &[f64]) -> Option<f64> {
    let n = x.len();
    if n < 4 {
        return None;
    }
    let mut s = x.to_vec();
    s.sort_by(f64::total_cmp);
    let m = ((n as f64).sqrt() + 0.5).floor() as usize;
    let at = |i: isize| s[i.clamp(0, n as isize - 1) as usize];
    let total: f64 = (0..n as isize)
        .map(|i| (n as f64 / (2.0 * m as f64) * (at(i + m as isize) - at(i - m as isize))).ln())
        .sum();
    let h = total / n as f64;
    h.is_finite().then_some(h)
}

/// A bell curve's entropy at the series' variance, ½ ln(2πe σ²), minus the series' own.
pub fn negentropy(x: &[f64]) -> Option<f64> {
    let n = x.len() as f64;
    let m = x.iter().sum::<f64>() / n;
    let var = x.iter().map(|v| (v - m).powi(2)).sum::<f64>() / n;
    let gauss = 0.5 * (2.0 * std::f64::consts::PI * std::f64::consts::E * var).ln();
    Some(gauss - vasicek_entropy(x)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, StandardNormal, StudentT};

    /// Byte-identical on every call (production's audit caught the last digit moving).
    #[test]
    fn entropy_is_the_same_number_every_time() {
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let x: Vec<f64> = (0..2500).map(|_| StandardNormal.sample(&mut rng)).collect();
        let first = permutation_entropy(&x, 5).unwrap().to_bits();
        for _ in 0..50 {
            assert_eq!(permutation_entropy(&x, 5).unwrap().to_bits(), first);
        }
    }

    #[test]
    fn random_order_has_full_entropy_and_a_pattern_has_less() {
        let mut rng = ChaCha8Rng::seed_from_u64(1);
        let iid: Vec<f64> = (0..20_000)
            .map(|_| StandardNormal.sample(&mut rng))
            .collect();
        assert!(permutation_entropy(&iid, 3).unwrap() > 0.999);
        // A strongly persistent AR(1) repeats "up, up" and "down, down" more: less disorder.
        let mut x = 0.0;
        let ar: Vec<f64> = iid
            .iter()
            .map(|e| {
                x = 0.95 * x + e;
                x
            })
            .collect();
        // A random walk's levels give exactly 0.967 (two monotone patterns at 1/4, four at 1/8:
        // (2·¼·ln 4 + 4·⅛·ln 8) / ln 6); a persistent AR(1) comes close.
        let pe = permutation_entropy(&ar, 3).unwrap();
        assert!(pe < 0.975 && pe > 0.95, "{pe}");
        // A steady rise has one pattern only.
        let line: Vec<f64> = (0..100).map(|i| i as f64).collect();
        assert!(permutation_entropy(&line, 3).unwrap().abs() < 1e-12);
    }

    #[test]
    fn a_bell_curve_is_at_maximum_entropy_and_fat_tails_fall_below() {
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        let g: Vec<f64> = (0..20_000)
            .map(|_| StandardNormal.sample(&mut rng))
            .collect();
        // Vasicek's estimate is biased slightly low: a few hundredths at this size.
        assert!(
            negentropy(&g).unwrap().abs() < 0.03,
            "{}",
            negentropy(&g).unwrap()
        );
        let t = StudentT::new(3.0).unwrap();
        let fat: Vec<f64> = (0..20_000).map(|_| t.sample(&mut rng)).collect();
        assert!(
            negentropy(&fat).unwrap() > 0.1,
            "{}",
            negentropy(&fat).unwrap()
        );
    }
}
