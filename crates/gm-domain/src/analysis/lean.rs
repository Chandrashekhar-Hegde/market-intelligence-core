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

use super::{
    aftershock, impact, plain::KEEP_ABOVE, setup, signals, sizing, volatility::EWMA_LAMBDA,
};

/// Days in the trend's average (as `signals::trend_200d`).
pub const TREND_DAYS: usize = 200;
/// Momentum's look-back and the month it skips (as `signals::momentum_12_1`).
pub const MOMENTUM_DAYS: usize = 252;
pub const SKIP_DAYS: usize = 21;
/// How far ahead the record looks: a month of trading days.
pub const HORIZON: usize = 21;
/// "Usual" swing: the last three years of daily moves.
pub const USUAL_DAYS: usize = 750;
/// A big fall this recent still counts against buying: a month.
pub const SHOCK_DAYS: usize = 21;
/// Separate months a record needs before it is quoted; with fewer, days matching today's trend
/// and momentum only are used. Ten months already give a 95% range of about ±28 points.
pub const MIN_MONTHS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
}

/// What buying now would look like: the setup's stop and target rules, the book's risk per
/// trade, and the order's own impact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    /// Today's close: buy near it with a limit order.
    pub buy_near: f64,
    /// The 200-day average or 4% under the price, whichever is closer (`setup::MAX_STOP`).
    pub stop: f64,
    /// Three times the risk above the price (`setup::PARTIAL_R`).
    pub target: f64,
    /// The chance the target comes before the stop, from the last year's drift and swing
    /// (`sizing::target_first`).
    pub target_first: f64,
    /// For `capital`: shares, amount and loss at the stop, risking `sizing::RISK_NORMAL`.
    pub capital: f64,
    pub shares: u64,
    pub amount: f64,
    pub loss_at_stop: f64,
    /// How far the order moves the price (square-root law), when traded value is known.
    pub impact: Option<f64>,
}

/// `daily_value`: the median value traded a day, when known.
pub fn todo(
    closes: &[f64],
    flip_level: f64,
    capital: f64,
    daily_value: Option<f64>,
) -> Option<Todo> {
    let entry = *closes.last()?;
    let floor = entry * (1.0 - setup::MAX_STOP);
    let stop = if flip_level < entry {
        flip_level.max(floor)
    } else {
        floor
    };
    let target = entry + setup::PARTIAL_R * (entry - stop);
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
    Some(Todo {
        buy_near: entry,
        stop,
        target,
        target_first: sizing::target_first(entry, stop, target, mu, sigma),
        capital,
        shares: p.shares,
        amount: p.notional,
        loss_at_stop: p.loss_at_stop,
        impact: daily_value.and_then(|v| impact::impact(p.notional, v, sigma)),
    })
}

/// The four votes that have a history, on day t; None before there is enough history.
type Pattern = [State; 4];

fn patterns(closes: &[f64]) -> Vec<Option<Pattern>> {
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
        let storm = var.unwrap_or(0.0).sqrt() * KEEP_ABOVE > usual.sqrt();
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

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

/// The lean from the four historical votes and the news, with its reason.
fn decide(p: &Pattern, news: Option<i8>) -> (Action, &'static str) {
    let [trend, momentum, swings, fall] = *p;
    let up = trend == State::For && momentum == State::For;
    let down = trend == State::Against && momentum == State::Against;
    let calm = swings == State::For && fall != State::Against;
    let bad_news = news.is_some_and(|s| s < 0);
    if up && calm && !bad_news {
        (Action::BuyNow, "it is rising and calm")
    } else if down || (trend == State::Against && fall == State::Against) {
        (Action::Avoid, "it is falling")
    } else if up && bad_news {
        (Action::Wait, "it is rising, but today's news is bad")
    } else if up {
        (
            Action::Wait,
            "it is rising, but stormy after a fall or swinging more than usual",
        )
    } else {
        (
            Action::Wait,
            "the trend and the past year point different ways",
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
            words: word(momentum, "up over the past year", "down over the past year"),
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
                1 => "strong good news".into(),
                -1 => "strong bad news".into(),
                _ => "nothing strong".into(),
            },
        });
    }
    if let Some(p) = five_star {
        votes.push(Vote {
            name: "5-Star".into(),
            state: if p { State::For } else { State::Neutral },
            words: if p {
                "the checklist passes".into()
            } else {
                "the checklist doesn't pass".into()
            },
        });
    }
    let (action, why) = decide(&today, news);
    let lead = match action {
        Action::BuyNow => "Leaning buy now",
        Action::Wait => "Wait",
        Action::Avoid => "Avoid for now",
    };
    let headline = match &rec {
        Some(r) => format!(
            "{lead}: {why}. On {} past days with the same {}, {} rose more than costs within a month (any day: {}). Not a proven edge.",
            r.days,
            r.matched,
            pct(r.rose),
            pct(r.any_day)
        ),
        None => format!("{lead}: {why}. Not a proven edge."),
    };
    Some(Lean {
        action,
        headline,
        votes,
        record: rec,
        flip_level,
        proven: false,
    })
}

#[cfg(test)]
mod tests {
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
    fn a_steady_rise_leans_buy_and_a_steady_fall_leans_avoid() {
        let up = lean(&walk(0.002, 1), Some(0), None).unwrap();
        assert_eq!(up.action, Action::BuyNow, "{}", up.headline);
        assert!(up.headline.contains("Not a proven edge"));
        assert!(up.record.as_ref().unwrap().days > 100);
        let down = lean(&walk(-0.002, 2), None, None).unwrap();
        assert_eq!(down.action, Action::Avoid, "{}", down.headline);
        // Bad news holds a rising share back to Wait.
        assert_eq!(
            lean(&walk(0.002, 1), Some(-1), None).unwrap().action,
            Action::Wait
        );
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
    fn what_to_do_uses_the_setup_stop_and_a_three_times_target() {
        let c = vec![100.0; 300];
        // The average is far below: the 4% stop applies; target 100 + 3 × 4 = 112.
        let t = todo(&c, 80.0, 1e6, Some(1e9)).unwrap();
        assert!((t.stop - 96.0).abs() < 1e-9 && (t.target - 112.0).abs() < 1e-9);
        // ₹10 lakh at 0.6% risk = ₹6,000; each share risks 4 + 0.25 = 4.25: 1,411 shares.
        assert_eq!(t.shares, 1411);
        // No drift: in log prices, ln(100/96) / ln(112/96) = 0.265.
        let expect = (100f64 / 96.0).ln() / (112f64 / 96.0).ln();
        assert!((t.target_first - expect).abs() < 1e-9, "{}", t.target_first);
        // The average just under the price is the stop.
        assert!((todo(&c, 98.0, 1e6, None).unwrap().stop - 98.0).abs() < 1e-9);
    }

    #[test]
    fn too_short_a_history_gives_no_lean() {
        assert!(lean(&walk(0.001, 3)[..200], None, None).is_none());
    }
}
