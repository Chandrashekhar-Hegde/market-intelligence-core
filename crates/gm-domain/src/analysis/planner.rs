//! The time-bound planner: "I have ₹X for N days and can stand to lose at most ₹L; how should I
//! hold it?" Each option (a cash-like fund, one ETF, a spread of holdings) is simulated over the
//! period by block-bootstrapping the holdings' joint daily returns (keeping how they move
//! together and their fat tails), bought in whole units, with Indian costs per holding. The pick
//! is the option with the best typical result after costs whose average loss in the worst 5% of
//! futures (CVaR, Rockafellar & Uryasev 2000) stays within the limit.
//!
//! An option that breaks the limit when simply held is tried again with a stop-loss: each traded
//! holding is sold at the first day's close at or below `1 − stop` of its buy price (a gap past
//! the stop is taken in full), the money then waits in cash. The stop is the widest that keeps the
//! worst 5% within the limit, found by bisection. A stop adds no edge (optional stopping: a
//! stopping rule can't make a driftless price pay); it caps the loss the person said they can
//! stand, which is what turns most choices from "too risky" into an order they can place.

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
/// The tightest stop tried: about a third of a quiet NIFTY day's move (0.8% a day over 2024-26,
/// the app's own analysis); tighter only sells on the day's noise.
pub const STOP_MIN: f64 = 0.003;
/// The widest stop tried: half the price. Wider is no stop.
pub const STOP_MAX: f64 = 0.5;
/// Bisection steps: 8 halvings of the 0.3-50% range pin the stop to within 0.2 points. Each runs
/// all `PATHS` futures, so the stop found is the one whose answer is shown.
pub const STOP_STEPS: usize = 8;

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
    /// How far buying this amount moves its price, as a share (square-root law, 0.19); set by
    /// the server from the holding's own swing and daily traded value.
    #[serde(default)]
    pub impact: Option<f64>,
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
    /// The stop-loss this choice needs to stay within the limit, as a fall from each holding's
    /// buy price (0.042 = sell if it closes 4.2% below); None when holding to the end is within it.
    #[serde(default)]
    pub stop: Option<f64>,
    /// With a stop: the share of futures in which it sold something before the end.
    #[serde(default)]
    pub stopped_chance: Option<f64>,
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
/// for cash-like funds), and reports its results after costs. Held to the end when that keeps
/// the worst 5% within `max_loss`; otherwise with the widest stop-loss that does, if one does.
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
    let run = |stop: Option<f64>| {
        run(
            holdings,
            returns,
            spec,
            amount,
            days,
            max_loss,
            goal,
            seed,
            stop,
            &[],
        )
        .0
    };
    let hold = run(None);
    // A one-day plan sells at the first close anyway: a stop changes nothing.
    if days < 2 {
        return hold;
    }
    widest_stop(hold, traded(holdings, spec), run)
}

fn traded(holdings: &[Holding], spec: &OptionSpec) -> bool {
    spec.weights
        .iter()
        .any(|(i, _)| holdings[*i].cash_yield.is_none())
}

/// `hold` when it is within the limit (or nothing can be stopped); otherwise the run with the
/// widest stop in [`STOP_MIN`, `STOP_MAX`] that is, found by bisection, or `hold` if none is.
fn widest_stop(hold: Outcome, traded: bool, run: impl Fn(Option<f64>) -> Outcome) -> Outcome {
    if hold.within_limit || !traded {
        return hold;
    }
    let mut best = run(Some(STOP_MIN));
    if !best.within_limit {
        return hold;
    }
    let (mut lo, mut hi) = (STOP_MIN, STOP_MAX);
    for _ in 0..STOP_STEPS {
        let mid = (lo + hi) / 2.0;
        let o = run(Some(mid));
        if o.within_limit {
            (lo, best) = (mid, o);
        } else {
            hi = mid;
        }
    }
    best
}

/// The most points a fan carries (a 3-year plan is drawn from 60 days along it).
pub const FAN_POINTS: usize = 60;

/// One day along the plan: the 5th, 25th, 50th, 75th and 95th percentiles of the result after
/// costs (as if sold that day), in ₹.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanPoint {
    pub day: usize,
    pub p: [f64; 5],
}

/// The chosen option's results along the way (0.23): the same futures `simulate` drew (same seed,
/// same stop), at up to `FAN_POINTS` days spread over the period, so its last point's median is
/// the outcome's median.
#[allow(clippy::too_many_arguments)]
pub fn fan(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    spec: &OptionSpec,
    amount: f64,
    days: usize,
    stop: Option<f64>,
    seed: u64,
) -> Vec<FanPoint> {
    let k = days.clamp(1, FAN_POINTS);
    let mut at: Vec<usize> = (1..=k).map(|j| (j * days).div_ceil(k)).collect();
    at.dedup();
    run(
        holdings,
        returns,
        spec,
        amount,
        days,
        f64::INFINITY,
        None,
        seed,
        stop,
        &at,
    )
    .1
}

fn quantile(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    sorted[((p * (n - 1) as f64).round() as usize).min(n - 1)]
}

/// The outcome from every future's result after costs (`results`, any order).
#[allow(clippy::too_many_arguments)]
fn summarise(
    spec: &OptionSpec,
    holdings: &[Holding],
    units: &[(usize, f64)],
    cash_left: f64,
    costs: f64,
    mut results: Vec<f64>,
    max_loss: f64,
    goal: Option<f64>,
    stop: Option<f64>,
    stopped: usize,
) -> Outcome {
    let paths = results.len().max(1);
    results.sort_by(f64::total_cmp);
    let q = |p: f64| quantile(&results, p);
    let tail = (paths / 20).max(1);
    let worst_5_avg = results[..tail].iter().sum::<f64>() / tail as f64;
    Outcome {
        name: spec.name.clone(),
        bought: units
            .iter()
            .map(|(i, u)| Bought {
                impact: None,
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
        profit_chance: results.iter().filter(|r| **r > 0.0).count() as f64 / paths as f64,
        percentiles: (0..=100).map(|p| q(p as f64 / 100.0)).collect(),
        within_limit: worst_5_avg >= -max_loss,
        goal_chance: goal
            .map(|g| results.iter().filter(|r| **r >= g).count() as f64 / paths as f64),
        stop,
        stopped_chance: stop.map(|_| stopped as f64 / paths as f64),
    }
}

/// The traded part of an order and its round-trip costs at `rate` plus `fixed` per holding.
fn order_costs(holdings: &[Holding], units: &[(usize, f64)], rate: f64, fixed: f64) -> f64 {
    let traded: Vec<&(usize, f64)> = units
        .iter()
        .filter(|(i, _)| holdings[*i].cash_yield.is_none())
        .collect();
    let invested: f64 = traded.iter().map(|(i, u)| u * holdings[*i].price).sum();
    invested * rate + fixed * traded.len() as f64
}

/// The futures, and (for `fan_at`, ascending days within 1..=days) the results along the way.
#[allow(clippy::too_many_arguments)]
fn run(
    holdings: &[Holding],
    returns: &[Vec<f64>],
    spec: &OptionSpec,
    amount: f64,
    days: usize,
    max_loss: f64,
    goal: Option<f64>,
    seed: u64,
    stop: Option<f64>,
    fan_at: &[usize],
) -> (Outcome, Vec<FanPoint>) {
    let (units, cash_left) = buy(holdings, spec, amount);
    let costs = order_costs(holdings, &units, ROUND_TRIP_COST, DP_CHARGE);
    let n = returns
        .iter()
        .map(Vec::len)
        .filter(|l| *l > 0)
        .min()
        .unwrap_or(0);
    let floor = stop.map(|s| (1.0 - s).ln());
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let mut stopped = 0usize;
    let mut along: Vec<Vec<f64>> = vec![Vec::with_capacity(PATHS); fan_at.len()];
    let results: Vec<f64> = (0..PATHS)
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
            let mut at = vec![cash_left; fan_at.len()];
            let mut hit = false;
            for (i, u) in &units {
                let h = &holdings[*i];
                let base = u * h.price;
                let growth = match h.cash_yield {
                    Some(y) => {
                        for (k, &t) in fan_at.iter().enumerate() {
                            at[k] += base * (1.0 + y).powf(t as f64 / DAYS_A_YEAR);
                        }
                        (1.0 + y).powf(days as f64 / DAYS_A_YEAR)
                    }
                    None => {
                        // Sold at the first close at or below the stop, gap and all.
                        let (mut cum, mut out, mut k) = (0.0, false, 0);
                        for (t, &d) in path_days.iter().enumerate() {
                            if !out {
                                cum += returns[*i][d];
                                if floor.is_some_and(|f| cum <= f) {
                                    out = true;
                                    hit = true;
                                }
                            }
                            while k < fan_at.len() && fan_at[k] == t + 1 {
                                at[k] += base * cum.exp();
                                k += 1;
                            }
                        }
                        cum.exp()
                    }
                };
                value += base * growth;
            }
            for (k, v) in at.into_iter().enumerate() {
                along[k].push(v - amount - costs);
            }
            stopped += hit as usize;
            value - amount - costs
        })
        .collect();
    let fan = fan_at
        .iter()
        .zip(along)
        .map(|(&day, mut r)| {
            r.sort_by(f64::total_cmp);
            FanPoint {
                day,
                p: [0.05, 0.25, 0.5, 0.75, 0.95].map(|p| quantile(&r, p)),
            }
        })
        .collect();
    (
        summarise(
            spec, holdings, &units, cash_left, costs, results, max_loss, goal, stop, stopped,
        ),
        fan,
    )
}

/// One past session of a holding, for a trade from the open: (open, low, close).
pub type Session = (f64, f64, f64);

/// A day trade of `spec` (0.23): bought at the open, sold by the close, on each past session
/// every traded holding has (`sessions[i]`, aligned; empty for cash-like funds). A stop sells a
/// holding at `1 − stop` of its open if the day's low reached it; the open is the buy, so there is
/// no overnight gap past it. Costs: `rate` of the traded amount for the round trip, no DP charge
/// (nothing is delivered). Each past day is one future: no bootstrap, no drift adjustment, what
/// open-to-close actually did.
pub fn intraday(
    holdings: &[Holding],
    sessions: &[Vec<Session>],
    spec: &OptionSpec,
    amount: f64,
    max_loss: f64,
    goal: Option<f64>,
    rate: f64,
) -> Outcome {
    let run = |stop: Option<f64>| {
        let (units, cash_left) = buy(holdings, spec, amount);
        let costs = order_costs(holdings, &units, rate, 0.0);
        let n = sessions
            .iter()
            .map(Vec::len)
            .filter(|l| *l > 0)
            .min()
            .unwrap_or(0);
        let mut stopped = 0;
        let results: Vec<f64> = (0..n.max(1))
            .map(|d| {
                let mut value = cash_left;
                let mut hit = false;
                for (i, u) in &units {
                    let h = &holdings[*i];
                    let g = match (h.cash_yield, sessions[*i].get(d)) {
                        (Some(y), _) => (1.0 + y).powf(1.0 / DAYS_A_YEAR),
                        (None, Some(&(open, low, close))) => match stop {
                            Some(s) if low <= open * (1.0 - s) => {
                                hit = true;
                                1.0 - s
                            }
                            _ => close / open,
                        },
                        (None, None) => 1.0,
                    };
                    value += u * h.price * g;
                }
                stopped += hit as usize;
                value - amount - costs
            })
            .collect();
        summarise(
            spec, holdings, &units, cash_left, costs, results, max_loss, goal, stop, stopped,
        )
    };
    widest_stop(run(None), traded(holdings, spec), run)
}

/// What a choice actually made over the period, after the same costs as `simulate`: bought in
/// whole units at today's prices, each holding grown by `growth[i]` (its realised price ratio
/// over the period; a cash-like fund's realised value ratio), less the round-trip cost and the
/// DP charge per traded holding. Used to score the planner on dates it never saw (#163).
pub fn realise(holdings: &[Holding], spec: &OptionSpec, amount: f64, growth: &[f64]) -> f64 {
    let (units, cash_left) = buy(holdings, spec, amount);
    let costs = order_costs(holdings, &units, ROUND_TRIP_COST, DP_CHARGE);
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
    choose(options, amount, days, max_loss, goal, PATHS)
}

/// The day-trade plan (0.23): every option traded open to close on the same past sessions.
#[allow(clippy::too_many_arguments)]
pub fn plan_intraday(
    holdings: &[Holding],
    sessions: &[Vec<Session>],
    specs: &[OptionSpec],
    amount: f64,
    max_loss: f64,
    goal: Option<f64>,
    rate: f64,
) -> Plan {
    let options: Vec<Outcome> = specs
        .iter()
        .map(|s| intraday(holdings, sessions, s, amount, max_loss, goal, rate))
        .collect();
    let n = sessions
        .iter()
        .map(Vec::len)
        .filter(|l| *l > 0)
        .min()
        .unwrap_or(1);
    let mut p = choose(options, amount, 1, max_loss, goal, n);
    p.why = p.why.replace("futures", "past days");
    p
}

/// The pick among `options` and why, for `futures` futures (or past days) each.
fn choose(
    options: Vec<Outcome>,
    amount: f64,
    days: usize,
    max_loss: f64,
    goal: Option<f64>,
    futures: usize,
) -> Plan {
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
    let why = match p.stop {
        Some(st) => format!(
            "{why} It stays within your limit only with a stop-loss: sell a holding if it closes {:.1}% below what you paid.",
            st * 100.0
        ),
        None => why,
    };
    Plan {
        amount,
        days,
        max_loss,
        options,
        pick,
        why,
        chance_error: super::montecarlo::chance_error(futures),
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

    /// The fan replays the outcome's own futures: its last point is the final result, its
    /// bands widen with time, and a stopped plan's fan carries the same stop.
    #[test]
    fn the_fan_ends_where_the_outcome_does() {
        let (h, r, specs) = setup();
        for (spec, stop) in [(&specs[1], None), (&specs[2], Some(0.08))] {
            let o = run(
                &h,
                &r,
                spec,
                100_000.0,
                250,
                f64::INFINITY,
                None,
                7,
                stop,
                &[],
            )
            .0;
            let f = fan(&h, &r, spec, 100_000.0, 250, stop, 7);
            assert_eq!(f.len(), FAN_POINTS);
            assert_eq!(f.last().unwrap().day, 250);
            assert_eq!(f.last().unwrap().p[2], o.median);
            assert_eq!(f.last().unwrap().p[0], o.low);
            let spread = |p: &FanPoint| p.p[4] - p.p[0];
            assert!(spread(&f[0]) < spread(&f[59]), "{f:?}");
        }
        // Short plans draw every day.
        assert_eq!(fan(&h, &r, &specs[1], 100_000.0, 3, None, 7).len(), 3);
    }

    /// A day trade on sessions with a known result: up 1% open to close every day gives
    /// amount × 1% less costs; a day whose low reached the stop is sold there.
    #[test]
    fn a_day_trade_takes_what_open_to_close_did() {
        let h = vec![Holding {
            symbol: "X".into(),
            name: "X".into(),
            price: 100.0,
            cash_yield: None,
        }];
        let spec = OptionSpec {
            name: "X".into(),
            weights: vec![(0, 1.0)],
        };
        let up: Vec<Session> = vec![(100.0, 99.5, 101.0); 200];
        let o = intraday(&h, &[up], &spec, 10_000.0, 1e9, None, 0.001);
        assert!((o.median - (100.0 - 10.0)).abs() < 1e-6, "{o:?}");
        assert_eq!(o.profit_chance, 1.0);
        // Half the days fall 3% by the close; the 1% stop sells those at −1% instead.
        let mixed: Vec<Session> = (0..200)
            .map(|d| {
                if d % 2 == 0 {
                    (100.0, 99.5, 101.0)
                } else {
                    (100.0, 96.0, 97.0)
                }
            })
            .collect();
        let held = intraday(
            &h,
            std::slice::from_ref(&mixed),
            &spec,
            10_000.0,
            1e9,
            None,
            0.001,
        );
        assert!(
            (held.worst_5_avg - (-300.0 - 10.0)).abs() < 1e-6,
            "{held:?}"
        );
        // A ₹150 limit can't hold to the close; the widest stop that keeps it is about 1.4%.
        let capped = intraday(&h, &[mixed], &spec, 10_000.0, 150.0, None, 0.001);
        let st = capped.stop.expect("needs a stop");
        assert!(
            capped.within_limit && (0.012..0.0141).contains(&st),
            "{capped:?}"
        );
        assert_eq!(capped.stopped_chance, Some(0.5));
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
    fn a_stop_brings_a_too_risky_choice_within_the_limit_and_is_kept_tight_enough() {
        let (h, r, s) = setup();
        // ₹10,000 for a month losing at most ₹500: the index held to the end breaks that.
        let held = run(&h, &r, &s[1], 10_000.0, 21, 500.0, None, 7, None, &[]).0;
        assert!(!held.within_limit, "{}", held.worst_5_avg);
        let o = simulate(&h, &r, &s[1], 10_000.0, 21, 500.0, None, 7);
        let stop = o.stop.expect("a stop is needed");
        assert!((STOP_MIN..STOP_MAX).contains(&stop), "{stop}");
        assert!(
            o.within_limit && o.worst_5_avg >= -500.0,
            "{}",
            o.worst_5_avg
        );
        assert!(o.stopped_chance.unwrap() > 0.0 && o.stopped_chance.unwrap() < 1.0);
        // A plan whose pick needs the stop says so.
        let p = plan(&h, &r, &s[..2], 10_000.0, 21, 500.0, Some(800.0), 7);
        assert!(p.options[p.pick].stop.is_some(), "{}", p.why);
        assert!(p.why.contains("only with a stop-loss"), "{}", p.why);
        // The widest such stop, to the search's precision: one 0.5 point wider breaks the limit.
        let wider = Some(stop + 0.005);
        let wider = run(&h, &r, &s[1], 10_000.0, 21, 500.0, None, 7, wider, &[]).0;
        assert!(!wider.within_limit, "{} at {stop}", wider.worst_5_avg);
        // Within the limit already: no stop. Cash never gets one.
        let easy = simulate(&h, &r, &s[1], 10_000.0, 21, 5_000.0, None, 7);
        assert_eq!((easy.stop, easy.stopped_chance), (None, None));
        assert_eq!(
            simulate(&h, &r, &s[0], 10_000.0, 21, 1.0, None, 7).stop,
            None
        );
    }

    #[test]
    fn a_gap_through_the_stop_is_taken_in_full() {
        // One holding that falls 10% on its first day, then nothing: a 5% stop can't sell at 5%.
        let h = vec![Holding {
            symbol: "X".into(),
            name: "X".into(),
            price: 100.0,
            cash_yield: None,
        }];
        let r = vec![vec![(0.9f64).ln(); 400]];
        let spec = OptionSpec {
            name: "x".into(),
            weights: vec![(0, 1.0)],
        };
        let o = run(&h, &r, &spec, 10_000.0, 5, 100.0, None, 1, Some(0.05), &[]).0;
        // Every future: sold after day one at −10%, less costs.
        let want = -1_000.0 - 10_000.0 * ROUND_TRIP_COST - DP_CHARGE;
        assert!((o.median - want).abs() < 1e-6, "{} vs {want}", o.median);
        assert_eq!(o.stopped_chance, Some(1.0));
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
