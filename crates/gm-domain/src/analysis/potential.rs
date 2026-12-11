//! Penny shares whose business is turning up (0.29), on NSE and in the US. The rule was written
//! in `docs/CHART-TO-QUANT.md` §15 step 8 before it was tested; `bin/potential --penny` is the
//! test and the server applies the same function to today's prices.

/// Which market's lines apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Market {
    Nse,
    Us,
}

/// Under this price a share counts as a penny share: ₹50 on NSE, the SEC's general $5 line in
/// the US (Rule 3a51-1; exchange-listed shares are exempt from the legal definition, so here it
/// is only the price line).
pub const PENNY_INR: f64 = 50.0;
pub const PENNY_USD: f64 = 5.0;
/// A typical day's traded value at least this (median of 20 sessions): ₹10 lakh, as in the 0.25
/// study; $100,000 in the US.
pub const MIN_TRADED_INR: f64 = 1e6;
pub const MIN_TRADED_USD: f64 = 1e5;
/// The last 4 quarters' sales at least 20% above the 4 before (or the last year's above the one
/// before).
pub const SALES_GROWTH: f64 = 0.20;
/// Debt at most equity.
pub const MAX_DEBT_TO_EQUITY: f64 = 1.0;
/// The 0.25 study's safer filter (fixed on 2016–19, checked on 2020–23): price at least ₹5.20
/// (the US: $1, the exchanges' minimum bid), swings under 62% a year, not 76% or more under the
/// 2-year high.
pub const MIN_PRICE_INR: f64 = 5.2;
pub const MIN_PRICE_USD: f64 = 1.0;
pub const MAX_SWING: f64 = 0.62;
pub const MAX_FALL: f64 = 0.76;

/// A share's price facts at the check.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quote {
    pub price: f64,
    /// A typical day's traded value, in the market's currency.
    pub traded: f64,
    /// Yearly swings (annualised volatility of daily returns).
    pub swing: f64,
    /// Against the 2-year high: −0.30 is 30% under it.
    pub from_high: f64,
}

/// The company's numbers as published by the check's date.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Business {
    pub sales_now: f64,
    pub sales_before: f64,
    /// Profit over the last 4 quarters (or the last year).
    pub profit_now: f64,
    /// Operating cash flow in the latest year.
    pub cash_flow: f64,
    pub equity: f64,
    pub debt: f64,
}

/// A tradeable penny share in this market.
pub fn is_penny(q: &Quote, m: Market) -> bool {
    let (line, traded) = match m {
        Market::Nse => (PENNY_INR, MIN_TRADED_INR),
        Market::Us => (PENNY_USD, MIN_TRADED_USD),
    };
    q.price > 0.0 && q.price < line && q.traded >= traded
}

/// Ok when a penny share passes; otherwise the first reason it doesn't, in plain words.
pub fn check(q: &Quote, b: Option<&Business>, m: Market) -> Result<(), &'static str> {
    if !is_penny(q, m) {
        return Err("not a tradeable penny share");
    }
    let Some(b) = b else {
        return Err("no company statements (a fund, a bank or a new listing)");
    };
    if !(b.sales_before > 0.0 && b.sales_now >= b.sales_before * (1.0 + SALES_GROWTH)) {
        return Err("sales not up 20% on the year before");
    }
    if b.profit_now <= 0.0 {
        return Err("not profitable over the last year");
    }
    if b.equity <= 0.0 {
        return Err("owes more than it owns");
    }
    if b.debt > b.equity * MAX_DEBT_TO_EQUITY {
        return Err("debt above its equity");
    }
    if b.cash_flow <= 0.0 {
        return Err("its business used more cash than it brought in");
    }
    let min_price = match m {
        Market::Nse => MIN_PRICE_INR,
        Market::Us => MIN_PRICE_USD,
    };
    if q.price < min_price {
        return Err("priced under the safer list's floor");
    }
    if q.swing >= MAX_SWING {
        return Err("swings 62% a year or more");
    }
    if q.from_high <= -MAX_FALL {
        return Err("76% or more under its 2-year high");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote() -> Quote {
        Quote {
            price: 20.0,
            traded: 5e6,
            swing: 0.45,
            from_high: -0.3,
        }
    }
    fn business() -> Business {
        Business {
            sales_now: 130.0,
            sales_before: 100.0,
            profit_now: 5.0,
            cash_flow: 3.0,
            equity: 50.0,
            debt: 20.0,
        }
    }

    #[test]
    fn a_growing_profitable_penny_share_passes_and_each_rule_says_why_not() {
        assert_eq!(check(&quote(), Some(&business()), Market::Nse), Ok(()));
        // A turnaround: a loss before is fine, a profit now is what counts.
        assert_eq!(
            check(
                &quote(),
                Some(&Business {
                    profit_now: 1.0,
                    ..business()
                }),
                Market::Nse
            ),
            Ok(())
        );
        let fails = |q: Quote, b: Business| check(&q, Some(&b), Market::Nse).unwrap_err();
        assert_eq!(
            fails(
                Quote {
                    price: 60.0,
                    ..quote()
                },
                business()
            ),
            "not a tradeable penny share"
        );
        assert_eq!(
            fails(
                Quote {
                    traded: 5e5,
                    ..quote()
                },
                business()
            ),
            "not a tradeable penny share"
        );
        assert_eq!(
            fails(
                quote(),
                Business {
                    sales_now: 110.0,
                    ..business()
                }
            ),
            "sales not up 20% on the year before"
        );
        assert_eq!(
            fails(
                quote(),
                Business {
                    profit_now: -1.0,
                    ..business()
                }
            ),
            "not profitable over the last year"
        );
        assert_eq!(
            fails(
                quote(),
                Business {
                    debt: 60.0,
                    ..business()
                }
            ),
            "debt above its equity"
        );
        assert_eq!(
            fails(
                quote(),
                Business {
                    cash_flow: -1.0,
                    ..business()
                }
            ),
            "its business used more cash than it brought in"
        );
        assert_eq!(
            fails(
                Quote {
                    price: 4.0,
                    ..quote()
                },
                business()
            ),
            "priced under the safer list's floor"
        );
        assert_eq!(
            fails(
                Quote {
                    swing: 0.7,
                    ..quote()
                },
                business()
            ),
            "swings 62% a year or more"
        );
        assert_eq!(
            fails(
                Quote {
                    from_high: -0.8,
                    ..quote()
                },
                business()
            ),
            "76% or more under its 2-year high"
        );
        assert!(
            check(&quote(), None, Market::Nse)
                .unwrap_err()
                .starts_with("no company statements")
        );
    }

    #[test]
    fn the_us_has_its_own_lines() {
        let us = Quote {
            price: 3.0,
            traded: 2e5,
            ..quote()
        };
        assert!(is_penny(&us, Market::Us));
        assert!(!is_penny(&Quote { price: 6.0, ..us }, Market::Us));
        assert!(!is_penny(&Quote { traded: 5e4, ..us }, Market::Us));
        assert_eq!(check(&us, Some(&business()), Market::Us), Ok(()));
        assert_eq!(
            check(&Quote { price: 0.8, ..us }, Some(&business()), Market::Us),
            Err("priced under the safer list's floor")
        );
    }
}
