//! The time-bound planner: "I have ₹X for N days and can stand to lose at most ₹L; how should I
//! hold it?" Each option (a cash-like fund, one ETF, a spread of holdings) is simulated over the
//! period by block-bootstrapping the holdings' joint daily returns (keeping how they move
//! together and their fat tails), bought in whole units, with Indian costs per holding. The pick
//! is the option with the best typical result after costs whose average loss in the worst 5 of
//! 100 futures (CVaR, Rockafellar & Uryasev 2000) stays within the limit.

use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;
use rand_distr::{Distribution, StandardUniform};
use serde::{Deserialize, Serialize};

use super::{plain::DP_CHARGE, signals::ROUND_TRIP_COST};

/// Futures simulated per option.
pub const PATHS: usize = 10_000;
/// Bootstrap block length in days: keeps a week of day-to-day dependence (Politis & Romano 1994
/// stationary blocks; a week is the usual choice for daily equity returns).
pub const BLOCK: usize = 5;
/// Trading days in a year, for a cash-like fund's daily accrual.
const DAYS_A_YEAR: f64 = 250.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holding {
    pub symbol: String,
    pub name: String,
    /// ₹ per unit (share, ETF unit or fund unit).
    pub price: f64,
    /// For a cash-like fund (overnight, liquid): its yearly yield; no market risk, no charges.
    pub cash_yield: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionSpec {
    pub name: String,
    /// Indices into the holdings, with target weights summing to 1.
    pub weights: Vec<(usize, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bought {
    pub symbol: String,
    pub name: String,
    pub units: f64,
    pub amount: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub name: String,
    pub bought: Vec<Bought>,
    pub cash_left: f64,
    pub costs: f64,
    /// After costs, in ₹: the typical result, the 9-in-10 range, the average of the worst 5 in 100.
    pub median: f64,
    pub low: f64,
    pub high: f64,
    pub worst_5_avg: f64,
    pub profit_chance: f64,
    /// Every percentile (0..=100) of the result, for the mountain.
    pub percentiles: Vec<f64>,
    pub within_limit: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub amount: f64,
    pub days: usize,
    pub max_loss: f64,
    pub options: Vec<Outcome>,
    /// Index of the pick in `options`.
    pub pick: usize,
    pub why: String,
    /// The simulation's own 95% margin of error on any chance shown, as a share.
    pub chance_error: f64,
}

/// Whole units per holding for the target weights; stock and ETF units are whole, fund units
/// may be fractional (funds sell units to 3 decimals).
fn buy(holdings: &[Holding], spec: &OptionSpec, amount: f64) -> (Vec<(usize, f64)>, f64) {
    let mut out = Vec::new();
    let mut spent = 0.0;
    for &(i, w) in &spec.weights {
        let h = &holdings[i];
        let units = if h.cash_yield.is_some() {
            (w * amount / h.price * 1000.0).floor() / 1000.0
        } else {
            (w * amount / h.price).floor()
        };
        if units > 0.0 {
            spent += units * h.price;
            out.push((i, units));
        }
    }
    (out, amount - spent)
}

/// Simulates `spec` over `days` from `returns[i]` (aligned daily log returns of holding i; empty
/// for cash-like funds), and reports its results after costs.
pub fn simulate(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    spec: &OptionSpec,
    amount: f64,
    days: usize,
    max_loss: f64,
    seed: u64,
) -> Outcome {
    let (units, cash_left) = buy(holdings, spec, amount);
    let traded: Vec<&(usize, f64)> = units
        .iter()
        .filter(|(i, _)| holdings[*i].cash_yield.is_none())
        .collect();
    let invested_traded: f64 = traded.iter().map(|(i, u)| u * holdings[*i].price).sum();
    let costs = invested_traded * ROUND_TRIP_COST + DP_CHARGE * traded.len() as f64;
    let n = returns
        .iter()
        .map(Vec::len)
        .filter(|l| *l > 0)
        .min()
        .unwrap_or(0);
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let mut results: Vec<f64> = (0..PATHS)
        .map(|_| {
            // One joint path: the same days for every holding (blocks of BLOCK days).
            let mut path_days = Vec::with_capacity(days);
            while path_days.len() < days && n > 0 {
                let u: f64 = StandardUniform.sample(&mut rng);
                let start = ((u * n as f64) as usize).min(n - 1);
                for k in 0..BLOCK {
                    if path_days.len() == days {
                        break;
                    }
                    path_days.push((start + k) % n);
                }
            }
            let mut value = cash_left;
            for (i, u) in &units {
                let h = &holdings[*i];
                let growth = match h.cash_yield {
                    Some(y) => (1.0 + y).powf(days as f64 / DAYS_A_YEAR),
                    None => path_days.iter().map(|&d| returns[*i][d]).sum::<f64>().exp(),
                };
                value += u * h.price * growth;
            }
            value - amount - costs
        })
        .collect();
    results.sort_by(f64::total_cmp);
    let q = |p: f64| results[((p * (PATHS - 1) as f64).round() as usize).min(PATHS - 1)];
    let tail = PATHS / 20;
    let worst_5_avg = results[..tail.max(1)].iter().sum::<f64>() / tail.max(1) as f64;
    Outcome {
        name: spec.name.clone(),
        bought: units
            .iter()
            .map(|(i, u)| Bought {
                symbol: holdings[*i].symbol.clone(),
                name: holdings[*i].name.clone(),
                units: *u,
                amount: u * holdings[*i].price,
            })
            .collect(),
        cash_left,
        costs,
        median: q(0.5),
        low: q(0.05),
        high: q(0.95),
        worst_5_avg,
        profit_chance: results.iter().filter(|r| **r > 0.0).count() as f64 / PATHS as f64,
        percentiles: (0..=100).map(|p| q(p as f64 / 100.0)).collect(),
        within_limit: worst_5_avg >= -max_loss,
    }
}

/// All options, and the pick: the best typical result among those within the loss limit (the
/// cash-like option, first in `specs` by convention, if none is).
pub fn plan(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    specs: &[OptionSpec],
    amount: f64,
    days: usize,
    max_loss: f64,
    seed: u64,
) -> Plan {
    let options: Vec<Outcome> = specs
        .iter()
        .map(|s| simulate(holdings, returns, s, amount, days, max_loss, seed))
        .collect();
    let pick = (0..options.len())
        .filter(|&i| options[i].within_limit)
        .max_by(|&a, &b| {
            options[a].median.total_cmp(&options[b].median).then(
                options[a]
                    .profit_chance
                    .total_cmp(&options[b].profit_chance),
            )
        })
        .unwrap_or(0);
    let p = &options[pick];
    let rs = |v: f64| format!("{}₹{:.0}", if v < 0.0 { "−" } else { "+" }, v.abs());
    let why = format!(
        "{} gave the best typical result after costs ({}, profit in {} of 100 futures) among the choices whose worst 5 in 100 averaged a loss within ₹{:.0}.",
        p.name,
        rs(p.median),
        (p.profit_chance * 100.0).round(),
        max_loss
    );
    Plan {
        amount,
        days,
        max_loss,
        options,
        pick,
        why,
        chance_error: super::montecarlo::chance_error(PATHS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock(seed: u64, drift: f64, vol: f64, n: usize) -> Vec<f64> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        (0..n)
            .map(|_| {
                let z: f64 = rand_distr::StandardNormal.sample(&mut rng);
                drift + vol * z
            })
            .collect()
    }

    fn setup() -> (Vec<Holding>, Vec<Vec<f64>>, Vec<OptionSpec>) {
        let holdings = vec![
            Holding {
                symbol: "CASH".into(),
                name: "Overnight fund".into(),
                price: 1300.0,
                cash_yield: Some(0.065),
            },
            Holding {
                symbol: "NIFTYBEES".into(),
                name: "NIFTY ETF".into(),
                price: 280.0,
                cash_yield: None,
            },
            Holding {
                symbol: "AAA".into(),
                name: "A".into(),
                price: 900.0,
                cash_yield: None,
            },
            Holding {
                symbol: "BBB".into(),
                name: "B".into(),
                price: 450.0,
                cash_yield: None,
            },
        ];
        // Equity growth of about 11% a year, 16% swings for the index, 30% for the stocks.
        let returns = vec![
            Vec::new(),
            stock(1, 0.0004, 0.01, 2500),
            stock(2, 0.0004, 0.019, 2500),
            stock(3, 0.0004, 0.019, 2500),
        ];
        let specs = vec![
            OptionSpec {
                name: "Overnight fund".into(),
                weights: vec![(0, 1.0)],
            },
            OptionSpec {
                name: "NIFTY ETF".into(),
                weights: vec![(1, 1.0)],
            },
            OptionSpec {
                name: "Two stocks".into(),
                weights: vec![(2, 0.5), (3, 0.5)],
            },
        ];
        (holdings, returns, specs)
    }

    #[test]
    fn for_three_days_cash_wins_and_for_three_years_the_index_does() {
        let (h, r, s) = setup();
        let short = plan(&h, &r, &s, 10_000.0, 3, 1_000.0, 7);
        assert_eq!(
            short.options[short.pick].name, "Overnight fund",
            "{:?}",
            short.why
        );
        assert!(short.options[0].profit_chance > 0.99 && short.options[0].median > 0.0);
        // Two stocks pay the DP charge twice.
        assert!((short.options[2].costs - short.options[1].costs - DP_CHARGE).abs() < 30.0);
        let long = plan(&h, &r, &s, 10_000.0, 750, 5_000.0, 7);
        assert_ne!(
            long.options[long.pick].name, "Overnight fund",
            "{:?}",
            long.why
        );
        // A tight loss limit rules the jumpy options out.
        let tight = plan(&h, &r, &s, 10_000.0, 750, 100.0, 7);
        assert_eq!(tight.options[tight.pick].name, "Overnight fund");
        for o in &long.options {
            assert!(
                o.cash_left >= 0.0
                    && o.bought.iter().map(|b| b.amount).sum::<f64>() <= 10_000.0 + 1e-6
            );
            assert!(o.low <= o.median && o.median <= o.high && o.percentiles.len() == 101);
        }
    }
}
