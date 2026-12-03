//! A company's quality from its statements (#87): returns on capital, margins, debt and owner
//! earnings, year by year. Pure: the statement lines come in (Yahoo's names, as
//! `gm_integrations::yahoo::FUNDAMENTAL_FIELDS`), the ratios go out. Definitions and sources are
//! in docs/METHODOLOGY.md ("A company's figures").
use std::collections::BTreeMap;

use serde::Serialize;

/// One period's statement lines, by Yahoo's name (TotalRevenue, NetIncome, …).
pub type Lines = BTreeMap<String, f64>;

/// Each ratio is None when a line it needs is missing or its denominator isn't positive.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Quality {
    /// Net income over the average of opening and closing shareholders' equity.
    pub roe: Option<f64>,
    /// EBIT after tax (at the year's own tax rate) over the average invested capital
    /// (total debt + equity − cash).
    pub roic: Option<f64>,
    pub gross_margin: Option<f64>,
    pub operating_margin: Option<f64>,
    pub net_margin: Option<f64>,
    /// Total debt over shareholders' equity.
    pub debt_to_equity: Option<f64>,
    /// EBIT over interest expense: how many times profit covers the interest.
    pub interest_cover: Option<f64>,
    /// Buffett (1986): net income + depreciation and amortisation − capital spending, in the
    /// company's currency. All capital spending is taken off, not just upkeep, so it errs low.
    pub owner_earnings: Option<f64>,
    /// Operating cash flow over net income: is the profit arriving as cash?
    pub cash_conversion: Option<f64>,
}

/// The ratios for `cur`, averaging balance-sheet lines with `prev` (the year before) when given.
pub fn quality(prev: Option<&Lines>, cur: &Lines) -> Quality {
    let get = |l: &Lines, k: &str| l.get(k).copied().filter(|v| v.is_finite());
    let c = |k: &str| get(cur, k);
    // Average of opening and closing, or the closing figure alone in the first year.
    let avg = |f: &dyn Fn(&Lines) -> Option<f64>| {
        let now = f(cur)?;
        Some(prev.and_then(f).map_or(now, |p| (p + now) / 2.0))
    };
    let ratio = |n: Option<f64>, d: Option<f64>| match (n, d) {
        (Some(n), Some(d)) if d > 0.0 => Some(n / d),
        _ => None,
    };
    let equity = |l: &Lines| get(l, "StockholdersEquity");
    let invested = |l: &Lines| {
        Some(
            get(l, "TotalDebt").unwrap_or(0.0) + get(l, "StockholdersEquity")?
                - get(l, "CashAndCashEquivalents").unwrap_or(0.0),
        )
    };
    let tax_rate = ratio(c("TaxProvision"), c("PretaxIncome")).map(|t| t.clamp(0.0, 1.0));
    let revenue = c("TotalRevenue");
    Quality {
        roe: ratio(c("NetIncome"), avg(&equity)),
        roic: ratio(
            c("EBIT").zip(tax_rate).map(|(e, t)| e * (1.0 - t)),
            avg(&invested),
        ),
        gross_margin: ratio(c("GrossProfit"), revenue),
        operating_margin: ratio(c("OperatingIncome"), revenue),
        net_margin: ratio(c("NetIncome"), revenue),
        debt_to_equity: ratio(c("TotalDebt"), c("StockholdersEquity")),
        interest_cover: ratio(c("EBIT"), c("InterestExpense").map(f64::abs)),
        owner_earnings: c("NetIncome")
            .zip(c("DepreciationAndAmortization"))
            .zip(c("CapitalExpenditure"))
            // Yahoo reports capital spending as a negative cash flow.
            .map(|((n, d), x)| n + d - x.abs()),
        cash_conversion: ratio(c("OperatingCashFlow"), c("NetIncome")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(pairs: &[(&str, f64)]) -> Lines {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    /// RELIANCE.NS, years to March 2025 and 2026 as Yahoo reported them (₹ billion), worked
    /// by hand.
    #[test]
    fn reliances_year_to_march_2026_by_hand() {
        let fy25 = lines(&[
            ("StockholdersEquity", 8432.0),
            ("TotalDebt", 3695.75),
            ("CashAndCashEquivalents", 1006.45),
        ]);
        let fy26 = lines(&[
            ("NetIncome", 807.75),
            ("StockholdersEquity", 9040.3),
            ("TotalDebt", 3980.0),
            ("CashAndCashEquivalents", 1373.27),
            ("EBIT", 1472.18),
            ("TaxProvision", 275.52),
            ("PretaxIncome", 1231.62),
            ("InterestExpense", 240.56),
            ("DepreciationAndAmortization", 576.88),
            ("CapitalExpenditure", -1229.16),
            ("TotalRevenue", 10572.19),
        ]);
        let q = quality(Some(&fy25), &fy26);
        let near = |x: Option<f64>, want: f64| (x.unwrap() - want).abs() < 1e-4;
        // 807.75 / ((8432 + 9040.3) / 2)
        assert!(near(q.roe, 0.092_460), "{:?}", q.roe);
        // 1472.18 × (1 − 275.52/1231.62) / ((11121.30 + 11647.03) / 2)
        assert!(near(q.roic, 0.100_389), "{:?}", q.roic);
        assert!(near(q.interest_cover, 6.119_828), "{:?}", q.interest_cover);
        assert!(near(q.debt_to_equity, 0.440_251), "{:?}", q.debt_to_equity);
        assert!(near(q.owner_earnings, 155.47), "{:?}", q.owner_earnings);
        assert!(near(q.net_margin, 807.75 / 10572.19));
        // Lines Yahoo didn't send give no ratio, never a zero.
        assert_eq!((q.gross_margin, q.cash_conversion), (None, None));
    }

    #[test]
    fn the_first_year_uses_its_closing_balance_and_bad_denominators_give_nothing() {
        let y = lines(&[("NetIncome", 10.0), ("StockholdersEquity", 100.0)]);
        assert_eq!(quality(None, &y).roe, Some(0.1));
        let losing = lines(&[("NetIncome", 10.0), ("StockholdersEquity", -5.0)]);
        assert_eq!(
            quality(None, &losing).roe,
            None,
            "negative equity has no meaningful ROE"
        );
    }
}
