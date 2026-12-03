//! Profit goals: "I want to make ₹X". For each holding period, over every past stretch of that
//! length in the instrument's history (the same stretches as the profit-or-loss ranges):
//! - how often the result at the end, after costs, was at least the goal;
//! - how often it touched the goal at some point (if you sell the moment it does);
//! - whether the goal or the loss limit came first (a take-profit against a stop-loss);
//! - what a realistic goal is: the profit touched in half and in two thirds of the stretches.
//!
//! Costs are those of `plain::pnl`: the delivery round trip and the depository charge, paid when
//! you sell, so a goal counts only once it is met after them. Past stretches describe what has
//! happened, not a promise; overlapping stretches make the counts smoother, not more independent.

use serde::{Deserialize, Serialize};

use super::numeric;

/// The periods asked about: the same as the profit-or-loss ranges.
pub const GOAL_HORIZONS: [usize; 5] = [1, 3, 5, 21, 63];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalRow {
    pub horizon_days: usize,
    pub n_stretches: usize,
    /// Shares of the stretches (0 to 1).
    pub ends_at_goal: f64,
    pub touches_goal: f64,
    pub goal_first: f64,
    pub limit_first: f64,
    pub neither: f64,
    /// Typical trading days to the goal, among the stretches that touched it.
    pub median_days_to_goal: Option<f64>,
    /// Profit after costs (₹) touched in 1 of 2 and in 2 of 3 stretches, and ended at in 1 of 2.
    pub realistic_touch_half: f64,
    pub realistic_touch_two_in_three: f64,
    pub realistic_end_half: f64,
}

/// One row per horizon the history is long enough for. `returns` are daily log returns, oldest
/// first; `goal` and `max_loss` are rupees after costs on `amount`.
pub fn goal_odds(
    returns: &[f64],
    horizons: &[usize],
    amount: f64,
    goal: f64,
    max_loss: f64,
    costs: crate::asset::Costs,
) -> Vec<GoalRow> {
    let costs = costs.on(amount);
    let mut cum = Vec::with_capacity(returns.len() + 1);
    cum.push(0.0);
    for r in returns {
        cum.push(cum.last().copied().unwrap_or(0.0) + r);
    }
    // Profit after costs if sold `k` days after `start`.
    let net = |start: usize, k: usize| amount * (cum[start + k] - cum[start]).exp_m1() - costs;
    horizons
        .iter()
        .copied()
        .filter(|&h| h >= 1 && returns.len() >= h)
        .map(|h| {
            let starts = returns.len() - h + 1;
            let (mut ends, mut touches, mut goal_first, mut limit_first) = (0, 0, 0, 0);
            let mut days_to_goal = Vec::new();
            let mut best = Vec::with_capacity(starts);
            let mut last = Vec::with_capacity(starts);
            for s in 0..starts {
                let mut raced = false;
                let mut top = f64::MIN;
                let mut reached = None;
                for k in 1..=h {
                    let v = net(s, k);
                    top = top.max(v);
                    if v >= goal && reached.is_none() {
                        reached = Some(k);
                    }
                    if !raced {
                        if v >= goal {
                            goal_first += 1;
                            raced = true;
                        } else if v <= -max_loss {
                            limit_first += 1;
                            raced = true;
                        }
                    }
                }
                let end = net(s, h);
                ends += usize::from(end >= goal);
                if let Some(k) = reached {
                    touches += 1;
                    days_to_goal.push(k as f64);
                }
                best.push(top);
                last.push(end);
            }
            let n = starts as f64;
            let share = |c: usize| c as f64 / n;
            let best = numeric::sorted(&best);
            let last = numeric::sorted(&last);
            GoalRow {
                horizon_days: h,
                n_stretches: starts,
                ends_at_goal: share(ends),
                touches_goal: share(touches),
                goal_first: share(goal_first),
                limit_first: share(limit_first),
                neither: share(starts - goal_first - limit_first),
                median_days_to_goal: (!days_to_goal.is_empty())
                    .then(|| numeric::quantile_sorted(&numeric::sorted(&days_to_goal), 0.5)),
                realistic_touch_half: numeric::quantile_sorted(&best, 0.5),
                realistic_touch_two_in_three: numeric::quantile_sorted(&best, 1.0 / 3.0),
                realistic_end_half: numeric::quantile_sorted(&last, 0.5),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A choppy history with a gentle rise: +2%, −1.5%, +0.5%, repeating.
    fn choppy() -> Vec<f64> {
        (0..600).map(|i| [0.02, -0.015, 0.005][i % 3]).collect()
    }

    #[test]
    fn a_steady_rise_always_reaches_a_modest_goal() {
        let rise = vec![0.01; 300];
        let rows = goal_odds(&rise, &[21], 10_000.0, 500.0, 500.0, Default::default());
        let r = &rows[0];
        assert_eq!(r.ends_at_goal, 1.0);
        assert_eq!(r.touches_goal, 1.0);
        assert_eq!(r.goal_first, 1.0);
        assert_eq!(r.limit_first, 0.0);
        // ₹10,000 · (e^{0.01k} − 1) − ₹41 ≥ ₹500 first on day 6.
        assert_eq!(r.median_days_to_goal, Some(6.0));
    }

    #[test]
    fn touching_is_never_less_likely_than_ending_and_the_race_adds_up() {
        for goal in [0.0, 100.0, 300.0, 1_000.0] {
            for row in goal_odds(
                &choppy(),
                &GOAL_HORIZONS,
                10_000.0,
                goal,
                400.0,
                Default::default(),
            ) {
                assert!(row.touches_goal >= row.ends_at_goal, "{goal}: {row:?}");
                let total = row.goal_first + row.limit_first + row.neither;
                assert!((total - 1.0).abs() < 1e-12, "{goal}: {row:?}");
                assert!(row.realistic_touch_two_in_three <= row.realistic_touch_half);
                assert!(row.realistic_end_half <= row.realistic_touch_half);
            }
        }
    }

    #[test]
    fn a_bigger_goal_is_touched_less_often_and_costs_count() {
        let small = &goal_odds(&choppy(), &[5], 10_000.0, 50.0, 400.0, Default::default())[0];
        let big = &goal_odds(&choppy(), &[5], 10_000.0, 400.0, 400.0, Default::default())[0];
        assert!(big.touches_goal < small.touches_goal);
        // After ₹41 of costs a +0.5% day (₹50 gross) doesn't make ₹50.
        let one_day = &goal_odds(&choppy(), &[1], 10_000.0, 50.0, 400.0, Default::default())[0];
        assert!(
            (one_day.touches_goal - 1.0 / 3.0).abs() < 0.01,
            "{one_day:?}"
        );
    }

    #[test]
    fn periods_longer_than_the_history_are_left_out() {
        assert_eq!(
            goal_odds(
                &[0.01; 10],
                &[1, 21],
                10_000.0,
                100.0,
                100.0,
                Default::default()
            )
            .len(),
            1
        );
    }
}
