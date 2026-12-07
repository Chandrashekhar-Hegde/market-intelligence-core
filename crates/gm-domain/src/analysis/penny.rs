//! Penny shares (0.25): when they have paid, which ones were wiped out less, and how to hold them.
//!
//! From `gm-api/src/bin/multibagger.rs`, NSE's daily files 2015–2026, every listing including the
//! delisted (METHODOLOGY, "Penny shares and multibaggers"):
//! - Touching 10× within 3 years is rare: about 1 start in 25 under ₹10, mostly in the 2020–23
//!   small-cap boom, while about 1 in 3 lost 80% or stopped trading.
//! - Picking the cheapest, most fallen shares failed out of sample: more wipe-outs, fewer 10×.
//! - What held in both halves of the decade: leaving out the cheapest fifth, the wildest swings
//!   and the most collapsed halved the wipe-outs (22% to 14% in 2020–23) without lowering the
//!   median; and penny shares bought after small caps fell 30% or more did far better
//!   (a basket of 20: median 1.80× in 2016–19 and 4.14× in 2020–23, against 0.86× and 2.56×).
//! - That last finding rests on few small-cap crashes (2018–19, 2020): a lean, not a proof.
use serde::{Deserialize, Serialize};

/// A penny share: under this price.
pub const PENNY_PRICE: f64 = 20.0;
/// Tradeable: traded this much on a typical day of the last 20 (₹10 lakh).
pub const MIN_TRADED: f64 = 1e6;
/// The safer-penny rule, cut points from 2016–19 starts only (`bin/multibagger`): not the
/// cheapest fifth, swings in the calmer three fifths, not the fifth furthest below its high.
pub const SAFER_MIN_PRICE: f64 = 5.2;
pub const SAFER_MAX_SWING: f64 = 0.62;
pub const SAFER_MAX_FALL: f64 = 0.78;
/// Small caps this far under their 2-year high open the window.
pub const WINDOW_FALL: f64 = 0.30;
/// Shares in a basket, equal money each.
pub const BASKET: usize = 20;
/// How long the study held them.
pub const HOLD_YEARS: u32 = 3;

/// Why a penny share is not on the safer list, or None when it is.
pub fn not_safer(price: f64, swing_a_year: f64, fall_from_high: f64) -> Option<&'static str> {
    if price < SAFER_MIN_PRICE {
        Some("under ₹5.20: the cheapest fifth were wiped out most")
    } else if swing_a_year >= SAFER_MAX_SWING {
        Some("swings 62% a year or more: the wildest were wiped out most")
    } else if fall_from_high < -SAFER_MAX_FALL {
        Some("78% or more under its 2-year high: the most collapsed rarely came back")
    } else {
        None
    }
}

/// The small caps now: NIFTY Smallcap 100 against its 2-year high and its 200-day average.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cycle {
    pub level: f64,
    pub fall_from_high: f64,
    pub over_average: f64,
    /// Small caps are `WINDOW_FALL` or more under their 2-year high.
    pub window_open: bool,
}

/// The cycle from the index's closes, oldest first (about 2 years); None with too few.
pub fn cycle(closes: &[f64]) -> Option<Cycle> {
    if closes.len() < 200 {
        return None;
    }
    let level = *closes.last()?;
    let high = closes.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let avg = closes[closes.len() - 200..].iter().sum::<f64>() / 200.0;
    let fall = level / high - 1.0;
    Some(Cycle {
        level,
        fall_from_high: fall,
        over_average: level / avg,
        window_open: fall <= -WINDOW_FALL,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safer_list_leaves_out_the_cheapest_the_wildest_and_the_most_collapsed() {
        assert_eq!(not_safer(12.0, 0.45, -0.40), None);
        assert!(
            not_safer(4.9, 0.45, -0.40)
                .unwrap()
                .starts_with("under ₹5.20")
        );
        assert!(
            not_safer(12.0, 0.70, -0.40)
                .unwrap()
                .starts_with("swings 62%")
        );
        assert!(
            not_safer(12.0, 0.45, -0.85)
                .unwrap()
                .starts_with("78% or more")
        );
    }

    #[test]
    fn the_window_opens_when_small_caps_are_30pc_under_their_high() {
        // Up to 100, then down to 65: 35% under the high.
        let mut c: Vec<f64> = (0..300).map(|i| 50.0 + i as f64 / 6.0).collect();
        c.extend((0..100).map(|i| 100.0 - 0.35 * i as f64));
        let now = cycle(&c).unwrap();
        assert!(now.window_open, "{now:?}");
        assert!((now.fall_from_high - (65.35 / 100.0 - 1.0)).abs() < 0.01);
        // Near the high it is shut.
        let up: Vec<f64> = (0..300).map(|i| 50.0 + i as f64).collect();
        assert!(!cycle(&up).unwrap().window_open);
        assert!(cycle(&up[..100]).is_none());
    }
}
