//! The lean (0.20): Buy now / Wait / Avoid, from what the price is doing today, with the record
//! of days like today on the instrument's own history.
//!
//! Owner decision, 4 Dec 2026 (`docs/plans/phase-0.20.md`): a lean is not a proven call. No
//! timing rule has beaten costs on NSE (`plain::SHORT_TERM_EVIDENCE`), so every lean carries its
//! record and says "Not a proven edge". A proven call (signals' `Basis::Proven`) replaces it.
//!
//! The votes:
//! - **Trend:** the close against its 200-day average (as signals' `trend_200d`).
//! - **Momentum:** the 12-month return skipping the last month (as `momentum_12_1`; Jegadeesh &
//!   Titman 1993, time-series form Moskowitz, Ooi & Pedersen 2012).
//! - **Swings:** today's swing (EWMA) against the last three years' (as `plain`'s Trim).
//! - **Aftershock:** a day among the worst 1% in the last month: moves stay larger for weeks
//!   after one (`aftershock`, 0.19).
//! - **News** and the **5-Star check**, when the caller has them (today only, no history).
use serde::{Deserialize, Serialize};

use super::{aftershock, impact, setup, signals, sizing, volatility::EWMA_LAMBDA};

/// Days in the trend's average (as `signals::trend_200d`).
pub const TREND_DAYS: usize = 200;
/// Momentum's look-back and the month it skips (as `signals::momentum_12_1`).
pub const MOMENTUM_DAYS: usize = 252;
pub const SKIP_DAYS: usize = 21;
/// How far ahead the record looks: a month of trading days.
pub const HORIZON: usize = 21;
/// The swings vote: "stormy" when today's volatility × this exceeds the usual (about 5% above
/// it). The value the lean was tested with (it was `plain::KEEP_ABOVE` until 0.33 moved the
/// holder's band), so the lean is unchanged.
pub const STORM_ABOVE: f64 = 0.95;
/// "Usual" swing: the last three years of daily moves.
pub const USUAL_DAYS: usize = 750;
/// A big fall this recent still counts against buying: a month.
pub const SHOCK_DAYS: usize = 21;
/// Separate months a record needs before it is quoted; with fewer, days matching today's trend
/// and momentum only are used. Ten months already give a 95% range of about ±28 points.
pub const MIN_MONTHS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    BuyNow,
    Wait,
    Avoid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    For,
    Against,
    Neutral,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Vote {
    /// Trend, Momentum, Swings, Big fall, News, 5-Star.
    pub name: String,
    pub state: State,
    /// What it says today, in plain words.
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Past days with the same trend, momentum, swings and big-fall votes as today.
    pub days: usize,
    /// Share of them whose next month rose more than the round-trip cost.
    pub rose: f64,
    /// 95% range on `rose`, counting only separate months (days ÷ 21), since a month's days overlap.
    pub low: f64,
    pub high: f64,
    /// The same share over every past day.
    pub any_day: f64,
    pub any_days: usize,
    /// Which votes the past days matched: "trend, momentum, swings and big fall" or, when that
    /// mix is too rare, "trend and momentum".
    #[serde(default)]
    pub matched: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lean {
    pub action: Action,
    pub headline: String,
    pub votes: Vec<Vote>,
    pub record: Option<Record>,
    /// The 200-day average: below it the trend vote turns against.
    pub flip_level: f64,
    /// "Not a proven edge", or what replaced the lean.
    pub proven: bool,
    /// Today's news or market moves decided the action (no track record yet).
    #[serde(default)]
    pub news_driven: bool,
    /// What the news was, in words, with a link where there is one (set by the caller).
    #[serde(default)]
    pub driver: Option<Driver>,
}

/// The story or move behind a news-driven lean.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Driver {
    pub words: String,
    pub url: Option<String>,
}

/// The trade on offer for every instrument: buy at today's close, sell if a close breaks the
/// stop, otherwise sell after `HORIZON` days. On 1,185 NSE shares (`bin/physics`) a target at
/// three times the risk cut the average Buy-now trade from +1.5% to +0.3% by capping the
/// winners, so there is none; the stop stays to cap the loss.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    /// Today's close: buy near it with a limit order.
    pub buy_near: f64,
    /// The 200-day average or 4% under the price, whichever is closer (`setup::MAX_STOP`).
    pub stop: f64,
    /// For `capital`: shares, amount and loss at the stop, risking `sizing::RISK_NORMAL`.
    pub capital: f64,
    pub shares: u64,
    pub amount: f64,
    pub loss_at_stop: f64,
    /// How far the order moves the price (square-root law), when traded value is known.
    pub impact: Option<f64>,
    /// This very trade replayed on the instrument's past days like today (`replay`).
    #[serde(default)]
    pub record: Option<TradeRecord>,
}

/// How a way of trading turned out, after `signals::ROUND_TRIP_COST`, as shares of the price
/// paid.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcomes {
    /// Share that ended in profit, with its 95% range over separate months.
    pub profit_share: f64,
    pub low: f64,
    pub high: f64,
    /// Average gain of the winners and average loss of the losers (positive).
    pub avg_win: f64,
    pub avg_loss: f64,
    /// Average result of every trade: what one trade has been worth.
    pub expected: f64,
    /// The 95th and 5th percentile results.
    pub best: f64,
    pub worst: f64,
    /// The same on every past day, for comparison.
    pub any_expected: f64,
    pub any_profit_share: f64,
}

/// Buying on past days like today, two ways: holding a month, and selling at the stop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradeRecord {
    /// Which days count, as in `Record::matched`.
    pub matched: String,
    pub trades: usize,
    pub hold: Outcomes,
    pub with_stop: Outcomes,
    /// Share of trades sold at the stop.
    pub stop_share: f64,
}

/// A fall this many usual days in one session, under the 200-day average, is urgent (0.26).
pub const URGENT_DAYS: f64 = 2.0;
/// This far under the highest close of the last `TRAIL_DAYS` sessions is "Sell now".
pub const TRAIL: f64 = 0.10;
pub const TRAIL_DAYS: usize = 21;

/// Why a holding should be sold now (0.26). Both are tested on NSE 2016–2026 (`bin/lean_study`):
/// shares that did this lagged the average share over the next 21 sessions in both halves.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "why", rename_all = "snake_case")]
pub enum SellNow {
    /// Down more than `URGENT_DAYS` usual days today, under its 200-day average: the next 21
    /// sessions lagged the average share by 2.2% (t −6.1).
    Urgent { change: f64, usual: f64 },
    /// `TRAIL` or more under its highest close of the last month: lagged by 0.73% (t −4.6).
    BelowHigh { price: f64, high: f64 },
}

impl SellNow {
    pub fn urgent(&self) -> bool {
        matches!(self, SellNow::Urgent { .. })
    }
}

/// `Some` when a holding should be sold now. `price`: now (live in the session); `change`: today's
/// move as a share; `usual`: a usual day's move (annual swings / √252); `avg200`: the 200-day
/// average; `recent`: the last `TRAIL_DAYS` closes.
pub fn sell_now(
    price: f64,
    change: f64,
    usual: f64,
    avg200: f64,
    recent: &[f64],
) -> Option<SellNow> {
    if price <= 0.0 {
        return None;
    }
    if usual > 0.0 && change <= -URGENT_DAYS * usual && price < avg200 {
        return Some(SellNow::Urgent { change, usual });
    }
    let high = recent
        .iter()
        .copied()
        .chain(std::iter::once(price))
        .fold(0.0, f64::max);
    (high > 0.0 && price <= high * (1.0 - TRAIL)).then_some(SellNow::BelowHigh { price, high })
}

/// The setup's stop for a buy at `entry`: the 200-day average when it is below the price and
/// within `setup::MAX_STOP`, else `MAX_STOP` under the price.
pub fn stop_for(entry: f64, avg200: f64) -> f64 {
    let floor = entry * (1.0 - setup::MAX_STOP);
    if avg200 < entry {
        avg200.max(floor)
    } else {
        floor
    }
}

/// Each day's trade once its month has finished: (net with the stop, sold at the stop, net
/// holding the month).
pub fn replay(closes: &[f64]) -> Vec<Option<(f64, bool, f64)>> {
    let n = closes.len();
    let mut out = vec![None; n];
    let mut sma = 0.0;
    for t in 0..n {
        sma += closes[t];
        if t >= TREND_DAYS {
            sma -= closes[t - TREND_DAYS];
        }
        if t + 1 < TREND_DAYS || t + HORIZON >= n {
            continue;
        }
        let entry = closes[t];
        let stop = stop_for(entry, sma / TREND_DAYS as f64);
        // Sold at the close that breaks the stop (a gap can go further), else after a month.
        let (exit, stopped) = closes[t + 1..=t + HORIZON]
            .iter()
            .find(|c| **c <= stop)
            .map_or((closes[t + HORIZON], false), |c| (*c, true));
        let cost = signals::ROUND_TRIP_COST;
        out[t] = Some((
            exit / entry - 1.0 - cost,
            stopped,
            closes[t + HORIZON] / entry - 1.0 - cost,
        ));
    }
    out
}

fn outcomes(nets: &[f64], any: &[f64]) -> Outcomes {
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let wins: Vec<f64> = nets.iter().copied().filter(|x| *x > 0.0).collect();
    let losses: Vec<f64> = nets
        .iter()
        .copied()
        .filter(|x| *x <= 0.0)
        .map(f64::abs)
        .collect();
    let mut sorted = nets.to_vec();
    sorted.sort_by(f64::total_cmp);
    let q = |p: f64| sorted[(p * (sorted.len() - 1) as f64).round() as usize];
    let share = wins.len() as f64 / nets.len() as f64;
    let months = (nets.len() / HORIZON).max(1);
    let (low, high) = signals::wilson((share * months as f64).round() as usize, months);
    Outcomes {
        profit_share: share,
        low,
        high,
        avg_win: mean(&wins),
        avg_loss: mean(&losses),
        expected: mean(nets),
        best: q(0.95),
        worst: q(0.05),
        any_expected: mean(any),
        any_profit_share: any.iter().filter(|x| **x > 0.0).count() as f64 / any.len() as f64,
    }
}

fn trade_record(
    pats: &[Option<Pattern>],
    trades: &[Option<(f64, bool, f64)>],
    today: &Pattern,
) -> Option<TradeRecord> {
    let pick = |same: &dyn Fn(&Pattern) -> bool| -> Vec<(f64, bool, f64)> {
        pats.iter()
            .zip(trades)
            .filter_map(|(p, x)| p.as_ref().filter(|p| same(p)).and(*x))
            .collect()
    };
    let full = pick(&|p| p == today);
    let (mine, matched) = if full.len() >= MIN_MONTHS * HORIZON {
        (full, "trend, momentum, swings and big fall")
    } else {
        (pick(&|p| p[..2] == today[..2]), "trend and momentum")
    };
    let any = pick(&|_| true);
    if mine.is_empty() || any.is_empty() {
        return None;
    }
    let col = |v: &[(f64, bool, f64)], stop: bool| -> Vec<f64> {
        v.iter().map(|x| if stop { x.0 } else { x.2 }).collect()
    };
    Some(TradeRecord {
        matched: matched.into(),
        trades: mine.len(),
        hold: outcomes(&col(&mine, false), &col(&any, false)),
        with_stop: outcomes(&col(&mine, true), &col(&any, true)),
        stop_share: mine.iter().filter(|x| x.1).count() as f64 / mine.len() as f64,
    })
}

/// `daily_value`: the median value traded a day, when known.
pub fn todo(
    closes: &[f64],
    flip_level: f64,
    capital: f64,
    daily_value: Option<f64>,
) -> Option<Todo> {
    let entry = *closes.last()?;
    let stop = stop_for(entry, flip_level);
    let year = &closes[closes.len().saturating_sub(MOMENTUM_DAYS + 1)..];
    let r: Vec<f64> = year.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
    let mu = r.iter().sum::<f64>() / r.len().max(1) as f64;
    let sigma = (r.iter().map(|x| (x - mu).powi(2)).sum::<f64>() / r.len().max(2) as f64).sqrt();
    let p = sizing::position(
        capital,
        sizing::RISK_NORMAL,
        entry,
        stop,
        signals::ROUND_TRIP_COST,
    )?;
    let pats = patterns(closes);
    Some(Todo {
        buy_near: entry,
        stop,
        capital,
        shares: p.shares,
        amount: p.notional,
        loss_at_stop: p.loss_at_stop,
        impact: daily_value.and_then(|v| impact::impact(p.notional, v, sigma)),
        record: pats
            .last()
            .copied()
            .flatten()
            .and_then(|today| trade_record(&pats, &replay(closes), &today)),
    })
}

/// The four votes that have a history, on day t; None before there is enough history.
/// The four votes on one day: trend, momentum, swings, big fall (studies read them).
pub type Pattern = [State; 4];

/// Each day's votes, from the closes alone (None until there is a year of history).
pub fn patterns(closes: &[f64]) -> Vec<Option<Pattern>> {
    let n = closes.len();
    let r: Vec<f64> = closes.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
    let mut out = vec![None; n];
    let mut sma = 0.0;
    let mut var = None::<f64>;
    for t in 0..n {
        sma += closes[t];
        if t >= TREND_DAYS {
            sma -= closes[t - TREND_DAYS];
        }
        // EWMA of the return into day t (index t − 1 in r).
        if t >= 1 {
            let x = r[t - 1];
            var = Some(var.map_or(x * x, |v| EWMA_LAMBDA * v + (1.0 - EWMA_LAMBDA) * x * x));
        }
        if t < MOMENTUM_DAYS.max(TREND_DAYS) {
            continue;
        }
        let avg = sma / TREND_DAYS as f64;
        let trend = if closes[t] > avg {
            State::For
        } else {
            State::Against
        };
        let m = closes[t - SKIP_DAYS] / closes[t - MOMENTUM_DAYS] - 1.0;
        let momentum = if m > 0.0 { State::For } else { State::Against };
        let past = &r[t.saturating_sub(USUAL_DAYS)..t];
        let mean = past.iter().sum::<f64>() / past.len() as f64;
        let usual = past.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / past.len() as f64;
        let storm = var.unwrap_or(0.0).sqrt() * STORM_ABOVE > usual.sqrt();
        let swings = if storm { State::Against } else { State::For };
        let mut sorted = past.to_vec();
        sorted.sort_by(f64::total_cmp);
        let cut = sorted[(aftershock::SHOCK_Q * (sorted.len() - 1) as f64).round() as usize];
        let shock = r[t.saturating_sub(SHOCK_DAYS)..t].iter().any(|x| *x <= cut);
        let fall = if shock {
            State::Against
        } else {
            State::Neutral
        };
        out[t] = Some([trend, momentum, swings, fall]);
    }
    out
}

/// Days with today's pattern, and every day, with whether its next `HORIZON` days rose more
/// than the round-trip cost.
fn record(pats: &[Option<Pattern>], rose: &[bool], today: &Pattern) -> Option<Record> {
    let count = |same: &dyn Fn(&Pattern) -> bool| {
        let (mut days, mut hits, mut any, mut any_hits) = (0usize, 0usize, 0usize, 0usize);
        for (p, up) in pats.iter().zip(rose) {
            let Some(p) = p else { continue };
            any += 1;
            any_hits += usize::from(*up);
            if same(p) {
                days += 1;
                hits += usize::from(*up);
            }
        }
        (days, hits, any, any_hits)
    };
    let full = count(&|p| p == today);
    let (days, hits, any, any_hits, matched) = if full.0 >= MIN_MONTHS * HORIZON {
        (
            full.0,
            full.1,
            full.2,
            full.3,
            "trend, momentum, swings and big fall",
        )
    } else {
        let c = count(&|p| p[..2] == today[..2]);
        (c.0, c.1, c.2, c.3, "trend and momentum")
    };
    if days == 0 || any == 0 {
        return None;
    }
    let rate = hits as f64 / days as f64;
    let months = (days / HORIZON).max(1);
    let (low, high) = signals::wilson((rate * months as f64).round() as usize, months);
    Some(Record {
        days,
        rose: rate,
        low,
        high,
        any_day: any_hits as f64 / any as f64,
        any_days: any,
        matched: matched.into(),
    })
}

/// Buy now's month against the average NSE share, 2016–26 (`bin/lean_study`), and its t.
pub const BUY_NOW_EDGE: (f64, f64) = (0.0084, 2.9);
/// Avoid's month against the average NSE share, 2016–26 (`bin/lean_study`), and its t.
pub const AVOID_EDGE: (f64, f64) = (-0.0100, -5.6);

/// The pooled NSE record behind an action, in words.
pub fn pooled(action: Action) -> String {
    match action {
        Action::BuyNow => format!(
            "On NSE since 2016, shares rising and calm like this beat the average share by {:.2}% a month (t {:.1}).",
            BUY_NOW_EDGE.0 * 100.0,
            BUY_NOW_EDGE.1
        ),
        Action::Avoid => format!(
            "On NSE since 2016, falling shares like this trailed the average share by {:.2}% a month (t {:.1}).",
            -AVOID_EDGE.0 * 100.0,
            AVOID_EDGE.1
        ),
        Action::Wait => {
            "On NSE since 2016, shares like this did about as well as the average share.".into()
        }
    }
}

/// The lean's action from a day's votes (studies read it).
/// Whether the old news rule (0.21–0.31) would have held a Buy now back to Wait: kept so the
/// news hold-backs stay recorded and scored after news became context only.
pub fn news_would_hold_back(closes: &[f64], stance: i8) -> bool {
    stance < 0
        && patterns(closes)
            .last()
            .copied()
            .flatten()
            .is_some_and(|p| action_of(&p) == Action::BuyNow)
}

pub fn action_of(p: &Pattern) -> Action {
    decide(p, None).0
}

/// News is context only (owner, 14 Dec 2026): it never changes the action. Recorded news
/// hold-backs did no better after their day (−0.03% a session, 42% beat costs), and on 14 Dec
/// 107 leans were held back, some by headlines about other businesses.
fn decide(p: &Pattern, _news: Option<i8>) -> (Action, &'static str, bool) {
    let [trend, momentum, swings, fall] = *p;
    let up = trend == State::For && momentum == State::For;
    let down = trend == State::Against && momentum == State::Against;
    let falling = down || (trend == State::Against && fall == State::Against);
    let calm = swings == State::For && fall != State::Against;
    if up && calm {
        (Action::BuyNow, "it is rising and calm", false)
    } else if falling {
        (Action::Avoid, "it is falling", false)
    } else if up {
        (
            Action::Wait,
            "it is rising, but stormy after a fall or swinging more than usual",
            false,
        )
    } else {
        (
            Action::Wait,
            "the trend and the past year point different ways",
            false,
        )
    }
}

/// The lean on every past day (no news or 5-Star history), for studies.
pub fn history(closes: &[f64]) -> Vec<Option<Action>> {
    patterns(closes)
        .iter()
        .map(|p| p.as_ref().map(|p| decide(p, None).0))
        .collect()
}

/// `news`: +1 strong good news, −1 strong bad news, 0 none (`NewsVote::stance`).
/// `five_star`: whether the 5-Star checklist passes today, for a single NSE share.
pub fn lean(closes: &[f64], news: Option<i8>, five_star: Option<bool>) -> Option<Lean> {
    let pats = patterns(closes);
    let today = (*pats.last()?)?;
    let n = closes.len();
    let rose: Vec<bool> = (0..n)
        .map(|t| {
            t + HORIZON < n && closes[t + HORIZON] / closes[t] - 1.0 > signals::ROUND_TRIP_COST
        })
        .collect();
    // Only days whose month has finished count in the record.
    let done: Vec<Option<Pattern>> = pats
        .iter()
        .enumerate()
        .map(|(t, p)| if t + HORIZON < n { *p } else { None })
        .collect();
    let rec = record(&done, &rose, &today);
    let flip_level = closes[n - TREND_DAYS..].iter().sum::<f64>() / TREND_DAYS as f64;
    let [trend, momentum, swings, fall] = today;
    let word = |s: State, yes: &str, no: &str| {
        if s == State::For {
            yes.to_string()
        } else {
            no.to_string()
        }
    };
    let mut votes = vec![
        Vote {
            name: "Trend".into(),
            state: trend,
            words: word(
                trend,
                "above its 200-day average",
                "below its 200-day average",
            ),
        },
        Vote {
            name: "Momentum".into(),
            state: momentum,
            // Measured from a year ago to a month ago (the last month left out), so it can be
            // "up" while the past year to today is down after a weak month (Bharti Airtel on
            // 17 Dec 2026: −1.3% on the year, −5.9% the last month). Said exactly (0.33).
            words: word(
                momentum,
                "up from a year ago to a month ago",
                "down from a year ago to a month ago",
            ),
        },
        Vote {
            name: "Swings".into(),
            state: swings,
            words: word(swings, "calm", "swinging more than usual"),
        },
        Vote {
            name: "Big fall".into(),
            state: fall,
            words: if fall == State::Against {
                "a big fall this month: moves stay larger for weeks".into()
            } else {
                "none this month".into()
            },
        },
    ];
    if let Some(s) = news {
        votes.push(Vote {
            name: "News".into(),
            state: match s.signum() {
                1 => State::For,
                -1 => State::Against,
                _ => State::Neutral,
            },
            words: match s.signum() {
                1 => "good for it today (below)".into(),
                -1 => "bad for it today (below)".into(),
                _ => "nothing strong".into(),
            },
        });
    }
    // The 5-Star checklist is a watch, not a vote (0.26): it never changed the lean, and on
    // 12 years of NSE it did no better than random entries, so it never lights "for".
    if let Some(p) = five_star {
        votes.push(Vote {
            name: "5-Star".into(),
            state: State::Neutral,
            words: if p {
                "the checklist passes (a watch: it hasn't beaten random entries)".into()
            } else {
                "the checklist doesn't pass".into()
            },
        });
    }
    let (action, why, news_driven) = decide(&today, news);
    let lead = match action {
        Action::BuyNow => "Buy now, hold about a month",
        Action::Wait => "Wait",
        Action::Avoid => "Don't buy now",
    };
    // The evidence the lean rests on: the pooled NSE test (`bin/lean_study`), not this share's
    // own days like today, which did not predict (0.32: where it disagreed, Buy now did better).
    let headline = format!("{lead}: {why}. {} Not a proven edge.", pooled(action));
    Some(Lean {
        action,
        headline,
        votes,
        record: rec,
        flip_level,
        proven: false,
        news_driven,
        driver: None,
    })
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_hard_fall_under_the_average_is_urgent_and_10pc_off_the_high_is_sell_now() {
        // Down 5% on a 2%-a-day share, under its 200-day average: urgent.
        assert!(
            sell_now(95.0, -0.05, 0.02, 100.0, &[100.0; 21])
                .unwrap()
                .urgent()
        );
        // The same fall above the average is not urgent, but 10% off the high is Sell now.
        assert_eq!(
            sell_now(89.0, -0.05, 0.02, 80.0, &[99.0, 98.0]),
            Some(SellNow::BelowHigh {
                price: 89.0,
                high: 99.0
            })
        );
        // A small dip near the high is nothing.
        assert_eq!(sell_now(97.0, -0.01, 0.02, 90.0, &[99.0]), None);
    }

    use super::*;
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, Normal};

    fn walk(drift: f64, seed: u64) -> Vec<f64> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let z = Normal::new(drift, 0.01).unwrap();
        let mut p = 100.0;
        (0..1500)
            .map(|_| {
                p *= f64::exp(z.sample(&mut rng));
                p
            })
            .collect()
    }

    #[test]
    /// News is context only (owner, 14 Dec 2026): good or bad, it never changes the action and
    /// nothing is news-driven; the old hold-back is still detectable for the record.
    fn news_never_changes_the_lean() {
        use State::*;
        for p in [
            [For, Against, For, Neutral],
            [For, For, Against, Neutral],
            [For, For, For, Neutral],
            [Against, Against, For, Neutral],
        ] {
            for n in [Some(-1), Some(0), Some(1), None] {
                assert_eq!(decide(&p, n), decide(&p, None), "{p:?} {n:?}");
                assert!(!decide(&p, n).2);
            }
        }
        assert!(news_would_hold_back(&walk(0.002, 1), -1));
        assert!(!news_would_hold_back(&walk(0.002, 1), 1));
        assert!(!news_would_hold_back(&walk(-0.002, 2), -1));
    }

    #[test]
    fn a_steady_rise_leans_buy_and_a_steady_fall_leans_avoid() {
        let up = lean(&walk(0.002, 1), Some(0), None).unwrap();
        assert_eq!(up.action, Action::BuyNow, "{}", up.headline);
        assert!(up.headline.contains("Not a proven edge"));
        // The headline quotes the pooled NSE test, not the share's own record.
        assert!(
            up.headline
                .contains("beat the average share by 0.84% a month (t 2.9)"),
            "{}",
            up.headline
        );
        assert!(up.record.as_ref().unwrap().days > 100);
        let down = lean(&walk(-0.002, 2), None, None).unwrap();
        assert_eq!(down.action, Action::Avoid, "{}", down.headline);
        assert!(
            down.headline
                .contains("trailed the average share by 1.00% a month (t -5.6)"),
            "{}",
            down.headline
        );
        // News is context only: bad news leaves a rising share at Buy now.
        let bad = lean(&walk(0.002, 1), Some(-1), None).unwrap();
        assert_eq!(bad.action, Action::BuyNow);
        assert!(!bad.news_driven);
    }

    /// 0.33 (#365), a guard in docs/FAILURES.md: momentum is measured from a year ago to a month
    /// ago, so it says so. Bharti Airtel on 17 Dec 2026 was up on that measure while down on the
    /// year to today; the words must not say "the past year".
    #[test]
    fn momentum_says_what_it_measures() {
        let n = 400;
        let closes: Vec<f64> = (0..n)
            .map(|i| {
                let wiggle = if i % 2 == 0 { 1.0005 } else { 0.9995 };
                let level = if i < n - 252 {
                    100.0
                } else if i < n - 21 {
                    100.0 + 4.0 * (i - (n - 252)) as f64 / 231.0
                } else {
                    104.0 - 7.0 * (i - (n - 21)) as f64 / 20.0
                };
                level * wiggle
            })
            .collect();
        assert!(closes[n - 1] < closes[n - 253], "down on the year to today");
        let l = lean(&closes, None, None).unwrap();
        let m = l.votes.iter().find(|v| v.name == "Momentum").unwrap();
        assert_eq!(m.words, "up from a year ago to a month ago", "{m:?}");
        assert!(!m.words.contains("past year"));
    }

    #[test]
    fn the_record_counts_days_like_today_by_hand() {
        use State::*;
        let a = Some([For, For, For, Neutral]);
        let b = Some([Against, For, For, Neutral]);
        let pats = [None, a, b, a, a, b];
        let rose = [true, true, false, false, true, true];
        let r = record(&pats, &rose, &[For, For, Against, Against]).unwrap();
        // Today's full mix never happened (far under ten months), so days with the same trend
        // and momentum count: 1, 3, 4 → two of three rose; every day with a pattern: 4 of 5.
        assert_eq!(r.matched, "trend and momentum");
        assert_eq!(r.days, 3);
        assert!((r.rose - 2.0 / 3.0).abs() < 1e-12);
        assert_eq!(r.any_days, 5);
        assert!((r.any_day - 0.6).abs() < 1e-12);
    }

    #[test]
    fn what_to_do_uses_the_setup_stop_and_sizes_by_risk() {
        let c = vec![100.0; 300];
        // The average is far below: the 4% stop applies; target 100 + 3 × 4 = 112.
        let t = todo(&c, 80.0, 1e6, Some(1e9)).unwrap();
        assert!((t.stop - 96.0).abs() < 1e-9);
        // ₹10 lakh at 0.6% risk = ₹6,000; each share risks 4 + 0.25 = 4.25: 1,411 shares.
        assert_eq!(t.shares, 1411);
        // The average just under the price is the stop.
        assert!((todo(&c, 98.0, 1e6, None).unwrap().stop - 98.0).abs() < 1e-9);
    }

    #[test]
    fn too_short_a_history_gives_no_lean() {
        assert!(lean(&walk(0.001, 3)[..200], None, None).is_none());
    }

    #[test]
    fn the_trade_is_replayed_by_hand() {
        // 200 flat days at 100: the 200-day average is 100, so the stop is the 4% floor, 96.
        let flat = vec![100.0; TREND_DAYS];
        let path = |after: &[f64]| {
            let mut c = flat.clone();
            c.extend_from_slice(after);
            c.resize(TREND_DAYS + HORIZON + 1, *after.last().unwrap());
            replay(&c)[TREND_DAYS - 1].unwrap()
        };
        let cost = signals::ROUND_TRIP_COST;
        // A big rise is kept: no target caps it; out after the month.
        let (net, stopped, hold) = path(&[105.0, 130.0]);
        assert!(
            !stopped && (net - (0.30 - cost)).abs() < 1e-12 && net == hold,
            "{net}"
        );
        // Down through the stop: sold at the close that broke it, before the later rise.
        let (net, stopped, hold) = path(&[99.0, 95.0, 120.0]);
        assert!(stopped && (net - (-0.05 - cost)).abs() < 1e-12, "{net}");
        // Holding the month instead rides the recovery.
        assert!((hold - (0.20 - cost)).abs() < 1e-12, "{hold}");
        // The month must have finished: the last days have no trade yet.
        let c: Vec<f64> = flat.iter().copied().chain([101.0; 5]).collect();
        assert!(replay(&c).iter().rev().take(HORIZON).all(Option::is_none));
    }

    #[test]
    fn the_trade_record_counts_wins_losses_and_the_ratio() {
        use State::*;
        let p = Some([For, For, For, Neutral]);
        let pats = vec![p, p, p, Some([Against, Against, For, Neutral])];
        // (with the stop, stopped, holding the month)
        let trades = vec![
            Some((0.10, false, 0.10)),
            Some((-0.04, true, 0.02)),
            Some((0.01, false, 0.01)),
            Some((-0.02, false, -0.02)),
        ];
        let r = trade_record(&pats, &trades, &[For, For, For, Neutral]).unwrap();
        assert_eq!(r.trades, 3);
        let s = &r.with_stop;
        assert!((s.profit_share - 2.0 / 3.0).abs() < 1e-12);
        assert!((s.avg_win - 0.055).abs() < 1e-12 && (s.avg_loss - 0.04).abs() < 1e-12);
        assert!((s.expected - 0.07 / 3.0).abs() < 1e-12);
        assert!((s.any_expected - 0.05 / 4.0).abs() < 1e-12);
        assert!((s.any_profit_share - 0.5).abs() < 1e-12);
        assert!((r.stop_share - 1.0 / 3.0).abs() < 1e-12);
        // Holding: all three in profit, no losers.
        assert!((r.hold.profit_share - 1.0).abs() < 1e-12 && r.hold.avg_loss == 0.0);
        assert!((r.hold.expected - 0.13 / 3.0).abs() < 1e-12);
    }
}
