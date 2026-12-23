//! The opening-range breakout on the share in play (CHART-TO-QUANT §28, round 3; Zarattini,
//! Barbon & Aziz 2024): the rule the live forward record scores on ticks, and `bin/s28`'s path
//! reading on minutes. Not a proven edge: its sign on minutes depends on the breakout minute.
//!
//! The share in play is the one whose opening volume is the largest multiple of its average. Its
//! first five minutes give the direction and the level. A resting stop order at that level fills
//! at the first trade through it. The stop is 10% of the 14-day ATR (at least R ÷ L), the size
//! R ÷ stop (at most L), and the target the move worth +10% of the account. Whatever is left is
//! closed at the square-off.
use serde::{Deserialize, Serialize};

use super::learner::{day_of, minute_of};
use super::replay::{Candle, Level};

/// The stop as a share of the 14-day ATR (Zarattini, Barbon & Aziz 2024).
pub const ATR_STOP: f64 = 0.10;
/// Sessions in the ATR and in the average opening volume (the same paper).
pub const ATR_SESSIONS: usize = 14;
/// The account's target (the owner's, §28).
pub const TARGET: f64 = 0.10;
/// The opening range: 09:15 to 09:19 IST.
pub const RANGE: std::ops::Range<u32> = 555..560;
/// The opening volume counts 09:16–09:19: Yahoo reports the 09:15 minute with no volume, so the
/// live feed and the history are measured alike.
pub const VOLUME_FROM: u32 = 556;

/// What a share's earlier sessions give the rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    /// The 14-day average true range, in price.
    pub atr: f64,
    /// The average opening volume (09:16–09:19) over the same 14 sessions.
    pub open_volume: f64,
}

/// From earlier sessions' minutes (time order, one volume per candle): the 14-day ATR and the
/// average opening volume. `None` with fewer than 15 sessions.
pub fn setup(candles: &[Candle], volumes: &[f64]) -> Option<Setup> {
    // (day, high, low, close, opening volume)
    let mut days: Vec<(i64, f64, f64, f64, f64)> = Vec::new();
    for (c, v) in candles.iter().zip(volumes) {
        let (day, m) = (day_of(c.t), minute_of(c.t));
        match days.last_mut() {
            Some(d) if d.0 == day => {
                d.1 = d.1.max(c.high);
                d.2 = d.2.min(c.low);
                d.3 = c.close;
            }
            _ => days.push((day, c.high, c.low, c.close, 0.0)),
        }
        if (VOLUME_FROM..RANGE.end).contains(&m) {
            days.last_mut().expect("just pushed").4 += v;
        }
    }
    if days.len() <= ATR_SESSIONS {
        return None;
    }
    let w = &days[days.len() - ATR_SESSIONS - 1..];
    let n = ATR_SESSIONS as f64;
    let atr = w
        .windows(2)
        .map(|p| {
            let (prev, d) = (p[0].3, p[1]);
            (d.1 - d.2).max((d.1 - prev).abs()).max((d.2 - prev).abs())
        })
        .sum::<f64>()
        / n;
    let open_volume = w[1..].iter().map(|d| d.4).sum::<f64>() / n;
    (atr > 0.0).then_some(Setup { atr, open_volume })
}

/// A share in play and the breakout it waits for.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pick {
    pub long: bool,
    /// The opening range's high (a long) or low (a short).
    pub level: f64,
    /// Today's opening volume as a multiple of its average.
    pub multiple: f64,
}

/// Today's 09:15–09:19 minutes (with their volumes) → the breakout to wait for, when the share is
/// in play: opening volume at least its average and a first five minutes that moved.
pub fn in_play(first: &[Candle], volumes: &[f64], s: &Setup) -> Option<Pick> {
    let mins: Vec<u32> = first.iter().map(|c| minute_of(c.t)).collect();
    if mins != RANGE.collect::<Vec<_>>() || s.open_volume <= 0.0 {
        return None;
    }
    let vol: f64 = first
        .iter()
        .zip(volumes)
        .filter(|(c, _)| minute_of(c.t) >= VOLUME_FROM)
        .map(|(_, v)| v)
        .sum();
    let multiple = vol / s.open_volume;
    let (open, close) = (first[0].open, first[4].close);
    if multiple < 1.0 || close == open {
        return None;
    }
    let long = close > open;
    let level = if long {
        first.iter().map(|c| c.high).fold(f64::MIN, f64::max)
    } else {
        first.iter().map(|c| c.low).fold(f64::MAX, f64::min)
    };
    Some(Pick {
        long,
        level,
        multiple,
    })
}

/// How a trade ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Exit {
    Stop,
    Target,
    Close,
}

/// One level's trade on the pick, fed prices in time order.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Ride {
    pub long: bool,
    pub level: f64,
    pub atr: f64,
    pub risk_share: f64,
    pub leverage: f64,
    pub entry: Option<f64>,
    pub stop: f64,
    pub target: f64,
    pub size: f64,
    pub exit: Option<(f64, Exit)>,
    last: Option<f64>,
}

impl Ride {
    pub fn new(pick: &Pick, atr: f64, level: &Level) -> Self {
        Ride {
            long: pick.long,
            level: pick.level,
            atr,
            risk_share: level.risk_share,
            leverage: level.leverage,
            entry: None,
            stop: 0.0,
            target: 0.0,
            size: 0.0,
            exit: None,
            last: None,
        }
    }

    fn past(&self, p: f64, x: f64) -> bool {
        if self.long { p >= x } else { p <= x }
    }

    fn below(&self, p: f64, x: f64) -> bool {
        if self.long { p <= x } else { p >= x }
    }

    fn fill(&mut self, entry: f64) {
        let d = (ATR_STOP * self.atr / entry).max(self.risk_share / self.leverage);
        self.size = (self.risk_share / d).min(self.leverage);
        let g = TARGET / self.size;
        let s = if self.long { 1.0 } else { -1.0 };
        self.entry = Some(entry);
        self.stop = entry * (1.0 - s * d);
        self.target = entry * (1.0 + s * g);
    }

    /// The price moves from `from` to `to`: continuously (inside a minute, on the bar's path), or
    /// as a jump (between trades, or a minute's open after the last close), where an order fills
    /// at the price it jumped to.
    /// The stop and target it will have if it fills at its level (its own once filled).
    pub fn planned(&self) -> (f64, f64) {
        let mut c = *self;
        if c.entry.is_none() {
            c.fill(c.level);
        }
        (c.stop, c.target)
    }

    fn step(&mut self, from: f64, to: f64, continuous: bool) {
        if self.exit.is_some() {
            return;
        }
        let mut from = from;
        if self.entry.is_none() {
            if !self.past(to, self.level) {
                return;
            }
            let entry = if continuous && !self.past(from, self.level) {
                self.level
            } else {
                to
            };
            self.fill(entry);
            if !continuous {
                return;
            }
            from = entry;
        }
        if self.below(to, self.stop) {
            let at = if continuous && !self.below(from, self.stop) {
                self.stop
            } else {
                to
            };
            self.exit = Some((at, Exit::Stop));
        } else if self.past(to, self.target) {
            self.exit = Some((self.target, Exit::Target));
        }
    }

    /// A trade print (the live stream).
    pub fn tick(&mut self, price: f64) {
        let from = self.last.unwrap_or(price);
        self.step(from, price, false);
        self.last = Some(price);
    }

    /// A whole minute, on the usual bar path: green open, low, high, close; red open, high, low,
    /// close. The jump from the last price to the open fills at the open.
    pub fn minute(&mut self, c: &Candle) {
        let from = self.last.unwrap_or(c.open);
        self.step(from, c.open, false);
        let path = if c.close >= c.open {
            [c.open, c.low, c.high, c.close]
        } else {
            [c.open, c.high, c.low, c.close]
        };
        for w in path.windows(2) {
            self.step(w[0], w[1], true);
        }
        self.last = Some(c.close);
    }

    /// The square-off: an open trade is closed at `price`.
    pub fn close(&mut self, price: f64) {
        if self.entry.is_some() && self.exit.is_none() {
            self.exit = Some((price, Exit::Close));
        }
    }

    /// The account's result after `cost` (a round trip, as a share of the position), once closed.
    pub fn result(&self, cost: f64) -> Option<f64> {
        let (entry, (exit, _)) = (self.entry?, self.exit?);
        let mv = if self.long {
            exit / entry - 1.0
        } else {
            1.0 - exit / entry
        };
        Some(self.size * (mv - cost))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::replay::{AGGRESSIVE, SAFE};

    /// 09:15 IST on day `d` (days since 1970-01-01), plus `m` minutes.
    fn at(d: i64, m: i64) -> i64 {
        d * 86_400 - 19_800 + (555 + m) * 60
    }

    fn bar(t: i64, o: f64, h: f64, l: f64, c: f64) -> Candle {
        Candle {
            t,
            end: t + 60,
            open: o,
            high: h,
            low: l,
            close: c,
        }
    }

    /// 16 sessions of two minutes each (09:16 with volume 100, 09:20), every day ranging 98–102
    /// around 100: the ATR is 4 and the average opening volume 100.
    #[test]
    fn setup_reads_the_atr_and_the_average_opening_volume() {
        let (mut c, mut v) = (Vec::new(), Vec::new());
        for d in 0..16 {
            c.push(bar(at(20_000 + d, 1), 100.0, 102.0, 98.0, 100.0));
            v.push(100.0);
            c.push(bar(at(20_000 + d, 5), 100.0, 101.0, 99.0, 100.0));
            v.push(50.0);
        }
        let s = setup(&c, &v).expect("enough sessions");
        assert!((s.atr - 4.0).abs() < 1e-12);
        assert!((s.open_volume - 100.0).abs() < 1e-12);
        assert_eq!(setup(&c[..28], &v[..28]), None);
    }

    #[test]
    fn a_share_is_in_play_only_on_heavy_opening_volume_and_a_move() {
        let s = Setup {
            atr: 4.0,
            open_volume: 100.0,
        };
        let first: Vec<Candle> = (0..5)
            .map(|m| {
                bar(
                    at(20_100, m),
                    100.0 + m as f64,
                    101.5 + m as f64,
                    99.5,
                    101.0 + m as f64,
                )
            })
            .collect();
        let pick = in_play(&first, &[0.0, 60.0, 60.0, 60.0, 60.0], &s).expect("in play");
        assert!(pick.long);
        assert_eq!(pick.level, 105.5);
        assert!((pick.multiple - 2.4).abs() < 1e-12);
        // Light volume: not in play. A missing minute: not in play.
        assert_eq!(in_play(&first, &[0.0, 10.0, 10.0, 10.0, 10.0], &s), None);
        assert_eq!(in_play(&first[..4], &[0.0; 4], &s), None);
    }

    /// At Aggressive (R 1%, L 5×) with an ATR of 4 on a 100 share: the stop is 0.4 (0.4% > 0.2%),
    /// the size 2.5×, the target +4%.
    #[test]
    fn a_breakout_minute_fills_at_the_level_and_can_stop_the_trade() {
        let pick = Pick {
            long: true,
            level: 100.0,
            multiple: 2.0,
        };
        let mut r = Ride::new(&pick, 4.0, &AGGRESSIVE);
        // A red minute: open 99.8, high 100.3 (fills at 100), low 99.5: stopped at 99.6.
        r.minute(&bar(at(20_100, 5), 99.8, 100.3, 99.5, 99.55));
        assert_eq!(r.entry, Some(100.0));
        assert!((r.size - 2.5).abs() < 1e-12);
        assert!((r.target - 104.0).abs() < 1e-9);
        assert_eq!(r.exit, Some((99.6, Exit::Stop)));
        let cost = 0.00126;
        assert!((r.result(cost).unwrap() - (-0.01 - 2.5 * cost)).abs() < 1e-12);
    }

    #[test]
    fn a_waiting_trade_plans_the_stop_and_target_of_a_fill_at_its_level() {
        let pick = Pick {
            long: true,
            level: 100.0,
            multiple: 2.0,
        };
        let mut r = Ride::new(&pick, 10.0, &crate::analysis::replay::MEDIUM);
        let (stop, target) = r.planned();
        assert!(stop < 100.0 && target > 100.0, "{stop} {target}");
        r.tick(100.0);
        assert_eq!(r.planned(), (r.stop, r.target));
        assert_eq!((r.stop, r.target), (stop, target));
    }

    #[test]
    fn a_gap_past_the_stop_fills_at_the_price_it_jumped_to_and_a_target_pays_ten_percent() {
        let pick = Pick {
            long: false,
            level: 100.0,
            multiple: 3.0,
        };
        let mut r = Ride::new(&pick, 4.0, &AGGRESSIVE);
        r.tick(100.2);
        assert_eq!(r.entry, None);
        r.tick(99.9); // the short fills at the trade through the level
        assert_eq!(r.entry, Some(99.9));
        r.tick(100.9); // past the stop (about 100.3): out at the print
        assert_eq!(r.exit, Some((100.9, Exit::Stop)));

        let mut w = Ride::new(
            &Pick {
                long: true,
                level: 100.0,
                multiple: 3.0,
            },
            4.0,
            &SAFE,
        );
        w.tick(100.0); // Safe: stop 0.4% (> 0.25%), size 0.625×, target +16%
        w.tick(117.0);
        assert_eq!(w.exit.map(|e| e.1), Some(Exit::Target));
        assert!((w.result(0.0).unwrap() - TARGET).abs() < 1e-12);
        // Never filled: no result; the square-off closes only an open trade.
        let mut n = Ride::new(&pick, 4.0, &SAFE);
        n.close(101.0);
        assert_eq!(n.result(0.0), None);
    }
}
