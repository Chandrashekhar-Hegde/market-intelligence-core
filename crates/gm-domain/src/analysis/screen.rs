//! The whole-exchange screen: for every NSE listing, whether it is fit to consider and why, or
//! why to avoid it. With no proven way to pick winners (Phase 0.10–0.12 research), the screen
//! protects money instead: it flags what is costly to trade, too new to judge, or too jumpy, and
//! says which liquid choices are left. Each reason carries its number.

use serde::{Deserialize, Serialize};

use super::numeric;

/// A day's traded value below this (median over the past year) makes a listing costly to get
/// out of: the price moves against you as you sell. ₹1 crore is about 0.1% of a large NIFTY 50
/// stock's daily turnover and the usual liquidity floor in Indian index rules.
pub const MIN_TRADED_VALUE: f64 = 1e7;
/// Fewer trading days than this (about two years) is too little history to judge swings.
pub const MIN_DAYS: usize = 500;
/// Above this yearly volatility a bad day (1 in 20) typically costs more than 6% of the
/// holding: more than three times the NIFTY 50's.
pub const MAX_VOL: f64 = 0.60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Consider,
    Avoid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screened {
    pub symbol: String,
    pub etf: bool,
    pub n_days: usize,
    /// Median daily traded value over the past year, ₹.
    pub median_value: f64,
    pub vol_annual: f64,
    /// Over the past year.
    pub return_1y: f64,
    pub worst_fall_1y: f64,
    pub last_close: f64,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
}

/// An exchange-traded fund, from NSE's naming (BEES, ETF, IETF and the like).
pub fn is_etf(symbol: &str) -> bool {
    let s = symbol.to_ascii_uppercase();
    s.ends_with("BEES") || s.contains("ETF") || s.ends_with("IETF") || s.ends_with("ADD")
}

fn crore(v: f64) -> String {
    if v >= 1e7 { format!("₹{:.1} crore", v / 1e7) } else { format!("₹{:.1} lakh", v / 1e5) }
}

/// Screens one listing from its daily log returns (oldest first), daily traded values and last
/// close. Uses the last year for value, volatility, return and worst fall.
pub fn screen(symbol: &str, returns: &[f64], values: &[f64], last_close: f64) -> Screened {
    let year = &returns[returns.len().saturating_sub(250)..];
    let mut v_year: Vec<f64> = values[values.len().saturating_sub(250)..].to_vec();
    v_year.sort_by(f64::total_cmp);
    let median_value = if v_year.is_empty() { 0.0 } else { v_year[v_year.len() / 2] };
    let vol_annual = numeric::variance(year).sqrt() * 252f64.sqrt();
    let return_1y = year.iter().sum::<f64>().exp_m1();
    let (mut peak, mut level, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    for r in year {
        level += r;
        peak = peak.max(level);
        worst = worst.min(level - peak);
    }
    let mut reasons = Vec::new();
    if median_value < MIN_TRADED_VALUE {
        reasons.push(format!("Hard to sell at a fair price: only {} traded on a typical day.", crore(median_value)));
    }
    if returns.len() < MIN_DAYS {
        reasons.push(format!("Only {} trading days of history: too little to judge its swings.", returns.len()));
    }
    if vol_annual > MAX_VOL {
        reasons.push(format!(
            "Very jumpy: {:.0}% a year, so a bad day (1 in 20) typically costs about {:.0}% of what you hold.",
            vol_annual * 100.0,
            vol_annual / 252f64.sqrt() * 1.645 * 100.0
        ));
    }
    let verdict = if reasons.is_empty() {
        reasons.push(format!(
            "Liquid ({} a day), {} years of history, {:.0}% swings a year.",
            crore(median_value),
            returns.len() / 250,
            vol_annual * 100.0
        ));
        Verdict::Consider
    } else {
        Verdict::Avoid
    };
    Screened {
        symbol: symbol.to_string(),
        etf: is_etf(symbol),
        n_days: returns.len(),
        median_value,
        vol_annual,
        return_1y,
        worst_fall_1y: worst.exp_m1(),
        last_close,
        verdict,
        reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn illiquid_new_or_wild_listings_are_avoided_with_their_reason() {
        let calm: Vec<f64> = (0..600).map(|i| if i % 2 == 0 { 0.01 } else { -0.009 }).collect();
        let liquid = vec![5e7; 600];
        let ok = screen("GOODCO", &calm, &liquid, 100.0);
        assert_eq!(ok.verdict, Verdict::Consider, "{ok:?}");
        let thin = screen("THINCO", &calm, &vec![2e6; 600], 100.0);
        assert_eq!(thin.verdict, Verdict::Avoid);
        assert!(thin.reasons[0].contains("₹20.0 lakh"), "{:?}", thin.reasons);
        let new = screen("NEWCO", &calm[..300], &liquid[..300], 100.0);
        assert!(new.reasons.iter().any(|r| r.contains("300 trading days")));
        let wild: Vec<f64> = (0..600).map(|i| if i % 2 == 0 { 0.06 } else { -0.058 }).collect();
        let w = screen("WILDCO", &wild, &liquid, 100.0);
        assert!(w.reasons.iter().any(|r| r.starts_with("Very jumpy")), "{w:?}");
        assert!(is_etf("NIFTYBEES") && is_etf("MAFANG") == false && is_etf("SETFNIF50"));
    }
}
