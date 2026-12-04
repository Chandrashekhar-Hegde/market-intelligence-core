//! Random matrices (0.19, #265): which correlations between shares are real.
//!
//! The correlations of N shares measured over T days are noisy. If the shares were unrelated, the
//! correlation matrix's eigenvalues would fall between the Marchenko-Pastur bounds
//! λ± = (1 ± √(N/T))². Eigenvalues above λ+ are real structure: the market as a whole, then
//! sectors. Clipping replaces the eigenvalues inside the noise band by their average (keeping
//! the trace), which removes noise the eigenvectors can't support (Laloux, Cizeau, Bouchaud &
//! Potters 1999; Bouchaud & Potters 2009).
// Matrix maths: index loops mirror the formulas (Σ_k λ_k v_k[i] v_k[j]); iterators obscure them.
#![allow(clippy::needless_range_loop)]

use serde::{Deserialize, Serialize};

use super::{multi::sym_eigen, numeric};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spectrum {
    pub n: usize,
    pub t: usize,
    /// Eigenvalues of the correlation matrix, largest first (they sum to n).
    pub eigenvalues: Vec<f64>,
    pub lambda_minus: f64,
    pub lambda_plus: f64,
    /// Eigenvalues above λ+: the real patterns.
    pub n_signal: usize,
    /// The largest eigenvalue's share of the total: how much the whole market moves together.
    pub market_share: f64,
    /// Inverse participation ratio of each real pattern: about 1/n when every share takes part
    /// equally, near 1 when one share carries it.
    pub ipr: Vec<f64>,
}

/// λ± for N series over T observations (unit variance).
pub fn mp_bounds(n: usize, t: usize) -> (f64, f64) {
    let q = n as f64 / t as f64;
    ((1.0 - q.sqrt()).powi(2), (1.0 + q.sqrt()).powi(2))
}

pub fn spectrum(corr: &[Vec<f64>], t: usize) -> Spectrum {
    let n = corr.len();
    let (vals, vecs) = sym_eigen(corr);
    let (lo, hi) = mp_bounds(n, t);
    let n_signal = vals.iter().filter(|v| **v > hi).count();
    let total: f64 = vals.iter().sum();
    Spectrum {
        n,
        t,
        market_share: vals.first().map_or(0.0, |v| v / total),
        ipr: vecs
            .iter()
            .take(n_signal)
            .map(|v| v.iter().map(|x| x.powi(4)).sum())
            .collect(),
        eigenvalues: vals,
        lambda_minus: lo,
        lambda_plus: hi,
        n_signal,
    }
}

/// The correlation matrix with its noise eigenvalues (at or below λ+) replaced by their average,
/// rebuilt and given a unit diagonal again.
pub fn clip(corr: &[Vec<f64>], t: usize) -> Vec<Vec<f64>> {
    let n = corr.len();
    let (vals, vecs) = sym_eigen(corr);
    let (_, hi) = mp_bounds(n, t);
    let noise: Vec<f64> = vals.iter().copied().filter(|v| *v <= hi).collect();
    let avg = noise.iter().sum::<f64>() / noise.len().max(1) as f64;
    let lam: Vec<f64> = vals
        .iter()
        .map(|v| if *v > hi { *v } else { avg })
        .collect();
    let mut c = vec![vec![0.0; n]; n];
    for (k, v) in vecs.iter().enumerate() {
        for i in 0..n {
            for j in 0..n {
                c[i][j] += lam[k] * v[i] * v[j];
            }
        }
    }
    let d: Vec<f64> = (0..n).map(|i| c[i][i].sqrt()).collect();
    for i in 0..n {
        for j in 0..n {
            c[i][j] /= d[i] * d[j];
        }
    }
    c
}

/// The correlation of each pair of series (each the same length).
pub fn correlation(series: &[Vec<f64>]) -> Vec<Vec<f64>> {
    super::multi::corr_matrix(series)
}

/// Fully invested minimum-variance weights w = C⁻¹1 / 1ᵀC⁻¹1 for a covariance C.
pub fn min_variance(cov: &[Vec<f64>]) -> Option<Vec<f64>> {
    let inv = numeric::invert(cov.to_vec())?;
    let raw: Vec<f64> = inv.iter().map(|row| row.iter().sum()).collect();
    let s: f64 = raw.iter().sum();
    (s.abs() > 1e-300).then(|| raw.iter().map(|w| w / s).collect())
}

/// The covariance from a correlation and the series' own daily standard deviations.
pub fn covariance(corr: &[Vec<f64>], sd: &[f64]) -> Vec<Vec<f64>> {
    corr.iter()
        .enumerate()
        .map(|(i, row)| {
            row.iter()
                .enumerate()
                .map(|(j, c)| c * sd[i] * sd[j])
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, StandardNormal};

    fn noise(n: usize, t: usize, seed: u64) -> Vec<Vec<f64>> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        (0..n)
            .map(|_| (0..t).map(|_| StandardNormal.sample(&mut rng)).collect())
            .collect()
    }

    #[test]
    fn unrelated_series_stay_inside_the_noise_band() {
        let x = noise(60, 240, 1);
        let s = spectrum(&correlation(&x), 240);
        // N/T = 1/4: λ+ = 2.25. Finite size lets the edge spill a little, never far.
        assert!((s.lambda_plus - 2.25).abs() < 1e-12);
        assert!(s.n_signal <= 1, "{:?}", &s.eigenvalues[..3]);
        assert!(s.eigenvalues[0] < s.lambda_plus * 1.15);
        assert!(
            (s.eigenvalues.iter().sum::<f64>() - 60.0).abs() < 1e-8,
            "trace kept"
        );
    }

    #[test]
    fn a_planted_market_and_a_sector_are_found_and_the_rest_is_cleaned_away() {
        // Every series = 0.5 × market + (first 15 only) 0.6 × sector + noise.
        let (n, t) = (60, 400);
        let mut rng = ChaCha8Rng::seed_from_u64(2);
        let draw = |rng: &mut ChaCha8Rng| -> Vec<f64> {
            (0..t).map(|_| StandardNormal.sample(rng)).collect()
        };
        let market = draw(&mut rng);
        let sector = draw(&mut rng);
        let x: Vec<Vec<f64>> = (0..n)
            .map(|i| {
                let e = draw(&mut rng);
                (0..t)
                    .map(|k| 0.5 * market[k] + if i < 15 { 0.6 * sector[k] } else { 0.0 } + e[k])
                    .collect()
            })
            .collect();
        let c = correlation(&x);
        let s = spectrum(&c, t);
        assert_eq!(s.n_signal, 2, "{:?}", &s.eigenvalues[..4]);
        // The market mode involves everyone; the sector only its fifteen (higher IPR).
        assert!(s.ipr[1] > 2.0 * s.ipr[0], "{:?}", s.ipr);
        let cl = clip(&c, t);
        for i in 0..n {
            assert!((cl[i][i] - 1.0).abs() < 1e-9);
        }
        // Clipping pulls the unrelated pairs' noise towards their true common correlation.
        let true_rho = 0.25 / 1.25;
        let err = |m: &[Vec<f64>]| {
            let mut e = 0.0;
            for i in 15..n {
                for j in i + 1..n {
                    e += (m[i][j] - true_rho).powi(2);
                }
            }
            e
        };
        assert!(err(&cl) < 0.5 * err(&c), "{} vs {}", err(&cl), err(&c));
    }

    #[test]
    fn minimum_variance_weights_sum_to_one_and_favour_the_calm() {
        let cov = vec![vec![0.04, 0.0], vec![0.0, 0.01]];
        let w = min_variance(&cov).unwrap();
        assert!((w[0] + w[1] - 1.0).abs() < 1e-12);
        // 1/σ² weighting: 0.01/0.05 and 0.04/0.05.
        assert!((w[0] - 0.2).abs() < 1e-12 && (w[1] - 0.8).abs() < 1e-12);
    }
}
