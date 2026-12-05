//! How much a share moves with copper, crude, banks, the rupee and the other market-news assets,
//! beyond what its home market explains: r_stock = a + β_m·r_market + β·r_factor + e, one
//! regression per factor, on daily log returns the caller has aligned by date.

use serde::Serialize;

use super::numeric::ols;

/// Daily returns the regression uses: about two years of sessions.
pub const EXPOSURE_DAYS: usize = 500;
/// A factor counts only when |β / se| reaches this (two-sided 5% test, the usual bar).
pub const EXPOSURE_T: f64 = 2.0;
/// Market news reaches a share only through an asset it moves at least half as much as, beyond
/// its market: smaller betas are mostly sector rotation, not an economic channel.
pub const MIN_TIE_BETA: f64 = 0.5;
/// Fewest aligned days for a regression (about six months).
pub const MIN_EXPOSURE_DAYS: usize = 120;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Exposure {
    pub asset: String,
    /// The share's move for a 1% move in the asset, beyond the market.
    pub beta: f64,
    pub t: f64,
}

/// Exposures that pass `EXPOSURE_T`, strongest first. `market` and every factor are aligned with
/// `stock` (same length, same days); the last `EXPOSURE_DAYS` are used.
pub fn exposures(stock: &[f64], market: &[f64], factors: &[(&str, &[f64])]) -> Vec<Exposure> {
    let n = stock.len().min(EXPOSURE_DAYS);
    let from = stock.len() - n;
    let mut out: Vec<Exposure> = factors
        .iter()
        .filter(|(_, f)| f.len() == stock.len() && market.len() == stock.len())
        .filter_map(|(asset, f)| {
            if n < MIN_EXPOSURE_DAYS {
                return None;
            }
            let rows: Vec<Vec<f64>> = (from..stock.len())
                .map(|i| vec![1.0, market[i], f[i]])
                .collect();
            let fit = ols(&rows, &stock[from..])?;
            let (beta, se) = (fit.coef[2], fit.se[2]);
            let t = if se > 0.0 { beta / se } else { 0.0 };
            (t.is_finite() && t.abs() >= EXPOSURE_T).then(|| Exposure {
                asset: asset.to_string(),
                beta,
                t,
            })
        })
        .collect();
    out.sort_by(|a, b| b.t.abs().total_cmp(&a.t.abs()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, Normal};

    #[test]
    fn a_share_tied_to_copper_shows_its_beta_and_an_unrelated_asset_does_not() {
        let mut rng = ChaCha8Rng::seed_from_u64(7);
        let z = Normal::new(0.0, 0.01).unwrap();
        let n = 600;
        let market: Vec<f64> = (0..n).map(|_| z.sample(&mut rng)).collect();
        let copper: Vec<f64> = (0..n).map(|_| z.sample(&mut rng) * 1.5).collect();
        let gold: Vec<f64> = (0..n).map(|_| z.sample(&mut rng)).collect();
        let stock: Vec<f64> = (0..n)
            .map(|i| 0.9 * market[i] + 0.5 * copper[i] + z.sample(&mut rng))
            .collect();
        let got = exposures(&stock, &market, &[("copper", &copper), ("gold", &gold)]);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].asset, "copper");
        assert!((got[0].beta - 0.5).abs() < 0.1, "{got:?}");
        assert!(got[0].t > EXPOSURE_T);
        // Too short a history: nothing.
        assert!(exposures(&stock[..50], &market[..50], &[("copper", &copper[..50])]).is_empty());
    }
}
