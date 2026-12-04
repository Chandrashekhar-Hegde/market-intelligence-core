//! Mechanics (0.19, #266): what it costs to push a price.
//!
//! - **Square-root law of market impact:** buying (or selling) an amount Q moves the price by
//!   about Y·σ·√(Q/V), where σ is the daily swing and V the value traded in a day. It holds across
//!   markets, sizes and decades (Tóth et al. 2011; Bouchaud, Bonart, Donier & Gould 2018): the
//!   impact grows like the square root of size, not in proportion to it.
//! - **Amihud illiquidity:** the average size of a day's move per rupee traded (Amihud 2002).
//! - **Corwin-Schultz spread:** the bid-ask spread estimated from daily highs and lows (Corwin &
//!   Schultz 2012), an independent check on Amihud's ranking of shares.

/// Y in the square-root law. Measured "of order one" across markets (Tóth et al. 2011; Bouchaud
/// et al. 2018, ch. 12: about 0.5 to 1); the top of that range, so the cost is not understated.
pub const IMPACT_Y: f64 = 1.0;

/// How far buying `amount` moves the price, as a share of it: Y·σ·√(amount / daily value).
pub fn impact(amount: f64, daily_value: f64, sigma_daily: f64) -> Option<f64> {
    (amount >= 0.0 && daily_value > 0.0 && sigma_daily >= 0.0)
        .then(|| IMPACT_Y * sigma_daily * (amount / daily_value).sqrt())
}

/// Mean of |r| ÷ value traded, per ₹1 crore traded, over days with trading.
pub fn amihud(returns: &[f64], values: &[f64]) -> Option<f64> {
    let x: Vec<f64> = returns
        .iter()
        .zip(values)
        .filter(|(_, v)| **v > 0.0)
        .map(|(r, v)| r.abs() / v * 1e7)
        .collect();
    (!x.is_empty()).then(|| x.iter().sum::<f64>() / x.len() as f64)
}

/// Corwin-Schultz (2012) spread from consecutive days' highs and lows, averaged with negative
/// two-day estimates set to zero, as the paper does.
pub fn corwin_schultz(high: &[f64], low: &[f64]) -> Option<f64> {
    let k = 3.0 - 2.0 * 2f64.sqrt();
    let est: Vec<f64> = (1..high.len().min(low.len()))
        .filter(|&t| low[t - 1] > 0.0 && low[t] > 0.0)
        .map(|t| {
            let beta = (high[t - 1] / low[t - 1]).ln().powi(2) + (high[t] / low[t]).ln().powi(2);
            let gamma = (high[t - 1].max(high[t]) / low[t - 1].min(low[t]))
                .ln()
                .powi(2);
            let alpha = ((2.0 * beta).sqrt() - beta.sqrt()) / k - (gamma / k).sqrt();
            (2.0 * (alpha.exp() - 1.0) / (1.0 + alpha.exp())).max(0.0)
        })
        .collect();
    (!est.is_empty()).then(|| est.iter().sum::<f64>() / est.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impact_grows_like_the_square_root_of_size() {
        // A 2% daily swing, ₹100 crore a day: ₹1 crore moves it 2% × √(1/100) = 0.2%.
        let one = impact(1e7, 1e9, 0.02).unwrap();
        assert!((one - 0.002).abs() < 1e-12);
        // A hundred times the size moves it ten times as far.
        assert!((impact(1e9, 1e9, 0.02).unwrap() / one - 10.0).abs() < 1e-9);
        assert_eq!(impact(1.0, 0.0, 0.02), None);
    }

    #[test]
    fn amihud_and_the_spread_by_hand() {
        // |1%| on ₹1 crore and |2%| on ₹2 crore: both 1% per crore.
        assert!((amihud(&[0.01, -0.02], &[1e7, 2e7]).unwrap() - 0.01).abs() < 1e-12);
        // A day with no trading is left out.
        assert!((amihud(&[0.01, 0.5], &[1e7, 0.0]).unwrap() - 0.01).abs() < 1e-12);
        // Flat prices have no spread; a constant high/low band shows one.
        assert_eq!(corwin_schultz(&[10.0, 10.0], &[10.0, 10.0]), Some(0.0));
        let s = corwin_schultz(&[10.1; 30], &[9.9; 30]).unwrap();
        assert!(s > 0.0 && s < 0.03, "{s}");
    }
}
