//! A foreign-currency price in rupees (0.18, #258): what an Indian holding gold futures, crude,
//! crypto or a US share actually gets back is the price's move and the currency's move together.
use chrono::NaiveDate;

/// Each dated price times the rate on that date, or the last rate known before it (exchange
/// rates and markets keep different holidays). Dates before the first rate are left out.
/// `rates` and `prices` are in date order.
pub fn in_rupees(prices: &[(NaiveDate, f64)], rates: &[(NaiveDate, f64)]) -> Vec<(NaiveDate, f64)> {
    let mut out = Vec::with_capacity(prices.len());
    let mut k = 0;
    let mut rate = None;
    for &(d, p) in prices {
        while k < rates.len() && rates[k].0 <= d {
            if rates[k].1.is_finite() && rates[k].1 > 0.0 {
                rate = Some(rates[k].1);
            }
            k += 1;
        }
        if let Some(r) = rate {
            out.push((d, p * r));
        }
    }
    out
}

/// Daily log returns of a dated series (skipping non-positive prices).
pub fn log_returns(series: &[(NaiveDate, f64)]) -> Vec<f64> {
    series
        .windows(2)
        .filter(|w| w[0].1 > 0.0 && w[1].1 > 0.0)
        .map(|w| (w[1].1 / w[0].1).ln())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, n).unwrap()
    }

    #[test]
    fn a_dollar_asset_flat_in_dollars_moves_exactly_with_the_rupee() {
        // Gold flat at $100; the dollar from ₹80 to ₹88 (the rupee weakens 10%).
        let gold: Vec<_> = (2..=6).map(|n| (d(n), 100.0)).collect();
        let usd = [(d(1), 80.0), (d(3), 84.0), (d(6), 88.0)];
        let inr = in_rupees(&gold, &usd);
        // Day 2 uses day 1's rate; day 4 and 5 carry day 3's.
        assert_eq!(
            inr,
            vec![
                (d(2), 8_000.0),
                (d(3), 8_400.0),
                (d(4), 8_400.0),
                (d(5), 8_400.0),
                (d(6), 8_800.0)
            ]
        );
        let total: f64 = log_returns(&inr).iter().sum();
        assert!((total - (88.0f64 / 80.0).ln()).abs() < 1e-12);
    }

    #[test]
    fn prices_before_the_first_rate_are_left_out_and_bad_rates_skipped() {
        let p = [(d(1), 10.0), (d(2), 11.0), (d(3), 12.0)];
        let r = [(d(2), f64::NAN), (d(3), 2.0)];
        assert_eq!(in_rupees(&p, &r), vec![(d(3), 24.0)]);
        // A 5% dollar gain on a flat-rupee day is a 5% rupee gain, worked by hand.
        let q = [(d(1), 100.0), (d(2), 105.0)];
        let flat = [(d(1), 90.0)];
        assert!((log_returns(&in_rupees(&q, &flat))[0] - (1.05f64).ln()).abs() < 1e-12);
    }
}
