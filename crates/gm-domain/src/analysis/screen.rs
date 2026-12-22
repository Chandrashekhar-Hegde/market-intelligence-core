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
/// A "bad day" (the worst 5% of days) is quoted only from this many daily returns: five in the
/// tail. Below it a recent listing's few days gave nonsense, even a negative cost (0.37 #375 fix,
/// docs/FAILURES.md 2e).
pub const BAD_DAY_MIN_RETURNS: usize = 100;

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
    /// Over the last 1, 3, 5 and 21 sessions (the latest day, 3 days, a week, a month).
    #[serde(default)]
    pub return_1d: f64,
    #[serde(default)]
    pub return_3d: f64,
    #[serde(default)]
    pub return_1w: f64,
    #[serde(default)]
    pub return_1m: f64,
    pub worst_fall_1y: f64,
    /// Against the highest point of the last 2 years (500 sessions): −0.3 is 30% under it (0.29).
    #[serde(default)]
    pub from_high_2y: Option<f64>,
    pub last_close: f64,
    /// 12-1 month momentum: the return over the past year, skipping the last month. None under
    /// 271 trading days.
    pub momentum_12_1: Option<f64>,
    pub verdict: Verdict,
    pub reasons: Vec<String>,
    /// Buy now, Wait or Avoid (0.20), filled in where the closes are at hand (NSE's store).
    #[serde(default)]
    pub lean: Option<super::lean::Action>,
}

/// The whole-exchange research (scripts/research/universe_study.py, 2018–Nov 2026, 106 months,
/// delisted stocks included): the 30 liquid stocks with the strongest 12-1 month momentum beat
/// buying every eligible stock equally by 0.67% a month after costs (t 2.1), ahead in every
/// year; allowing for the four ideas tried, the chance it is real is 63 in 100, below the 80 a
/// call needs. So it is shown as a lean, with these numbers.
pub const MOMENTUM_EVIDENCE: &str = "Across the whole NSE (2018–2026, delisted stocks included, after costs), the 30 liquid stocks that rose most over the past year (skipping the last month) beat buying every stock equally by 0.67% a month, and were ahead in every year. Allowing for the four ideas tried, the chance this is real is 63%, below the 80% a call needs: a lean, not a call. Holding 30 stocks needs at least about ₹1.5 lakh for the per-stock charges to stay small, and it is rebalanced monthly.";
/// How many top-momentum stocks the lean lists (as tested).
pub const MOMENTUM_TOP: usize = 30;

/// An exchange-traded fund, from NSE's naming: the symbol (BEES, ETF, IETF) or, when known,
/// the name. Many symbols carry no marker (PVTBANKADD is "DSPAMC - DSPPVBKETF", MOSILVER is
/// "MOTILALAMC - MOSILVER", MIDCAPBETA is "UTIAMC-MIDCAPBETA"), but NSE names a fund
/// "<fund house> - <scheme>", with or without the spaces.
pub fn is_etf(symbol: &str, name: Option<&str>) -> bool {
    let s = symbol.to_ascii_uppercase();
    let n = name.unwrap_or_default().to_ascii_uppercase();
    let tight = n.replace(' ', "");
    s.ends_with("BEES")
        || s.contains("ETF")
        || n.contains("ETF")
        || n.contains(" - ")
        || tight.contains("AMC-")
        // Tata's funds: "TATAAML-TATSILV" (Tata Asset Management Limited).
        || tight.contains("AML-")
        || tight.contains("MF-")
}

fn crore(v: f64) -> String {
    if v >= 1e7 {
        format!("₹{:.1} crore", v / 1e7)
    } else {
        format!("₹{:.1} lakh", v / 1e5)
    }
}

/// Screens one listing from its daily log returns (oldest first), daily traded values and last
/// close. Uses the last year for value, volatility, return and worst fall.
pub fn screen(symbol: &str, returns: &[f64], values: &[f64], last_close: f64) -> Screened {
    screen_with(symbol, returns, Some(values), last_close)
}

/// A currency pair or a futures contract: the same history and swing rules, but no traded-value
/// rule (currency pairs report no volume, and a front-month future trades in size every day),
/// and the reasons end with how a resident of India can hold it.
pub fn screen_market(
    symbol: &str,
    returns: &[f64],
    last_close: f64,
    route: Option<&str>,
) -> Screened {
    let mut s = screen_with(symbol, returns, None, last_close);
    s.etf = false;
    if let Some(r) = route {
        s.reasons.push(r.to_string());
    }
    s
}

fn screen_with(symbol: &str, returns: &[f64], values: Option<&[f64]>, last_close: f64) -> Screened {
    let year = &returns[returns.len().saturating_sub(250)..];
    let values = values.unwrap_or(&[]);
    let liquidity = !values.is_empty();
    let mut v_year: Vec<f64> = values[values.len().saturating_sub(250)..].to_vec();
    v_year.sort_by(f64::total_cmp);
    let median_value = if v_year.is_empty() {
        0.0
    } else {
        v_year[v_year.len() / 2]
    };
    let vol_annual = numeric::variance(year).sqrt() * crate::asset::sessions_a_year(symbol).sqrt();
    // A bad day, the worst 5% of days: the share's own 5th-percentile day over the year, not a
    // normal 1.645σ (0.37, #375: fat tails make the normal figure too small).
    // The share's own 5th-percentile day, a loss as a positive share; None when there are too
    // few days to say, or when even the worst 5% of days weren't losses.
    let bad_day = (year.len() >= BAD_DAY_MIN_RETURNS)
        .then(|| -numeric::quantile_sorted(&numeric::sorted(year), 0.05).exp_m1())
        .filter(|b| *b > 0.0);
    let return_1y = year.iter().sum::<f64>().exp_m1();
    let last = |k: usize| {
        returns[returns.len().saturating_sub(k)..]
            .iter()
            .sum::<f64>()
            .exp_m1()
    };
    let (mut peak, mut level, mut worst) = (0.0f64, 0.0f64, 0.0f64);
    for r in year {
        level += r;
        peak = peak.max(level);
        worst = worst.min(level - peak);
    }
    let mut reasons = Vec::new();
    if liquidity && median_value < MIN_TRADED_VALUE {
        reasons.push(format!(
            "Hard to sell at a fair price: only {} traded on a typical day.",
            crore(median_value)
        ));
    }
    if returns.len() < MIN_DAYS {
        reasons.push(format!(
            "Only {} trading days of history: too little to judge its swings.",
            returns.len()
        ));
    }
    if vol_annual > MAX_VOL {
        reasons.push(match bad_day {
            Some(b) => format!(
                "Very jumpy: {:.0}% a year, so a bad day (the worst 5% of days) typically costs about {:.0}% of what you hold.",
                vol_annual * 100.0,
                b * 100.0
            ),
            None => format!(
                "Very jumpy: {:.0}% a year, from too few days to say what a bad day costs.",
                vol_annual * 100.0
            ),
        });
    }
    let verdict = if reasons.is_empty() {
        reasons.push(if liquidity {
            format!(
                "Liquid ({} a day), {} years of history, {:.0}% swings a year.",
                crore(median_value),
                returns.len() / 250,
                vol_annual * 100.0
            )
        } else {
            format!(
                "{} years of history, {:.0}% swings a year.",
                returns.len() / 250,
                vol_annual * 100.0
            )
        });
        Verdict::Consider
    } else {
        Verdict::Avoid
    };
    let momentum_12_1 = (returns.len() >= 271)
        .then(|| {
            let n = returns.len();
            returns[n - 271..n - 21].iter().sum::<f64>().exp_m1()
        })
        .filter(|x| x.is_finite());
    // The fall from the 2-year high, walked on log returns (500 sessions; None under a year).
    let from_high_2y = (returns.len() >= 250)
        .then(|| {
            let (mut level, mut high) = (0.0f64, 0.0f64);
            for r in &returns[returns.len().saturating_sub(500)..] {
                level += r;
                high = high.max(level);
            }
            (level - high).exp_m1()
        })
        .filter(|x| x.is_finite());
    Screened {
        momentum_12_1,
        from_high_2y,
        symbol: symbol.to_string(),
        etf: is_etf(symbol, None),
        n_days: returns.len(),
        median_value,
        vol_annual,
        return_1y,
        return_1d: last(1),
        return_3d: last(3),
        return_1w: last(5),
        return_1m: last(21),
        worst_fall_1y: worst.exp_m1(),
        last_close,
        verdict,
        reasons,
        lean: None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_currency_with_no_volume_is_judged_on_history_and_swings_only() {
        // Five years of quiet daily moves and no traded value at all.
        let returns: Vec<f64> = (0..1250)
            .map(|i| if i % 2 == 0 { 0.003 } else { -0.003 })
            .collect();
        let s = screen_market(
            "INR=X",
            &returns,
            92.9,
            Some("Tradable in India: USD/INR futures."),
        );
        assert_eq!(s.verdict, Verdict::Consider, "{:?}", s.reasons);
        assert!(
            s.reasons[0].starts_with("5 years of history"),
            "{:?}",
            s.reasons
        );
        assert_eq!(s.reasons[1], "Tradable in India: USD/INR futures.");
        assert!(s.reasons.iter().all(|r| !r.contains("Hard to sell")));
        // The same series screened as a share is avoided for having no trading.
        assert_eq!(
            screen("X", &returns, &vec![0.0; 1251], 1.0).verdict,
            Verdict::Avoid
        );
    }

    use super::*;

    #[test]
    fn short_period_returns_compound_the_latest_sessions() {
        // 30 sessions: +1% each day except the last, which is −2%.
        let mut r = vec![0.01f64.ln_1p(); 29];
        r.push((-0.02f64).ln_1p());
        let s = screen("X", &r, &vec![1e8; 30], 100.0);
        assert!((s.return_1d - -0.02).abs() < 1e-12);
        assert!((s.return_3d - (1.01f64.powi(2) * 0.98 - 1.0)).abs() < 1e-12);
        assert!((s.return_1w - (1.01f64.powi(4) * 0.98 - 1.0)).abs() < 1e-12);
        assert!((s.return_1m - (1.01f64.powi(20) * 0.98 - 1.0)).abs() < 1e-12);
    }

    #[test]
    fn illiquid_new_or_wild_listings_are_avoided_with_their_reason() {
        let calm: Vec<f64> = (0..600)
            .map(|i| if i % 2 == 0 { 0.01 } else { -0.009 })
            .collect();
        let liquid = vec![5e7; 600];
        let ok = screen("GOODCO", &calm, &liquid, 100.0);
        assert_eq!(ok.verdict, Verdict::Consider, "{ok:?}");
        let thin = screen("THINCO", &calm, &vec![2e6; 600], 100.0);
        assert_eq!(thin.verdict, Verdict::Avoid);
        assert!(thin.reasons[0].contains("₹20.0 lakh"), "{:?}", thin.reasons);
        let new = screen("NEWCO", &calm[..300], &liquid[..300], 100.0);
        assert!(new.reasons.iter().any(|r| r.contains("300 trading days")));
        let wild: Vec<f64> = (0..600)
            .map(|i| if i % 2 == 0 { 0.06 } else { -0.058 })
            .collect();
        // 0.37: a recent listing's few days, mostly up (PRISMOYO on production, 22 Dec 2026:
        // "costs about -3%"), give no bad-day figure; a long history gives its own 5th-percentile day.
        let new_listing: Vec<f64> = (0..12).map(|i| if i == 0 { 0.5 } else { 0.03 }).collect();
        let n = screen("NEWCO", &new_listing, &[1e8; 13], 100.0);
        let jumpy = n
            .reasons
            .iter()
            .find(|r| r.starts_with("Very jumpy"))
            .unwrap();
        assert!(
            jumpy.ends_with("from too few days to say what a bad day costs."),
            "{jumpy}"
        );
        assert!(!jumpy.contains('-'), "{jumpy}");
        let w = screen("WILDCO", &wild, &liquid, 100.0);
        assert!(
            w.reasons.iter().any(|r| r.starts_with("Very jumpy")),
            "{w:?}"
        );
        // MAFANG (Mirae FANG+ ETF) has no ETF marker in its symbol: a known miss of the naming rule.
        assert!(is_etf("NIFTYBEES", None) && !is_etf("MAFANG", None) && is_etf("SETFNIF50", None));
        assert!(is_etf("PVTBANKADD", Some("DSPAMC - DSPPVBKETF")));
        assert!(is_etf("MOSILVER", Some("MOTILALAMC - MOSILVER")));
        assert!(
            is_etf("TATSILV", Some("TATAAML-TATSILV"))
                && !is_etf("IDEA", Some("VODAFONE IDEA LIMITED"))
        );
        assert!(is_etf("MIDCAPBETA", Some("UTIAMC-MIDCAPBETA")));
        assert!(is_etf("LIQUIDSHRI", Some("SHRIRAM - LIQUIDSHRI")));
        assert!(!is_etf("BAJAJ-AUTO", Some("BAJAJ AUTO LIMITED")));
        // The fund house itself is a company.
        assert!(!is_etf("ABSLAMC", Some("ADIT BIRL SUN LIF AMC LTD")));
    }
}
