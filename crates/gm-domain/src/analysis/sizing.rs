//! How much to buy, and what the odds of a stop-and-target trade are (#230): the maths behind
//! the book's risk rules, for the Setup check.
//!
//! - **Size from the stop:** risk a fixed share of capital on the distance to the stop
//!   (Van Tharp's "position sizing"; the book's 0.25–0.8%).
//! - **Odds of target before stop:** log price as Brownian motion with drift μ and volatility σ.
//!   The chance of rising `a` before falling `b` is (1 − e^{2μb/σ²}) / (e^{−2μa/σ²} − e^{2μb/σ²})
//!   (scale function of a diffusion; Karlin & Taylor 1981, ch. 15). With no drift it is
//!   b/(a+b): 1/(1+R) for a 1:R trade.
//! - **Kelly cap:** the share of capital that maximises long-run growth for a bet won with chance
//!   p paying R to 1, f* = p − (1−p)/R (Kelly 1956; Thorp 2006). Risking more than f* lowers
//!   growth; risking more than 2f* loses money in the long run.
//! - **Streaks:** a seeded simulation of trade sequences: how likely a 10% fall of the account is.
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardUniform};
use serde::{Deserialize, Serialize};

/// The book's risk per trade: 0.6% normally, 0.3% after losses, 0.25% in a bad market.
pub const RISK_NORMAL: f64 = 0.006;
pub const RISK_AFTER_LOSSES: f64 = 0.003;
pub const RISK_BAD_MARKET: f64 = 0.0025;
/// The book's "after consecutive losses": two in a row.
pub const LOSSES_IN_A_ROW: usize = 2;
/// A fall of the account worth warning about.
pub const ACCOUNT_FALL: f64 = 0.10;
pub const STREAK_PATHS: usize = 10_000;

/// Whole shares to buy so that a stop costs `risk_share` of `capital`, costs included.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub shares: u64,
    pub notional: f64,
    /// What hitting the stop loses, including the round trip's costs.
    pub loss_at_stop: f64,
    /// True when the money, not the risk, limited the size.
    pub capped_by_capital: bool,
}

/// None when the stop is not under the entry or not even one share fits.
pub fn position(
    capital: f64,
    risk_share: f64,
    entry: f64,
    stop: f64,
    cost: f64,
) -> Option<Position> {
    if !(stop < entry && entry > 0.0 && capital > 0.0 && risk_share > 0.0) {
        return None;
    }
    let per_share = entry - stop + entry * cost;
    let by_risk = (capital * risk_share / per_share).floor();
    let by_money = (capital / (entry * (1.0 + cost))).floor();
    let shares = by_risk.min(by_money);
    (shares >= 1.0).then_some(Position {
        shares: shares as u64,
        notional: shares * entry,
        loss_at_stop: shares * per_share,
        capped_by_capital: by_money < by_risk,
    })
}

/// The chance of reaching `target` before `stop` from `entry`, for log prices with daily drift
/// `mu` and daily volatility `sigma`.
pub fn target_first(entry: f64, stop: f64, target: f64, mu: f64, sigma: f64) -> f64 {
    let (a, b) = ((target / entry).ln(), (entry / stop).ln());
    let k = 2.0 * mu / (sigma * sigma);
    if !k.is_finite() || (k * a.max(b)).abs() < 1e-9 {
        return b / (a + b);
    }
    (1.0 - (k * b).exp()) / ((-k * a).exp() - (k * b).exp())
}

/// Kelly's growth-optimal share of capital for a bet won with chance `p` paying `r` to 1;
/// zero when there is no edge.
pub fn kelly(p: f64, r: f64) -> f64 {
    (p - (1.0 - p) / r).max(0.0)
}

/// The chance that `n` trades, each won with chance `p` (gaining `r` times `risk`) or lost
/// (losing `risk`), take the account down `ACCOUNT_FALL` from its high at some point.
pub fn chance_of_fall(p: f64, r: f64, risk: f64, n: usize, seed: u64) -> f64 {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let mut fell = 0;
    for _ in 0..STREAK_PATHS {
        let (mut equity, mut high) = (1.0_f64, 1.0_f64);
        for _ in 0..n {
            let u: f64 = StandardUniform.sample(&mut rng);
            equity *= if u < p { 1.0 + r * risk } else { 1.0 - risk };
            high = high.max(equity);
            if equity <= high * (1.0 - ACCOUNT_FALL) {
                fell += 1;
                break;
            }
        }
    }
    fell as f64 / STREAK_PATHS as f64
}

/// The book's risk for the next trade.
pub fn book_risk(market_above_10ema: bool, losses_in_a_row: usize) -> f64 {
    if !market_above_10ema {
        RISK_BAD_MARKET
    } else if losses_in_a_row >= LOSSES_IN_A_ROW {
        RISK_AFTER_LOSSES
    } else {
        RISK_NORMAL
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_follows_the_stop_and_never_spends_more_than_there_is() {
        // ₹10 lakh, 0.6%: ₹6,000 at risk on a ₹10 stop (plus 0.25% of ₹1,000 cost) = 480 shares.
        let p = position(1_000_000.0, 0.006, 1_000.0, 990.0, 0.0025).unwrap();
        assert_eq!(p.shares, 480);
        assert!((p.loss_at_stop - 480.0 * 12.5).abs() < 1e-9 && p.loss_at_stop <= 6_000.0);
        // A tiny stop would buy more than the money allows.
        let p = position(100_000.0, 0.006, 1_000.0, 999.9, 0.0).unwrap();
        assert!(p.capped_by_capital && p.shares == 100);
        assert!(position(100_000.0, 0.006, 1_000.0, 1_000.0, 0.0).is_none());
    }

    #[test]
    fn target_first_is_one_in_r_plus_one_without_drift_and_rises_with_it() {
        // 1:3 in log terms: stop e^-0.03, target e^+0.09.
        let (e, s, t) = (100.0, 100.0 * (-0.03f64).exp(), 100.0 * 0.09f64.exp());
        assert!((target_first(e, s, t, 0.0, 0.02) - 0.25).abs() < 1e-9);
        let up = target_first(e, s, t, 0.001, 0.02);
        assert!(up > 0.25 && up < 1.0, "{up}");
        assert!(target_first(e, s, t, -0.001, 0.02) < 0.25);
        // A tiny drift agrees with the driftless answer.
        assert!((target_first(e, s, t, 1e-12, 0.02) - 0.25).abs() < 1e-6);
    }

    /// The closed form against a seeded simulation of the same diffusion.
    #[test]
    fn target_first_matches_a_simulation() {
        use rand_distr::StandardNormal;
        let (mu, sigma, dt): (f64, f64, f64) = (0.0005, 0.02, 1.0 / 50.0);
        let mut rng = ChaCha8Rng::seed_from_u64(7);
        let (mut wins, n) = (0, 4_000);
        for _ in 0..n {
            let mut x = 0.0;
            loop {
                let z: f64 = StandardNormal.sample(&mut rng);
                x += mu * dt + sigma * dt.sqrt() * z;
                if x >= 0.06 {
                    wins += 1;
                    break;
                }
                if x <= -0.03 {
                    break;
                }
            }
        }
        let want = target_first(
            100.0,
            100.0 * (-0.03f64).exp(),
            100.0 * 0.06f64.exp(),
            mu,
            sigma,
        );
        let got = wins as f64 / n as f64;
        assert!(
            (got - want).abs() < 0.03,
            "simulated {got:.3}, formula {want:.3}"
        );
    }

    #[test]
    fn kelly_and_the_books_risk() {
        assert!((kelly(0.5, 2.0) - 0.25).abs() < 1e-12);
        assert_eq!(kelly(0.25, 3.0), 0.0);
        assert_eq!(book_risk(false, 0), RISK_BAD_MARKET);
        assert_eq!(book_risk(true, 2), RISK_AFTER_LOSSES);
        assert_eq!(book_risk(true, 0), RISK_NORMAL);
    }

    #[test]
    fn bigger_bets_fall_further_more_often() {
        let small = chance_of_fall(0.3, 3.0, 0.006, 50, 1);
        let big = chance_of_fall(0.3, 3.0, 0.03, 50, 1);
        assert!(small < big && big > 0.5, "{small} {big}");
        assert_eq!(
            small,
            chance_of_fall(0.3, 3.0, 0.006, 50, 1),
            "same seed, same answer"
        );
    }
}
