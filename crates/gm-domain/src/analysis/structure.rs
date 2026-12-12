//! Multi-timeframe market structure (0.30): the rules of `docs/CHART-TO-QUANT.md` §21, fixed on
//! 12 Dec 2026 before they were tested (`bin/structure`).
//!
//! - **Swings:** a bar whose high (low) is the highest (lowest) of `SIDE` bars either side
//!   (`indicators::swings`); known only `SIDE` bars later.
//! - **Trend** (higher timeframe): the last two known swing highs and lows rising (up) or
//!   falling (down); otherwise none.
//! - **Zones:** when a higher-timeframe close breaks the last known swing high, the last
//!   down-candle since the last known swing low is a demand zone (its low to the top of its
//!   body), live until a close below its low. Supply is the mirror. The 3 newest of each side
//!   count.
//! - **Entry:** the higher timeframe trends one way, a lower-timeframe bar traded into a live zone
//!   of that side within the last `TOUCH_BARS` bars, and a lower-timeframe close breaks the last
//!   known lower-timeframe swing that way. In at that close; the stop at the last known
//!   lower-timeframe swing beyond it.
//! - **Exits:** a target at `m` times the risk; optionally half out at 1:1 (the stop unchanged);
//!   the stop first when a bar reaches both (the cautious reading); out at the time limit.

use crate::indicators::swings;

/// Bars either side that make a swing.
pub const SIDE: usize = 2;
/// A zone touch counts for this many lower-timeframe bars.
pub const TOUCH_BARS: usize = 24;
/// Zones kept per side.
pub const ZONES: usize = 3;

/// One candle: its start and end (Unix seconds, end exclusive) and prices.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candle {
    pub t: i64,
    pub end: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// Consecutive candles with the same `key` merged into one (e.g. hours into days or 4-hour
/// blocks, 5 minutes into 15).
pub fn resample(c: &[Candle], key: impl Fn(i64) -> i64) -> Vec<Candle> {
    let mut out: Vec<Candle> = Vec::new();
    let mut last_key = None;
    for x in c {
        let k = key(x.t);
        match out.last_mut() {
            Some(o) if last_key == Some(k) => {
                o.high = o.high.max(x.high);
                o.low = o.low.min(x.low);
                o.close = x.close;
                o.end = x.end;
            }
            _ => out.push(*x),
        }
        last_key = Some(k);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    Up,
    Down,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Long,
    Short,
}

/// A series' swing highs and lows (indices), found once.
pub struct Swings {
    pub highs: Vec<usize>,
    pub lows: Vec<usize>,
}

impl Swings {
    pub fn of(c: &[Candle]) -> Self {
        let high: Vec<f64> = c.iter().map(|x| x.high).collect();
        let low: Vec<f64> = c.iter().map(|x| x.low).collect();
        let (highs, lows) = swings(&high, &low, SIDE);
        Self { highs, lows }
    }

    /// The last swing high (low) known at bar `k`, newest first.
    fn known(list: &[usize], k: usize) -> impl Iterator<Item = usize> + '_ {
        list.iter().rev().copied().filter(move |i| i + SIDE <= k)
    }
}

/// The trend at bar `k` from the two last known swing highs and lows.
pub fn trend_at(c: &[Candle], s: &Swings, k: usize) -> Trend {
    let h: Vec<f64> = Swings::known(&s.highs, k)
        .take(2)
        .map(|i| c[i].high)
        .collect();
    let l: Vec<f64> = Swings::known(&s.lows, k)
        .take(2)
        .map(|i| c[i].low)
        .collect();
    if h.len() < 2 || l.len() < 2 {
        return Trend::None;
    }
    if h[0] > h[1] && l[0] > l[1] {
        Trend::Up
    } else if h[0] < h[1] && l[0] < l[1] {
        Trend::Down
    } else {
        Trend::None
    }
}

/// A supply or demand zone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zone {
    pub low: f64,
    pub high: f64,
    pub demand: bool,
}

/// The live zones after each bar, walking the series once.
pub fn zones(c: &[Candle], s: &Swings) -> Vec<Vec<Zone>> {
    let mut live: Vec<Zone> = Vec::new();
    let mut used_high = None;
    let mut used_low = None;
    let mut out = Vec::with_capacity(c.len());
    for k in 0..c.len() {
        let close = c[k].close;
        live.retain(|z| {
            if z.demand {
                close >= z.low
            } else {
                close <= z.high
            }
        });
        let last_high = Swings::known(&s.highs, k).next();
        let last_low = Swings::known(&s.lows, k).next();
        // A fresh break above the last known swing high: demand at the last down-candle since
        // the last known swing low.
        if let (Some(h), Some(l)) = (last_high, last_low)
            && close > c[h].high
            && used_high != Some(h)
        {
            used_high = Some(h);
            if let Some(j) = (l..k).rev().find(|&j| c[j].close < c[j].open) {
                live.push(Zone {
                    low: c[j].low,
                    high: c[j].open.max(c[j].close),
                    demand: true,
                });
            }
        }
        if let (Some(h), Some(l)) = (last_high, last_low)
            && close < c[l].low
            && used_low != Some(l)
        {
            used_low = Some(l);
            if let Some(j) = (h..k).rev().find(|&j| c[j].close > c[j].open) {
                live.push(Zone {
                    low: c[j].open.min(c[j].close),
                    high: c[j].high,
                    demand: false,
                });
            }
        }
        for demand in [true, false] {
            let n = live.iter().filter(|z| z.demand == demand).count();
            if n > ZONES {
                let mut drop = n - ZONES;
                live.retain(|z| {
                    if z.demand == demand && drop > 0 {
                        drop -= 1;
                        false
                    } else {
                        true
                    }
                });
            }
        }
        out.push(live.clone());
    }
    out
}

/// The higher timeframe, read once: its candles, trend and live zones after each.
pub struct Higher {
    pub c: Vec<Candle>,
    pub trend: Vec<Trend>,
    pub zones: Vec<Vec<Zone>>,
}

impl Higher {
    pub fn of(c: Vec<Candle>) -> Self {
        let s = Swings::of(&c);
        let trend = (0..c.len()).map(|k| trend_at(&c, &s, k)).collect();
        let zones = zones(&c, &s);
        Self { c, trend, zones }
    }

    /// The last higher-timeframe candle closed by `time` (its end at or before it).
    pub fn closed_by(&self, time: i64) -> Option<usize> {
        self.c.partition_point(|x| x.end <= time).checked_sub(1)
    }
}

/// A trade the rules took: where, which way, in at, and the stop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    pub i: usize,
    pub side: Side,
    pub entry: f64,
    pub stop: f64,
}

/// Every lower-timeframe setup (at most one open at a time is the caller's rule).
pub fn setups(low: &[Candle], high: &Higher) -> Vec<Setup> {
    let s = Swings::of(low);
    let mut out = Vec::new();
    for k in 1..low.len() {
        let Some(h) = high.closed_by(low[k].end) else {
            continue;
        };
        let side = match high.trend[h] {
            Trend::Up => Side::Long,
            Trend::Down => Side::Short,
            Trend::None => continue,
        };
        let demand = side == Side::Long;
        let touched = low[k.saturating_sub(TOUCH_BARS)..=k].iter().any(|b| {
            high.zones[h]
                .iter()
                .any(|z| z.demand == demand && b.low <= z.high && b.high >= z.low)
        });
        if !touched {
            continue;
        }
        let (c, prev) = (low[k].close, low[k - 1].close);
        let (Some(sh), Some(sl)) = (
            Swings::known(&s.highs, k).next(),
            Swings::known(&s.lows, k).next(),
        ) else {
            continue;
        };
        let setup = match side {
            Side::Long if c > low[sh].high && prev <= low[sh].high && low[sl].low < c => Setup {
                i: k,
                side,
                entry: c,
                stop: low[sl].low,
            },
            Side::Short if c < low[sl].low && prev >= low[sl].low && low[sh].high > c => Setup {
                i: k,
                side,
                entry: c,
                stop: low[sh].high,
            },
            _ => continue,
        };
        out.push(setup);
    }
    out
}

/// How the trade is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Manage {
    /// All out at the target.
    All,
    /// Half out at 1:1, the rest at the target, the stop unchanged (the trader's way).
    HalfAtOne,
}

/// A trade's result: the return after costs (a share of the entry) and in multiples of the risk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub ret: f64,
    pub r: f64,
    pub exit_i: usize,
}

/// Follows a setup bar by bar to the target `m` × risk, the stop, or bar `last` (the time limit),
/// whichever comes first. A bar reaching both stop and target counts as stopped; a gap past the
/// stop is taken in full.
pub fn follow(low: &[Candle], s: &Setup, m: f64, how: Manage, last: usize, cost: f64) -> Outcome {
    let dir = if s.side == Side::Long { 1.0 } else { -1.0 };
    let risk = (s.entry - s.stop).abs();
    let one = s.entry + dir * risk;
    let target = s.entry + dir * m * risk;
    let (mut half, mut exit_i) = (None::<f64>, s.i);
    let mut rest = None::<f64>;
    let reach = |b: &Candle, level: f64| {
        if dir > 0.0 {
            b.high >= level
        } else {
            b.low <= level
        }
    };
    let past_stop = |b: &Candle| {
        if dir > 0.0 {
            b.low <= s.stop
        } else {
            b.high >= s.stop
        }
    };
    for (k, b) in low.iter().enumerate().take(last + 1).skip(s.i + 1) {
        exit_i = k;
        if past_stop(b) {
            let fill = if dir > 0.0 {
                s.stop.min(b.open)
            } else {
                s.stop.max(b.open)
            };
            rest = Some(fill);
            half.get_or_insert(fill);
            break;
        }
        if how == Manage::HalfAtOne && half.is_none() && reach(b, one) {
            half = Some(one);
        }
        if reach(b, target) {
            rest = Some(target);
            half.get_or_insert(target);
            break;
        }
    }
    let end = low[exit_i.min(low.len() - 1)].close;
    let rest = rest.unwrap_or(end);
    let exit = match how {
        Manage::All => rest,
        Manage::HalfAtOne => 0.5 * half.unwrap_or(rest) + 0.5 * rest,
    };
    let move_ = dir * (exit - s.entry);
    Outcome {
        ret: move_ / s.entry - cost,
        r: if risk > 0.0 { move_ / risk } else { 0.0 },
        exit_i,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(t: i64, o: f64, h: f64, l: f64, cl: f64) -> Candle {
        Candle {
            t,
            end: t + 1,
            open: o,
            high: h,
            low: l,
            close: cl,
        }
    }

    /// A zigzag staircase: up legs of 3, pullbacks of 2, each leg higher.
    fn staircase(n: usize, up: bool) -> Vec<Candle> {
        let mut p = 100.0;
        (0..n)
            .map(|k| {
                let step = if k % 5 < 3 { 1.0 } else { -0.6 };
                let step = if up { step } else { -step };
                let o = p;
                p += step;
                // Distinct wicks, so neighbouring bars never tie (a tie makes twin swings).
                if p > o {
                    c(k as i64, o, p + 0.1, o - 0.05, p)
                } else {
                    c(k as i64, o, o + 0.05, p - 0.1, p)
                }
            })
            .collect()
    }

    #[test]
    fn a_staircase_up_is_an_uptrend_and_down_is_a_downtrend() {
        let up = staircase(40, true);
        let s = Swings::of(&up);
        assert_eq!(trend_at(&up, &s, 39), Trend::Up);
        let down = staircase(40, false);
        let s = Swings::of(&down);
        assert_eq!(trend_at(&down, &s, 39), Trend::Down);
        // Too early to know two swings either way.
        assert_eq!(trend_at(&up, &Swings::of(&up), 3), Trend::None);
    }

    #[test]
    fn a_break_makes_a_demand_zone_that_dies_when_closed_through() {
        let mut up = staircase(40, true);
        let z = zones(&up, &Swings::of(&up));
        let live = z.last().unwrap();
        assert!(live.iter().any(|z| z.demand), "{live:?}");
        assert!(live.iter().filter(|z| z.demand).count() <= ZONES);
        // A close far below every zone kills them all.
        let t = up.len() as i64;
        up.push(c(t, 50.0, 50.5, 40.0, 41.0));
        let z = zones(&up, &Swings::of(&up));
        assert!(z.last().unwrap().iter().all(|z| !z.demand));
    }

    #[test]
    fn resampling_keeps_the_open_extremes_and_close() {
        let h = vec![
            c(0, 10.0, 12.0, 9.0, 11.0),
            c(1, 11.0, 13.0, 10.5, 12.5),
            c(2, 12.5, 12.6, 8.0, 9.0),
        ];
        let d = resample(&h, |t| t / 2);
        assert_eq!(d.len(), 2);
        assert_eq!(
            (d[0].open, d[0].high, d[0].low, d[0].close, d[0].end),
            (10.0, 13.0, 9.0, 12.5, 2)
        );
    }

    #[test]
    fn trades_stop_reach_the_target_or_take_half_at_one() {
        // Long at 100, stop 98 (risk 2): 1:2 target is 104.
        let s = Setup {
            i: 0,
            side: Side::Long,
            entry: 100.0,
            stop: 98.0,
        };
        let win = vec![
            c(0, 100.0, 100.0, 100.0, 100.0),
            c(1, 100.0, 102.5, 99.0, 102.0),
            c(2, 102.0, 104.5, 101.0, 104.0),
        ];
        let o = follow(&win, &s, 2.0, Manage::All, 9, 0.0);
        assert_eq!((o.r, o.exit_i), (2.0, 2));
        // The trader's way: half at 102 (1R), half at 104 (2R): 1.5R.
        let o = follow(&win, &s, 2.0, Manage::HalfAtOne, 9, 0.0);
        assert!((o.r - 1.5).abs() < 1e-12, "{o:?}");
        // Stopped: a gap below the stop is taken in full (open 96).
        let lose = vec![
            c(0, 100.0, 100.0, 100.0, 100.0),
            c(1, 96.0, 97.0, 95.0, 96.5),
        ];
        let o = follow(&lose, &s, 2.0, Manage::All, 9, 0.0);
        assert!((o.r + 2.0).abs() < 1e-12, "{o:?}");
        // Half at 1R, then stopped: +1R on half, −1R on the rest: 0.
        let mixed = vec![
            c(0, 100.0, 100.0, 100.0, 100.0),
            c(1, 100.0, 102.2, 99.5, 101.0),
            c(2, 101.0, 101.0, 97.0, 97.5),
        ];
        let o = follow(&mixed, &s, 3.0, Manage::HalfAtOne, 9, 0.0);
        assert!(o.r.abs() < 1e-12, "{o:?}");
        // Out at the time limit at that bar's close; costs come off the return.
        let o = follow(&win, &s, 4.0, Manage::All, 1, 0.001);
        assert_eq!(o.exit_i, 1);
        assert!((o.ret - (0.02 - 0.001)).abs() < 1e-12, "{o:?}");
    }

    #[test]
    fn a_setup_needs_the_trend_a_zone_touch_and_a_break() {
        // Higher timeframe: an uptrend with a live demand zone; lower timeframe: a dip into the
        // zone, then a close above its last swing high.
        let high = Higher::of(staircase(40, true));
        let h = high.c.len() - 1;
        let zone = *high.zones[h].iter().rfind(|z| z.demand).unwrap();
        let after = high.c[h].end;
        let mid = (zone.low + zone.high) / 2.0;
        let mut low = Vec::new();
        // A small swing high at 10 bars in, a dip into the zone, then a break above.
        let path = [
            mid + 3.0,
            mid + 4.0,
            mid + 5.0,
            mid + 4.0,
            mid + 3.0,
            mid + 2.0,
            mid,
            mid + 1.0,
            mid + 2.0,
            mid + 3.0,
            mid + 4.0,
            mid + 6.0,
        ];
        for (k, p) in path.iter().enumerate() {
            let o = if k == 0 { *p } else { path[k - 1] };
            low.push(Candle {
                t: after + k as i64,
                end: after + k as i64 + 1,
                open: o,
                high: o.max(*p) + 0.05,
                low: o.min(*p) - 0.05,
                close: *p,
            });
        }
        let found = setups(&low, &high);
        assert!(
            found
                .iter()
                .any(|s| s.side == Side::Long && s.stop < s.entry),
            "{found:?}"
        );
        // Against the higher trend: no longs from a downtrend.
        let down = Higher::of(staircase(40, false));
        assert!(setups(&low, &down).iter().all(|s| s.side == Side::Short));
    }
}
