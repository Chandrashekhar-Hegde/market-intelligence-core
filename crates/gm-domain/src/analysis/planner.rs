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
    /// With a profit goal: the share of futures that end at or above it, after costs.
    #[serde(default)]
    pub goal_chance: Option<f64>,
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
#[allow(clippy::too_many_arguments)]
pub fn simulate(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    spec: &OptionSpec,
    amount: f64,
    days: usize,
    max_loss: f64,
    goal: Option<f64>,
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
        goal_chance: goal
            .map(|g| results.iter().filter(|r| **r >= g).count() as f64 / PATHS as f64),
    }
}

/// What a choice actually made over the period, after the same costs as `simulate`: bought in
/// whole units at today's prices, each holding grown by `growth[i]` (its realised price ratio
/// over the period; a cash-like fund's realised value ratio), less the round-trip cost and the
/// DP charge per traded holding. Used to score the planner on dates it never saw (#163).
pub fn realise(holdings: &[Holding], spec: &OptionSpec, amount: f64, growth: &[f64]) -> f64 {
    let (units, cash_left) = buy(holdings, spec, amount);
    let traded: Vec<&(usize, f64)> = units
        .iter()
        .filter(|(i, _)| holdings[*i].cash_yield.is_none())
        .collect();
    let invested_traded: f64 = traded.iter().map(|(i, u)| u * holdings[*i].price).sum();
    let costs = invested_traded * ROUND_TRIP_COST + DP_CHARGE * traded.len() as f64;
    let value: f64 = units
        .iter()
        .map(|(i, u)| u * holdings[*i].price * growth[*i])
        .sum();
    cash_left + value - amount - costs
}

/// A profit goal reached in fewer futures than this is not realistic for the period.
pub const REALISTIC: f64 = 0.05;

/// All options, and the pick among those within the loss limit (the cash-like option, first in
/// `specs` by convention, if none is): with a profit goal, the one most likely to end at or
/// above it; without one, the best typical result.
#[allow(clippy::too_many_arguments)]
pub fn plan(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    specs: &[OptionSpec],
    amount: f64,
    days: usize,
    max_loss: f64,
    goal: Option<f64>,
    seed: u64,
) -> Plan {
    let options: Vec<Outcome> = specs
        .iter()
        .map(|s| simulate(holdings, returns, s, amount, days, max_loss, goal, seed))
        .collect();
    let chance = |o: &Outcome| o.goal_chance.unwrap_or(0.0);
    let pick = (0..options.len())
        .filter(|&i| options[i].within_limit)
        .max_by(|&a, &b| {
            let (a, b) = (&options[a], &options[b]);
            let by_goal = if goal.is_some() {
                chance(a).total_cmp(&chance(b))
            } else {
                std::cmp::Ordering::Equal
            };
            by_goal
                .then(a.median.total_cmp(&b.median))
                .then(a.profit_chance.total_cmp(&b.profit_chance))
        })
        .unwrap_or(0);
    let p = &options[pick];
    let rs = |v: f64| format!("{}₹{:.0}", if v < 0.0 { "−" } else { "+" }, v.abs());
    let pct = |c: f64| (c * 100.0).round();
    let why = match goal {
        Some(g) if chance(p) < REALISTIC => {
            // What a bigger loss limit would buy: the choice most likely to reach the goal at all.
            let riskier = options
                .iter()
                .filter(|o| !o.within_limit && chance(o) >= REALISTIC)
                .max_by(|a, b| chance(a).total_cmp(&chance(b)));
            format!(
                "No choice whose worst 5% of futures stays within ₹{max_loss:.0} made {} in even 5% of futures over this period, so that goal isn't realistic within your limit.{}",
                rs(g),
                match riskier {
                    Some(o) => format!(
                        " Accepting a bigger loss, {} made it in {}% of futures, but its worst 5% averaged {}.",
                        o.name,
                        pct(chance(o)),
                        rs(o.worst_5_avg)
                    ),
                    None => " No choice reached it in 5% of futures even with a bigger loss: try a smaller goal or a longer period.".into(),
                }
            )
        }
        Some(g) => format!(
            "{} is the most likely to make {} after costs: {}% of its futures ended there or above (typical {}), among the choices whose worst 5% of futures averaged a loss within ₹{max_loss:.0}.",
            p.name,
            rs(g),
            pct(chance(p)),
            rs(p.median),
        ),
        None => format!(
            "{} gave the best typical result after costs ({}, a profit in {}% of its futures) among the choices whose worst 5% of futures averaged a loss within ₹{max_loss:.0}.",
            p.name,
            rs(p.median),
            pct(p.profit_chance),
        ),
    };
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
    fn a_profit_goal_picks_the_choice_most_likely_to_reach_it() {
        let (h, r, s) = setup();
        // ₹200 in a month: the overnight fund can't (it makes about ₹50); an ETF sometimes can.
        let p = plan(&h, &r, &s, 10_000.0, 21, 1_000.0, Some(200.0), 7);
        let picked = &p.options[p.pick];
        assert_ne!(picked.name, "Overnight fund", "{}", p.why);
        let best = p
            .options
            .iter()
            .filter(|o| o.within_limit)
            .map(|o| o.goal_chance.unwrap())
            .fold(0.0, f64::max);
        assert_eq!(picked.goal_chance, Some(best));
        assert!(p.why.contains("most likely to make +₹200"), "{}", p.why);
        // Without a goal the same plan keeps the best typical result and reports no chance.
        let q = plan(&h, &r, &s, 10_000.0, 21, 1_000.0, None, 7);
        assert!(q.options.iter().all(|o| o.goal_chance.is_none()));
    }

    #[test]
    fn an_unreachable_goal_is_called_unrealistic() {
        let (h, r, s) = setup();
        let p = plan(&h, &r, &s, 10_000.0, 1, 200.0, Some(5_000.0), 7);
        assert!(p.why.contains("isn't realistic"), "{}", p.why);
    }

    #[test]
    fn for_three_days_cash_wins_and_for_three_years_the_index_does() {
        let (h, r, s) = setup();
        let short = plan(&h, &r, &s, 10_000.0, 3, 1_000.0, None, 7);
        assert_eq!(
            short.options[short.pick].name, "Overnight fund",
            "{:?}",
            short.why
        );
        assert!(short.options[0].profit_chance > 0.99 && short.options[0].median > 0.0);
        // Two stocks pay the DP charge twice.
        assert!((short.options[2].costs - short.options[1].costs - DP_CHARGE).abs() < 30.0);
        let long = plan(&h, &r, &s, 10_000.0, 750, 5_000.0, None, 7);
        assert_ne!(
            long.options[long.pick].name, "Overnight fund",
            "{:?}",
            long.why
        );
        // A tight loss limit rules the jumpy options out.
        let tight = plan(&h, &r, &s, 10_000.0, 750, 100.0, None, 7);
        assert_eq!(tight.options[tight.pick].name, "Overnight fund");
        for o in &long.options {
            assert!(
                o.cash_left >= 0.0
                    && o.bought.iter().map(|b| b.amount).sum::<f64>() <= 10_000.0 + 1e-6
            );
            assert!(o.low <= o.median && o.median <= o.high && o.percentiles.len() == 101);
        }
    }

    #[test]
    fn a_realised_result_pays_the_same_costs_as_the_simulation() {
        let holdings = vec![
            Holding {
                symbol: "CASH".into(),
                name: "fund".into(),
                price: 10.0,
                cash_yield: Some(0.06),
            },
            Holding {
                symbol: "ETF".into(),
                name: "etf".into(),
                price: 250.0,
                cash_yield: None,
            },
        ];
        let etf = OptionSpec {
            name: "etf".into(),
            weights: vec![(1, 1.0)],
        };
        // ₹10,000 buys 40 units; flat prices lose the round trip and one DP charge.
        let flat = realise(&holdings, &etf, 10_000.0, &[1.0, 1.0]);
        assert!(
            (flat + 10_000.0 * ROUND_TRIP_COST + DP_CHARGE).abs() < 1e-9,
            "{flat}"
        );
        // Up 10%: +₹1,000 less the same costs.
        let up = realise(&holdings, &etf, 10_000.0, &[1.0, 1.1]);
        assert!((up - flat - 1_000.0).abs() < 1e-9);
        // The fund has no trading costs, and fractional units.
        let cash = OptionSpec {
            name: "cash".into(),
            weights: vec![(0, 1.0)],
        };
        assert!((realise(&holdings, &cash, 10_000.0, &[1.005, 1.0]) - 50.0).abs() < 1e-9);
    }
}
