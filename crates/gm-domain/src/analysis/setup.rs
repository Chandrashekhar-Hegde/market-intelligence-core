//! The partner's "5-Star Setup" (R. Magajikondi, *The Power of One Setup*) as rules a computer can
//! check, and the trade it leads to, played out bar by bar (#229, #230).
//!
//! The book reads charts by eye. Each of its ideas becomes a number here, fixed before any test
//! (docs/CHART-TO-QUANT.md has the page for each):
//! - **trend:** the close above its 50- and 200-day EMAs;
//! - **base:** the highest high of the last 170 sessions was made 80 or more sessions ago (a
//!   4–8 month base under one resistance), and the deepest low since is at most 25% below it;
//! - **tight right side:** the last 10 sessions' average daily range no wider than the base's
//!   (volatility contraction; the tightest third of NSE's breakouts);
//! - **a mother candle and its inside bar** in those 10 sessions, or the resistance touched
//!   twice;
//! - **quiet selling:** more volume on up days than on down days inside the base;
//! - **entry:** the next open after a close above the resistance; **stop:** the right side's
//!   low, never more than 4% below the entry.
//!
//! Exits: the book's (half at 3R, stop to breakeven after +3.5%, the rest on a close below the
//! 10-day EMA), the call's (+10% within two days, else a close below the 10-day average), and
//! fixed targets of R times the risk. With no edge, a fixed 1:R trade wins 1/(1+R) of the time
//! (a driftless random walk's chance of reaching +R before −1, the gambler's ruin); the setup
//! is worth something only if it beats that after costs.
use serde::{Deserialize, Serialize};

use crate::indicators::{ema_series, sma_series};

/// One day's prices, adjusted for splits and bonuses so the series is continuous.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ohlcv {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

/// The book's trend filter: price above the 50- and 200-day EMAs.
pub const TREND_FAST: usize = 50;
pub const TREND_SLOW: usize = 200;
/// A base of 4–8 months: 80–170 sessions.
pub const BASE_MIN: usize = 80;
pub const BASE_MAX: usize = 170;
/// "Shallow": the base's deepest low at most 25% under its high.
pub const MAX_DEPTH: f64 = 0.25;
/// The right side of the base: its last two weeks.
pub const RIGHT_SIDE: usize = 10;
/// "Tight": the right side's average daily range no wider than the base's. Set from frequency,
/// not returns: the tightest third of all 2,888 first breakouts on liquid NSE listings
/// (2016–26) are at or under 1.02 (median 1.12; the first guess, 0.6, held for 10 of them).
pub const TIGHT_RATIO: f64 = 1.0;
/// A mother candle: a green body at least 1.5 times the average body of the 50 days before it.
pub const MOTHER_BODY: f64 = 1.5;
pub const BODY_AVG: usize = 50;
/// A touch of resistance: a high within 1% of it, at least 10 sessions after the last touch.
pub const TOUCH_BAND: f64 = 0.01;
pub const TOUCH_GAP: usize = 10;
/// The book's widest stop: 4% under the entry.
pub const MAX_STOP: f64 = 0.04;
/// The book: move the stop to the entry once the trade is up 3–4% (the middle, 3.5%).
pub const BREAKEVEN_AT: f64 = 0.035;
/// The book: sell half at three times the risk.
pub const PARTIAL_R: f64 = 3.0;
/// The book trails the rest on the 10-day EMA; the call on the 10-day average.
pub const TRAIL: usize = 10;
/// The call: book a 10% gain made within two days.
pub const QUICK_GAIN: f64 = 0.10;
pub const QUICK_DAYS: usize = 2;
/// A trade still open after a year is closed at that day's close.
pub const MAX_HOLD: usize = 250;
/// Delivery round trip on NSE (brokerage-free broker): STT 0.1% each way, stamp duty, exchange
/// and SEBI fees, GST, DP charge and the spread, as in `plain.rs`'s costs, about 0.25%.
pub const COST: f64 = super::signals::ROUND_TRIP_COST;

/// The checklist at one day's close, each item with its number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub above_trend: bool,
    /// Sessions since the base's high.
    pub base_days: usize,
    pub resistance: f64,
    /// Deepest low since the base's high, as a fall from it.
    pub depth: f64,
    /// Close over the resistance, minus 1 (above 0 is a breakout).
    pub from_resistance: f64,
    /// Right side's average daily range over the base's.
    pub tightness: f64,
    /// Low of the mother candle followed by an inside bar, if one formed on the right side.
    pub mother_low: Option<f64>,
    pub touches: usize,
    /// Up-day volume over down-day volume inside the base.
    pub volume_ratio: f64,
    /// Where the stop goes: the right side's low.
    pub stop: f64,
    /// Every item holds (the breakout itself is `from_resistance > 0`).
    pub passes: bool,
}

impl Check {
    /// The checklist items that don't hold, in plain words (empty when it `passes`).
    pub fn missing(&self) -> Vec<&'static str> {
        [
            (self.above_trend, "price above its 50- and 200-day averages"),
            (self.depth <= MAX_DEPTH, "a base that fell 25% or less"),
            (self.tightness <= TIGHT_RATIO, "quieter days lately"),
            (
                self.mother_low.is_some() || self.touches >= 2,
                "a second test of the high, or a quiet inside day",
            ),
            (
                self.volume_ratio > 1.0,
                "more volume on up days than down days",
            ),
        ]
        .into_iter()
        .filter(|(ok, _)| !ok)
        .map(|(_, what)| what)
        .collect()
    }
}

/// The checklist at the close of day `t`, using only days up to `t`. None until there is
/// enough history (`BASE_MAX` + `TREND_SLOW` sessions) or when there is no base under a
/// resistance made 80+ sessions ago.
pub fn check(bars: &[Ohlcv], ema_fast: &[f64], ema_slow: &[f64], t: usize) -> Option<Check> {
    if t < BASE_MAX.max(TREND_SLOW) || t >= bars.len() {
        return None;
    }
    let from = t - BASE_MAX;
    let h = (from..t).max_by(|&a, &b| bars[a].high.total_cmp(&bars[b].high))?;
    let base_days = t - h;
    if base_days < BASE_MIN {
        return None;
    }
    let resistance = bars[h].high;
    let base = &bars[h..t];
    let low = base.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
    let range = |d: usize| {
        let prev = bars[d - 1].close;
        bars[d].high.max(prev) - bars[d].low.min(prev)
    };
    let mean_range = |a: usize, b: usize| (a..b).map(range).sum::<f64>() / (b - a) as f64;
    let tightness = mean_range(t - RIGHT_SIDE, t) / mean_range(h.max(1), t);
    let body = |d: usize| (bars[d].close - bars[d].open).abs();
    let mother_low = (t - RIGHT_SIDE..t - 1).rev().find_map(|m| {
        let avg = (m.saturating_sub(BODY_AVG)..m).map(body).sum::<f64>() / BODY_AVG as f64;
        let inside = bars[m + 1].high <= bars[m].high && bars[m + 1].low >= bars[m].low;
        (bars[m].close > bars[m].open && body(m) >= MOTHER_BODY * avg && inside)
            .then_some(bars[m].low)
    });
    let mut touches = 1;
    let mut last = h;
    for (d, b) in bars.iter().enumerate().take(t).skip(h + 1) {
        if b.high >= resistance * (1.0 - TOUCH_BAND) && d - last >= TOUCH_GAP {
            touches += 1;
            last = d;
        }
    }
    let (mut up, mut down) = (0.0, 0.0);
    for d in h.max(1)..t {
        if bars[d].close > bars[d - 1].close {
            up += bars[d].volume;
        } else if bars[d].close < bars[d - 1].close {
            down += bars[d].volume;
        }
    }
    let volume_ratio = if down > 0.0 { up / down } else { f64::INFINITY };
    let close = bars[t].close;
    let above_trend = close > ema_fast[t] && close > ema_slow[t];
    let depth = 1.0 - low / resistance;
    let stop = bars[t + 1 - RIGHT_SIDE..=t]
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, f64::min);
    Some(Check {
        above_trend,
        base_days,
        resistance,
        depth,
        from_resistance: close / resistance - 1.0,
        tightness,
        mother_low,
        touches,
        volume_ratio,
        stop,
        passes: above_trend
            && depth <= MAX_DEPTH
            && tightness <= TIGHT_RATIO
            && (mother_low.is_some() || touches >= 2)
            && volume_ratio > 1.0,
    })
}

/// Days whose close first broke above a base's resistance, with the checklist at that close
/// (`passes` says whether every item held; the study also varies single items). The trade
/// enters at the next day's open.
pub fn breakouts(bars: &[Ohlcv]) -> Vec<(usize, Check)> {
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let (fast, slow) = (
        ema_series(&closes, TREND_FAST),
        ema_series(&closes, TREND_SLOW),
    );
    let mut out: Vec<(usize, Check)> = Vec::new();
    for t in 0..bars.len().saturating_sub(1) {
        let Some(c) = check(bars, &fast, &slow, t) else {
            continue;
        };
        let fresh = out
            .last()
            .is_none_or(|(_, prev)| prev.resistance != c.resistance);
        if c.from_resistance > 0.0 && fresh {
            out.push((t, c));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// The book: half at 3R, stop to breakeven after +3.5%, the rest on a close under the
    /// 10-day EMA.
    Book,
    /// The call: +10% within two days, else a close under the 10-day average.
    Quick,
    /// A target of R times the risk, or the stop, whichever comes first.
    Fixed(f64),
}

/// One trade, after costs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Trade {
    /// Return on the money put in, after `COST`.
    pub ret: f64,
    /// The same in multiples of the risk taken (entry minus stop).
    pub r: f64,
    /// The stop's distance under the entry, as a share of it.
    pub risk: f64,
    pub days: usize,
    /// Reached +1R before the first stop: a breakout that didn't fail at once.
    pub reached_1r: bool,
}

/// Plays a trade bought at `bars[entry].open` with its stop at `stop_level` (lifted to at
/// most `MAX_STOP` under the entry), day by day. A gap through the stop or target fills at
/// the open; a day that touches both counts as the stop (the cautious reading of daily bars).
/// None when the open is already at or under the stop.
pub fn simulate(bars: &[Ohlcv], entry: usize, stop_level: f64, exit: Exit) -> Option<Trade> {
    let price = bars.get(entry)?.open;
    let mut stop = stop_level.max(price * (1.0 - MAX_STOP));
    if stop >= price {
        return None;
    }
    let risk = price - stop;
    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
    let trail = match exit {
        Exit::Book => ema_series(&closes, TRAIL),
        _ => sma_series(&closes, TRAIL),
    };
    let target = match exit {
        Exit::Book => price + PARTIAL_R * risk,
        Exit::Quick => price * (1.0 + QUICK_GAIN),
        Exit::Fixed(k) => price + k * risk,
    };
    let (mut held, mut gross, mut reached_1r) = (1.0_f64, 0.0, false);
    let mut sell = |share: f64, at: f64, held: &mut f64| {
        gross += share * (at / price - 1.0);
        *held -= share;
    };
    let last = (entry + MAX_HOLD).min(bars.len() - 1);
    let mut d = entry;
    loop {
        let b = bars[d];
        if b.open <= stop || b.low <= stop {
            sell(held, b.open.min(stop), &mut held);
            break;
        }
        reached_1r |= b.high >= price + risk;
        let target_live = match exit {
            Exit::Book => held > 0.75,
            Exit::Quick => d - entry < QUICK_DAYS,
            Exit::Fixed(_) => true,
        };
        if target_live && b.high >= target {
            let share = if exit == Exit::Book { 0.5 } else { held };
            sell(share, b.open.max(target), &mut held);
            if held <= 0.0 {
                break;
            }
        }
        if exit == Exit::Book && b.high >= price * (1.0 + BREAKEVEN_AT) {
            stop = stop.max(price);
        }
        if d >= last {
            sell(held, b.close, &mut held);
            break;
        }
        // A close under the trail sells the rest at the next open.
        if !matches!(exit, Exit::Fixed(_)) && d > entry && b.close < trail[d] {
            d += 1;
            sell(held, bars[d].open, &mut held);
            break;
        }
        d += 1;
    }
    let ret = gross - COST;
    Some(Trade {
        ret,
        r: ret / (risk / price),
        risk: risk / price,
        days: d - entry,
        reached_1r,
    })
}

/// The chance that a fair game reaches +R before −1: the win rate a 1:R trade has with no
/// edge (the gambler's ruin for a driftless random walk; optional stopping).
pub fn no_edge_win(r: f64) -> f64 {
    1.0 / (1.0 + r)
}

/// The win rate a 1:R trade needs to break even after a cost of `cost_r` (cost in units of the
/// risk): p·R − (1−p) − cost = 0.
pub fn breakeven_win(r: f64, cost_r: f64) -> f64 {
    (1.0 + cost_r) / (1.0 + r)
}

/// Bailey & López de Prado (2014): the chance that a Sharpe ratio `sr` (per trade, from `n`
/// trades with skew `skew` and kurtosis `kurt`) beats the best of `trials` tries of pure luck,
/// whose Sharpe ratios vary by `var_trials`. 0.95 or more is a finding; under 0.5, luck explains it.
pub fn deflated_sharpe(
    sr: f64,
    n: usize,
    skew: f64,
    kurt: f64,
    trials: usize,
    var_trials: f64,
) -> f64 {
    use statrs::distribution::{ContinuousCDF, Normal};
    let z = Normal::new(0.0, 1.0).expect("normal");
    // Euler–Mascheroni: the expected maximum of `trials` normals.
    // CI's newer clippy knows std's EULER_GAMMA; this toolchain (1.96) may not have it.
    #[allow(clippy::approx_constant, unknown_lints)]
    const EULER_GAMMA: f64 = 0.577_215_664_901_532_9;
    let sr0 = if trials > 1 {
        let k = trials as f64;
        var_trials.max(0.0).sqrt()
            * ((1.0 - EULER_GAMMA) * z.inverse_cdf(1.0 - 1.0 / k)
                + EULER_GAMMA * z.inverse_cdf(1.0 - 1.0 / (k * std::f64::consts::E)))
    } else {
        0.0
    };
    let denom = (1.0 - skew * sr + (kurt - 1.0) / 4.0 * sr * sr)
        .max(1e-12)
        .sqrt();
    z.cdf((sr - sr0) * ((n.max(2) - 1) as f64).sqrt() / denom)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_names_each_failed_item_and_nothing_when_it_passes() {
        let mut c = Check {
            above_trend: true,
            base_days: 100,
            resistance: 100.0,
            depth: 0.1,
            from_resistance: -0.02,
            tightness: 0.5,
            mother_low: None,
            touches: 2,
            volume_ratio: 1.3,
            stop: 95.0,
            passes: true,
        };
        assert!(c.missing().is_empty());
        c.volume_ratio = 0.9;
        assert_eq!(c.missing(), ["more volume on up days than down days"]);
    }
    use rand::SeedableRng;
    use rand_chacha::ChaCha8Rng;
    use rand_distr::{Distribution, StandardUniform};

    fn bar(o: f64, h: f64, l: f64, c: f64, v: f64) -> Ohlcv {
        Ohlcv {
            open: o,
            high: h,
            low: l,
            close: c,
            volume: v,
        }
    }

    /// A driftless random walk, each day made of many small steps so its high and low are real.
    fn walk(days: usize, seed: u64) -> Vec<Ohlcv> {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let mut p: f64 = 100.0;
        (0..days)
            .map(|_| {
                let o = p;
                let (mut h, mut l) = (p, p);
                for _ in 0..50 {
                    let u: f64 = StandardUniform.sample(&mut rng);
                    p *= (u - 0.5) * 0.004 + 1.0;
                    h = h.max(p);
                    l = l.min(p);
                }
                bar(o, h, l, p, 1.0)
            })
            .collect()
    }

    /// Known truth: with no edge a 1:R trade wins 1/(1+R) of the time. Costs off, stops at
    /// 3% (inside the 4% cap), entries every 20 days on long driftless walks.
    #[test]
    fn with_no_edge_a_1_to_r_trade_wins_one_in_r_plus_one() {
        for r in [1.0, 2.0, 3.0] {
            let (mut wins, mut n) = (0, 0);
            for seed in 0..40 {
                let bars = walk(3_000, seed);
                for e in (0..2_700).step_by(20) {
                    let stop = bars[e].open * 0.97;
                    let t = simulate(&bars, e, stop, Exit::Fixed(r)).unwrap();
                    if t.days < MAX_HOLD && t.r > -1.0 + 0.5 {
                        wins += 1;
                    }
                    n += 1;
                }
            }
            let p = wins as f64 / n as f64;
            let se = (no_edge_win(r) * (1.0 - no_edge_win(r)) / n as f64).sqrt();
            assert!(
                (p - no_edge_win(r)).abs() < 4.0 * se + 0.02,
                "1:{r}: won {p:.3}, no edge says {:.3} (n {n})",
                no_edge_win(r)
            );
        }
    }

    #[test]
    fn fills_follow_the_bars_and_costs_come_off() {
        let flat = bar(100.0, 100.5, 99.5, 100.0, 1.0);
        // Target 1:2 with a 2% stop: hit on day 3 at 104.
        let mut bars = vec![flat, flat, bar(100.0, 104.5, 99.0, 104.0, 1.0)];
        let t = simulate(&bars, 0, 98.0, Exit::Fixed(2.0)).unwrap();
        assert!((t.ret - (0.04 - COST)).abs() < 1e-12, "{t:?}");
        assert!((t.r - (0.04 - COST) / 0.02).abs() < 1e-9);
        assert_eq!(t.days, 2);
        // A gap under the stop fills at the open, not at the stop.
        bars[2] = bar(95.0, 96.0, 94.0, 95.0, 1.0);
        let t = simulate(&bars, 0, 98.0, Exit::Fixed(2.0)).unwrap();
        assert!((t.ret - (-0.05 - COST)).abs() < 1e-12);
        // A stop wider than 4% is lifted to 4%.
        let t = simulate(&bars, 0, 90.0, Exit::Fixed(2.0)).unwrap();
        assert!((t.risk - MAX_STOP).abs() < 1e-12);
        // An open already under the stop: no trade.
        assert!(simulate(&bars, 0, 100.0, Exit::Fixed(2.0)).is_none());
    }

    /// The book's exit: half at 3R, then the stop at breakeven, so the rest can't lose.
    #[test]
    fn the_books_exit_banks_half_and_cannot_lose_the_rest() {
        let flat = bar(100.0, 100.5, 99.5, 100.0, 1.0);
        let mut bars = vec![flat; 20];
        // Up 9% (3R on a 3% stop), then back down through the entry.
        bars.push(bar(100.0, 109.5, 100.0, 109.0, 1.0));
        bars.push(bar(109.0, 109.0, 99.0, 99.5, 1.0));
        let t = simulate(&bars, 20, 97.0, Exit::Book).unwrap();
        // Half at 109, half stopped at breakeven 100.
        assert!((t.ret - (0.5 * 0.09 - COST)).abs() < 1e-12, "{t:?}");
        assert!(t.reached_1r);
    }

    /// A base built by hand: a high, a shallow pullback with more volume on up days, a tight
    /// right side, then a close above the high. Trend EMAs are passed in as below the price.
    #[test]
    fn a_textbook_base_passes_and_its_breakout_is_found() {
        let mut bars = Vec::new();
        for i in 0..200 {
            let p = 50.0 + i as f64 * 0.25;
            bars.push(bar(p, p + 1.0, p - 1.0, p + 0.2, 1.0));
        }
        // The base's high (at ~100), then 120 sessions between 85 and 99.
        bars.push(bar(99.0, 101.0, 98.0, 99.0, 1.0));
        for i in 0..120 {
            let wave = (i as f64 / 8.0).sin();
            let c = 92.0 + 5.0 * wave;
            let up = wave > 0.0;
            bars.push(bar(
                c - 0.5,
                c + 1.5,
                c - 1.5,
                c,
                if up { 3.0 } else { 1.0 },
            ));
        }
        // Tight right side just under the high, then the breakout close.
        for _ in 0..8 {
            bars.push(bar(99.5, 99.9, 99.2, 99.6, 1.0));
        }
        // The mother candle (a big green body) and its inside bar.
        bars.push(bar(98.8, 100.0, 98.7, 99.9, 1.0));
        bars.push(bar(99.6, 99.9, 99.0, 99.7, 1.0));
        bars.push(bar(99.8, 102.0, 99.7, 101.5, 4.0));
        bars.push(bar(101.5, 102.5, 101.0, 102.0, 2.0));
        let t = bars.len() - 2;
        let low = vec![0.0; bars.len()];
        let c = check(&bars, &low, &low, t).unwrap();
        assert!(c.passes, "{c:?}");
        assert!(c.from_resistance > 0.0 && c.depth < MAX_DEPTH && c.tightness < TIGHT_RATIO);
        assert!(c.base_days >= BASE_MIN && c.volume_ratio > 1.0);
        assert_eq!(c.mother_low, Some(98.7));
        assert!((c.stop - 98.7).abs() < 1e-12);
    }

    #[test]
    fn deflated_sharpe_needs_more_as_more_is_tried() {
        // One try, normal returns: the probabilistic Sharpe ratio Φ(0.1·√100/√1.005).
        let one = deflated_sharpe(0.1, 101, 0.0, 3.0, 1, 0.0);
        assert!((one - 0.8407).abs() < 1e-3, "{one}");
        let many = deflated_sharpe(0.1, 101, 0.0, 3.0, 50, 0.01);
        assert!(many < one && many < 0.5, "{many}");
        assert!((breakeven_win(3.0, 0.0) - 0.25).abs() < 1e-12);
    }
}
