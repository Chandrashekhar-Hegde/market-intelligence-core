//! Where today's close is likely to land (9 in 10), from the price now and how far the session
//! has run. Ported from the web app (Phase 0.10) when the GPUI app replaced it.
//!
//! Fitted on the NIFTY 50's 5-minute bars (50 stocks × 60 days, 31 Aug–27 Nov 2026): for each
//! half hour since the open, the share of a day's open-to-close variance still to come (it is
//! U-shaped: the first and last half hours carry a third of it) and the band, in units of that
//! remaining volatility, that held 90% of closes. Fitted on the first 30 days, it held 88.8% on
//! the last 30; the old time-based range held 94% (too wide midday, too narrow late).

/// [minutes since the open, share of the variance still to come, 90% band].
pub const CLOSE_PROFILE: [(f64, f64, f64); 14] = [
    (0.0, 1.0, 1.54),
    (30.0, 0.82, 1.54),
    (60.0, 0.714, 1.47),
    (90.0, 0.636, 1.44),
    (120.0, 0.574, 1.45),
    (150.0, 0.519, 1.43),
    (180.0, 0.469, 1.4),
    (210.0, 0.416, 1.4),
    (240.0, 0.368, 1.39),
    (270.0, 0.323, 1.26),
    (300.0, 0.276, 1.27),
    (330.0, 0.227, 1.21),
    (360.0, 0.15, 1.1),
    (375.0, 0.0, 1.1),
];
/// NSE's regular session, 09:15–15:30. Other markets use the same profile by share of session.
pub const SESSION_MINUTES: f64 = 375.0;
/// Open-to-close moves used for the daily volatility, and the fewest that are enough.
pub const OC_DAYS: usize = 250;
pub const MIN_OC_DAYS: usize = 60;

fn interpolate(minutes: f64, pick: impl Fn(&(f64, f64, f64)) -> f64) -> f64 {
    let m = minutes.clamp(0.0, SESSION_MINUTES);
    for w in CLOSE_PROFILE.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        if m <= b.0 {
            return pick(a) + (pick(b) - pick(a)) * (m - a.0) / (b.0 - a.0);
        }
    }
    pick(&CLOSE_PROFILE[CLOSE_PROFILE.len() - 1])
}

/// Standard deviation of daily open-to-close log moves over the last `OC_DAYS` sessions.
pub fn open_to_close_vol(bars: &[(f64, f64)]) -> Option<f64> {
    let moves: Vec<f64> = bars[bars.len().saturating_sub(OC_DAYS)..]
        .iter()
        .filter(|(o, c)| *o > 0.0 && *c > 0.0)
        .map(|(o, c)| (c / o).ln())
        .collect();
    if moves.len() < MIN_OC_DAYS {
        return None;
    }
    let mean = moves.iter().sum::<f64>() / moves.len() as f64;
    let var = moves.iter().map(|m| (m - mean).powi(2)).sum::<f64>() / (moves.len() - 1) as f64;
    Some(var.sqrt())
}

/// Today's close range (9 in 10) from `price`, with `elapsed` the share of the session gone.
/// None once the session is over or without a usable volatility.
pub fn close_range_today(price: f64, sd_open_close: f64, elapsed: f64) -> Option<(f64, f64)> {
    if !(price > 0.0 && sd_open_close > 0.0 && elapsed < 1.0) {
        return None;
    }
    let minutes = elapsed.max(0.0) * SESSION_MINUTES;
    let half = interpolate(minutes, |r| r.2) * sd_open_close * interpolate(minutes, |r| r.1).sqrt();
    Some((price * (-half).exp(), price * half.exp()))
}

/// The share of the random-walk spread the close actually showed (0.26, `bin/close_odds`): fitted
/// on 300 shares' 5-minute bars before 21 Oct 2026 by the Brier score, then calibrated on the
/// sessions after (said 70–80%, 74% closed up; said 20–30%, 27%). NSE's close is an average of
/// the last half hour, which smooths the end of the day.
pub const CLOSE_ODDS_SPREAD: f64 = 0.61;

/// The chance today's close ends above yesterday's (0.26): the price now and the variance still
/// to come in the session (the fitted profile), as a random walk from here. None once the session
/// is over.
pub fn chance_up_today(
    price: f64,
    prev_close: f64,
    sd_open_close: f64,
    elapsed: f64,
) -> Option<f64> {
    use statrs::distribution::{ContinuousCDF, Normal};
    if !(price > 0.0 && prev_close > 0.0 && sd_open_close > 0.0 && elapsed < 1.0) {
        return None;
    }
    let left = interpolate(elapsed.max(0.0) * SESSION_MINUTES, |r| r.1);
    let sd = sd_open_close * left.max(1e-6).sqrt() * CLOSE_ODDS_SPREAD;
    Some(Normal::standard().cdf((price / prev_close).ln() / sd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chance_of_closing_up_follows_the_move_so_far_and_the_time_left() {
        // Flat on the day: even. Up 1% with a 1% day's swing half-way through: likely up.
        assert!((chance_up_today(100.0, 100.0, 0.01, 0.5).unwrap() - 0.5).abs() < 1e-12);
        let half = chance_up_today(101.0, 100.0, 0.01, 0.5).unwrap();
        let late = chance_up_today(101.0, 100.0, 0.01, 0.95).unwrap();
        assert!(half > 0.8 && late > half, "{half} {late}");
        assert!(chance_up_today(99.0, 100.0, 0.01, 0.5).unwrap() < 0.2);
        assert!(chance_up_today(101.0, 100.0, 0.01, 1.0).is_none());
    }

    #[test]
    fn half_way_through_the_fitted_band_covers_the_variance_still_to_come() {
        // 187.5 minutes in: variance left between 0.469 and 0.416, band 1.40.
        let (lo, hi) = close_range_today(100.0, 0.01, 0.5).unwrap();
        let half = 1.4 * 0.01 * (0.469 + (0.416 - 0.469) * 7.5 / 30.0_f64).sqrt();
        assert!((hi - 100.0 * half.exp()).abs() < 1e-10);
        assert!((lo - 100.0 * (-half).exp()).abs() < 1e-10);
    }

    #[test]
    fn it_narrows_through_the_day_but_keeps_the_busy_last_half_hour() {
        let width = |e: f64| {
            let (lo, hi) = close_range_today(100.0, 0.012, e).unwrap();
            hi - lo
        };
        assert!(width(0.1) > width(0.5) && width(0.5) > width(0.9));
        // With 8% of the time left about 19% of the variance is still to come: wider than
        // time-based scaling would make it.
        assert!(width(0.92) / width(0.1) > (0.08_f64 / 0.9).sqrt());
        assert!(close_range_today(100.0, 0.012, 1.0).is_none());
        assert!(close_range_today(100.0, 0.0, 0.5).is_none());
    }

    #[test]
    fn open_to_close_volatility_needs_enough_days() {
        let bars: Vec<(f64, f64)> = (0..100)
            .map(|i| (100.0, if i % 2 == 1 { 101.0 } else { 99.0 }))
            .collect();
        assert!((open_to_close_vol(&bars).unwrap() - 0.01005).abs() < 1e-4);
        assert!(open_to_close_vol(&bars[..30]).is_none());
    }
}
