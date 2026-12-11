//! Intraday rules on 5-minute bars (0.29), shared by the test (`bin/intraday`) and the live
//! signals. Each rule decides only from bars already closed, trades once a day at most, and is
//! out by the session's end. The rules are classic and were fixed before they were tested
//! (`docs/CHART-TO-QUANT.md` §20).
//! - **Opening-range breakout** (Crabel 1990; Toby Crabel, "Day Trading with Short Term Price
//!   Patterns and Opening Range Breakout"): after the first 15 or 30 minutes, buy when the price
//!   rises past the range's high (sell short past its low); the stop is the range's other side.
//! - **VWAP pullback:** 90 minutes in, the side the price is on against the day's volume-weighted
//!   average price is the day's trend; the first bar after that dips to the average and closes
//!   back on the trend's side is the entry; the stop is the day's extreme so far.

/// One 5-minute bar: minutes since the session opened, and its prices and volume.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub minute: u32,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Long,
    Short,
}

/// A trade taken by a rule: in at `entry` at `minute`, protected by `stop`, out at `exit`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trade {
    pub side: Side,
    pub minute: u32,
    pub entry: f64,
    pub stop: f64,
    pub exit: f64,
    pub stopped: bool,
}

impl Trade {
    /// The return after a round trip's costs (`cost` as a share, e.g. 0.00126).
    pub fn net(&self, cost: f64) -> f64 {
        let r = self.exit / self.entry - 1.0;
        (if self.side == Side::Long { r } else { -r }) - cost
    }
}

/// Follows a trade from the bar after entry to `end` (minutes): the stop if a bar reaches it,
/// otherwise the last close at or before `end`.
fn follow(
    day: &[Bar],
    from: usize,
    side: Side,
    entry: f64,
    stop: f64,
    minute: u32,
    end: u32,
) -> Trade {
    let mut exit = entry;
    for b in day[from..].iter().take_while(|b| b.minute <= end) {
        let hit = match side {
            Side::Long => b.low <= stop,
            Side::Short => b.high >= stop,
        };
        if hit {
            // A gap past the stop is taken in full.
            let fill = match side {
                Side::Long => stop.min(b.open),
                Side::Short => stop.max(b.open),
            };
            return Trade {
                side,
                minute,
                entry,
                stop,
                exit: fill,
                stopped: true,
            };
        }
        exit = b.close;
    }
    Trade {
        side,
        minute,
        entry,
        stop,
        exit,
        stopped: false,
    }
}

/// Opening-range breakout: the range of the first `range` minutes; the first later bar to
/// trade past it enters there (a stop order at the edge), stopped at the other edge.
pub fn opening_range(day: &[Bar], range: u32, end: u32) -> Option<Trade> {
    let opening: Vec<&Bar> = day.iter().take_while(|b| b.minute < range).collect();
    if opening.is_empty() {
        return None;
    }
    let high = opening.iter().map(|b| b.high).fold(f64::MIN, f64::max);
    let low = opening.iter().map(|b| b.low).fold(f64::MAX, f64::min);
    for (i, b) in day.iter().enumerate().skip(opening.len()) {
        if b.minute > end {
            break;
        }
        let up = b.high > high;
        let down = b.low < low;
        if up && down {
            // Both sides in one bar: the order of events is unknown, so no trade that day.
            return None;
        }
        if up || down {
            let (side, entry, stop) = if up {
                (Side::Long, high.max(b.open), low)
            } else {
                (Side::Short, low.min(b.open), high)
            };
            // The entry bar itself can reach the stop: checked from that bar on.
            return Some(follow(day, i, side, entry, stop, b.minute, end));
        }
    }
    None
}

/// The day's volume-weighted average price after each bar (typical price, (h + l + c) / 3).
pub fn vwap(day: &[Bar]) -> Vec<f64> {
    let (mut pv, mut v) = (0.0, 0.0);
    day.iter()
        .map(|b| {
            pv += (b.high + b.low + b.close) / 3.0 * b.volume;
            v += b.volume;
            if v > 0.0 { pv / v } else { b.close }
        })
        .collect()
}

/// VWAP pullback: the trend is the close against VWAP at `from` minutes; the first later bar
/// that reaches VWAP and closes back on the trend's side enters at its close, stopped at the
/// day's extreme so far.
pub fn vwap_pullback(day: &[Bar], from: u32, end: u32) -> Option<Trade> {
    let w = vwap(day);
    let k = day.iter().rposition(|b| b.minute < from)?;
    let side = if day[k].close > w[k] {
        Side::Long
    } else if day[k].close < w[k] {
        Side::Short
    } else {
        return None;
    };
    for i in k + 1..day.len() {
        let b = &day[i];
        if b.minute > end {
            break;
        }
        let (touch, back) = match side {
            Side::Long => (b.low <= w[i], b.close > w[i]),
            Side::Short => (b.high >= w[i], b.close < w[i]),
        };
        if touch && back {
            let stop = match side {
                Side::Long => day[..=i].iter().map(|b| b.low).fold(f64::MAX, f64::min),
                Side::Short => day[..=i].iter().map(|b| b.high).fold(f64::MIN, f64::max),
            };
            if i + 1 >= day.len() {
                return None;
            }
            return Some(follow(day, i + 1, side, b.close, stop, b.minute, end));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(minute: u32, o: f64, h: f64, l: f64, c: f64) -> Bar {
        Bar {
            minute,
            open: o,
            high: h,
            low: l,
            close: c,
            volume: 1000.0,
        }
    }

    #[test]
    fn a_breakout_buys_at_the_range_high_and_stops_at_its_low() {
        // Range 99–101 in the first 15 minutes; 10:00 breaks up; the day ends at 104.
        let day = vec![
            bar(0, 100.0, 101.0, 99.0, 100.5),
            bar(5, 100.5, 100.8, 99.5, 100.0),
            bar(10, 100.0, 100.9, 99.6, 100.7),
            bar(15, 100.7, 102.0, 100.5, 101.8),
            bar(20, 101.8, 104.5, 101.5, 104.0),
        ];
        let t = opening_range(&day, 15, 360).unwrap();
        assert_eq!(
            (t.side, t.minute, t.entry, t.stop, t.exit, t.stopped),
            (Side::Long, 15, 101.0, 99.0, 104.0, false)
        );
        assert!((t.net(0.001) - (104.0 / 101.0 - 1.0 - 0.001)).abs() < 1e-12);
    }

    #[test]
    fn a_failed_breakout_is_stopped_and_a_gap_past_the_stop_is_taken_in_full() {
        let day = vec![
            bar(0, 100.0, 101.0, 99.0, 100.0),
            bar(15, 100.0, 99.5, 98.5, 98.8), // breaks down: short at 99
            bar(20, 102.0, 102.5, 101.5, 102.0), // gaps above the stop (101): out at the open
        ];
        let t = opening_range(&day, 15, 360).unwrap();
        assert_eq!(
            (t.side, t.entry, t.stop, t.exit, t.stopped),
            (Side::Short, 99.0, 101.0, 102.0, true)
        );
        assert!(t.net(0.0) < -0.03);
        // Both edges in one bar: no trade.
        let both = vec![
            bar(0, 100.0, 101.0, 99.0, 100.0),
            bar(15, 100.0, 102.0, 98.0, 100.0),
        ];
        assert!(opening_range(&both, 15, 360).is_none());
    }

    #[test]
    fn a_pullback_to_vwap_in_an_up_day_buys_its_close() {
        // Rising for 90 minutes, then one bar dips to VWAP and closes above: long there.
        let mut day: Vec<Bar> = (0..18)
            .map(|k| {
                let p = 100.0 + k as f64 * 0.2;
                bar(k * 5, p, p + 0.1, p - 0.1, p + 0.05)
            })
            .collect();
        let w = vwap(&day);
        let v = *w.last().unwrap();
        day.push(bar(90, 103.0, 103.2, v - 0.05, v + 0.3));
        day.push(bar(95, v + 0.3, 105.0, v + 0.2, 104.5));
        let t = vwap_pullback(&day, 90, 360).unwrap();
        assert_eq!(t.side, Side::Long);
        assert_eq!(t.minute, 90);
        assert!((t.entry - (v + 0.3)).abs() < 1e-9);
        assert_eq!(t.exit, 104.5);
    }
}
