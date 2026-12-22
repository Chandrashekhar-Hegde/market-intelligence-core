//! One replay engine for every study and the live signals (0.38, #379).
//!
//! **Why:** each study wrote its own fills, stops and costs (about 15 copies), and a 2026
//! evaluation of trading strategies found a deliberately leaky one at Sharpe 35 that still passed
//! the overfitting tests ("What survives honest evaluation?", arXiv 2608.27734, [R122]). So leaks
//! must be impossible by construction, not caught afterwards.
//!
//! **How a leak is made impossible:** a strategy never sees the bar list. At each bar the engine
//! hands it the bars up to and including that one, and nothing later; there is no other path to
//! the data.
//!
//! **Fills** (docs/FORMULAS.md §1.3–1.6 for why a stop is a level, not a promise):
//! - a decision made at bar i's close is filled at bar i+1's **open**, gaps included;
//! - a long's stop is hit when a later bar's low reaches it: filled at the stop, or at that bar's
//!   open if it opened below the stop (a gap through it, a loss bigger than planned);
//! - a short mirrors that with highs;
//! - at the deadline (the bar whose start is at or after `exit_by`) the position is sold at that
//!   bar's close;
//! - costs are a round trip, taken off each trade once.
//!
//! **Size:** from the risk level (`Level`): the stop costs `risk_share` of the account, capped by
//! the level's leverage; after the day's loss reaches `day_loss`, no new entries that day.
use serde::{Deserialize, Serialize};

pub use super::structure::Candle;

/// Long or short.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Long,
    Short,
}

/// How an order enters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Entry {
    /// At the next bar's open.
    NextOpen,
    /// A stop order: a long fills when a bar's high reaches `level` (at the level, or at the
    /// open if it opened past it); a short mirrors that with lows. Cancelled at `until`.
    Stop { level: f64, until: i64 },
    /// Two stop orders, one cancelling the other (the opening-range breakout): long when a bar
    /// trades above `high`, stopped at `low`; short below `low`, stopped at `high`. A bar that
    /// trades through both cancels it: the order inside a bar is unknown. The order's own
    /// `side` and `stop` are ignored.
    Breakout { high: f64, low: f64, until: i64 },
}

/// What a strategy asks for at a bar's close.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Order {
    pub side: Side,
    pub entry: Entry,
    /// The stop as a price level.
    pub stop: f64,
    /// Sell at the close of the first bar starting at or after this time (Unix seconds).
    pub exit_by: i64,
}

/// A strategy: shown only the past, it may ask for one trade at each bar's close.
pub trait Strategy {
    /// `seen` holds every bar up to and including the current one, oldest first, and nothing
    /// after it. Return an order to enter at the next bar's open.
    fn decide(&mut self, seen: &[Candle]) -> Option<Order>;

    /// While a position is open, after each bar: a new stop for the bars after it (a trail).
    /// The engine only ever tightens it. The default keeps the stop where it is.
    fn trail(&mut self, _seen: &[Candle], _side: Side, stop: f64) -> f64 {
        stop
    }
}

/// The Safe, Medium and Aggressive limits (owner, 21 Dec 2026; docs/plans/phase-0.37.md §7).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Level {
    /// The loss at the stop as a share of the account.
    pub risk_share: f64,
    /// No new entries for the rest of the day after the day's result reaches −`day_loss`.
    pub day_loss: f64,
    /// The position is at most this many times the account.
    pub leverage: f64,
}

pub const SAFE: Level = Level {
    risk_share: 0.0025,
    day_loss: 0.0075,
    leverage: 1.0,
};
pub const MEDIUM: Level = Level {
    risk_share: 0.005,
    day_loss: 0.015,
    leverage: 2.0,
};
/// 5×: SEBI's intraday margin is at least 20% of the position.
pub const AGGRESSIVE: Level = Level {
    risk_share: 0.01,
    day_loss: 0.03,
    leverage: 5.0,
};

/// One completed trade.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trade {
    pub side: Side,
    /// Bar indices of the entry fill and the exit fill.
    pub entry_bar: usize,
    pub exit_bar: usize,
    pub entry: f64,
    pub exit: f64,
    /// The price move after costs, as a share of the entry (before sizing).
    pub ret: f64,
    /// The position as a share of the account at entry.
    pub weight: f64,
    pub stopped: bool,
    /// The stop was gapped through: filled at the open, beyond the stop.
    pub gapped: bool,
    /// Still open when the bars ran out: closed at the last close.
    #[serde(default)]
    pub at_end: bool,
}

/// Everything a replay produced.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    pub trades: Vec<Trade>,
    /// The account after each bar, starting from 1.
    pub equity: Vec<f64>,
}

/// The calendar day of a bar (UTC days; a session never crosses midnight UTC on NSE or the US).
fn day(t: i64) -> i64 {
    t.div_euclid(86_400)
}

/// Replays `strategy` over `bars` with round-trip `cost` (a share of the price) at `level`.
/// One position at a time.
pub fn run(bars: &[Candle], strategy: &mut dyn Strategy, cost: f64, level: Level) -> Replay {
    let mut trades = Vec::new();
    let mut equity = Vec::with_capacity(bars.len());
    let mut account = 1.0_f64;
    // (side, entry bar, entry price, stop, exit_by, weight)
    let mut open: Option<(Side, usize, f64, f64, i64, f64)> = None;
    let mut pending: Option<Order> = None;
    let (mut today, mut day_start) = (None::<i64>, 1.0_f64);
    for (i, bar) in bars.iter().enumerate() {
        if today != Some(day(bar.t)) {
            today = Some(day(bar.t));
            day_start = account;
        }
        // An order from an earlier close: at this open, or, for a stop order, when this bar
        // trades through its level (it waits until filled or cancelled).
        let mut entered_here = false;
        if let Some(o) = pending.take()
            && open.is_none()
        {
            let fill = match o.entry {
                Entry::NextOpen => Some((o.side, bar.open, o.stop)),
                Entry::Stop { until, .. } | Entry::Breakout { until, .. } if bar.t >= until => None,
                Entry::Stop { level, .. } => match o.side {
                    Side::Long if bar.high >= level => Some((o.side, level.max(bar.open), o.stop)),
                    Side::Short if bar.low <= level => Some((o.side, level.min(bar.open), o.stop)),
                    _ => {
                        pending = Some(o);
                        None
                    }
                },
                Entry::Breakout { high, low, .. } => match (bar.high > high, bar.low < low) {
                    (true, true) => None,
                    (true, false) => Some((Side::Long, high.max(bar.open), low)),
                    (false, true) => Some((Side::Short, low.min(bar.open), high)),
                    (false, false) => {
                        pending = Some(o);
                        None
                    }
                },
            };
            if let Some((side, entry, stop)) = fill {
                entered_here = true;
                let risk_per_unit = match side {
                    Side::Long => entry - stop,
                    Side::Short => stop - entry,
                } + entry * cost;
                let blocked = account <= day_start * (1.0 - level.day_loss);
                if risk_per_unit > 0.0 && entry > 0.0 && !blocked {
                    let weight = (level.risk_share / (risk_per_unit / entry)).min(level.leverage);
                    open = Some((side, i, entry, stop, o.exit_by, weight));
                }
            }
        }
        // The open position: stop (gap or touch), else the deadline at this close.
        if let Some((side, entry_bar, entry, stop, exit_by, weight)) = open {
            // On the bar a stop order filled, the order of events inside the bar is unknown:
            // a touch of the stop there counts as stopped at the stop (the worst case), and the
            // open (before the entry) is not a gap.
            let gap_possible = !entered_here || entry_bar != i;
            let (hit, gapped, at) = match side {
                Side::Long if gap_possible && bar.open <= stop => (true, true, bar.open),
                Side::Long if bar.low <= stop => (true, false, stop),
                Side::Short if gap_possible && bar.open >= stop => (true, true, bar.open),
                Side::Short if bar.high >= stop => (true, false, stop),
                _ => (false, false, bar.close),
            };
            // The stop can't fire on the entry bar's own open before the entry: an entry at the
            // open below its stop is a gap at entry, treated as stopped at that price.
            let deadline = bar.t >= exit_by;
            if hit || deadline {
                let exit = if hit { at } else { bar.close };
                let raw = match side {
                    Side::Long => exit / entry - 1.0,
                    Side::Short => 1.0 - exit / entry,
                };
                let ret = raw - cost;
                account *= 1.0 + weight * ret;
                trades.push(Trade {
                    side,
                    entry_bar,
                    exit_bar: i,
                    entry,
                    exit,
                    ret,
                    weight,
                    stopped: hit,
                    gapped: hit && gapped,
                    at_end: false,
                });
                open = None;
            }
        }
        // A trail, from the bars seen so far, for the next bar: tighten only.
        if let Some((side, eb, entry, stop, exit_by, weight)) = open {
            let asked = strategy.trail(&bars[..=i], side, stop);
            let stop = match side {
                Side::Long => stop.max(asked),
                Side::Short => stop.min(asked),
            };
            open = Some((side, eb, entry, stop, exit_by, weight));
        }
        equity.push(account);
        // The strategy sees bars 0..=i and nothing later; it may place an order (a waiting stop
        // order stays until filled or cancelled).
        if open.is_none() && pending.is_none() && i + 1 < bars.len() {
            pending = strategy.decide(&bars[..=i]);
        }
    }
    // A position still open when the bars run out is closed at the last close, and marked.
    if let (Some((side, entry_bar, entry, _, _, weight)), Some(last)) = (open, bars.last()) {
        let raw = match side {
            Side::Long => last.close / entry - 1.0,
            Side::Short => 1.0 - last.close / entry,
        };
        let ret = raw - cost;
        account *= 1.0 + weight * ret;
        if let Some(e) = equity.last_mut() {
            *e = account;
        }
        trades.push(Trade {
            side,
            entry_bar,
            exit_bar: bars.len() - 1,
            entry,
            exit: last.close,
            ret,
            weight,
            stopped: false,
            gapped: false,
            at_end: true,
        });
    }
    Replay { trades, equity }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// Buys once, at the first decision, with the given stop and deadline.
    struct Once {
        order: Option<Order>,
        seen: Vec<usize>,
    }
    impl Strategy for Once {
        fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
            self.seen.push(seen.len());
            self.order.take()
        }
    }

    fn once(stop: f64, exit_by: i64) -> Once {
        Once {
            order: Some(Order {
                side: Side::Long,
                entry: Entry::NextOpen,
                stop,
                exit_by,
            }),
            seen: Vec::new(),
        }
    }

    /// A strategy is shown only the past: at the k-th decision it has seen k bars.
    #[test]
    fn a_strategy_never_sees_a_later_bar() {
        let bars: Vec<Candle> = (0..10)
            .map(|i| bar(i * 60, 100.0, 101.0, 99.0, 100.0))
            .collect();
        let mut s = Once {
            order: None,
            seen: Vec::new(),
        };
        run(&bars, &mut s, 0.0, SAFE);
        assert_eq!(s.seen, (1..=9).collect::<Vec<_>>());
    }

    /// Filled at the next open; out at the deadline bar's close; costs once.
    #[test]
    fn an_order_fills_at_the_next_open_and_leaves_at_the_deadline() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(60, 101.0, 103.0, 100.5, 102.0),
            bar(120, 102.0, 104.0, 101.5, 103.0),
        ];
        let r = run(&bars, &mut once(95.0, 120), 0.001, SAFE);
        let t = &r.trades[0];
        assert_eq!(
            (t.entry_bar, t.entry, t.exit_bar, t.exit),
            (1, 101.0, 2, 103.0)
        );
        assert!((t.ret - (103.0 / 101.0 - 1.0 - 0.001)).abs() < 1e-12);
        assert!(!t.stopped);
    }

    /// A low that touches the stop sells at the stop; an open below it sells at the open (a gap).
    #[test]
    fn a_touch_sells_at_the_stop_and_a_gap_at_the_open() {
        let touch = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(60, 100.0, 101.0, 99.0, 100.0),
            bar(120, 99.5, 100.0, 97.0, 98.0),
        ];
        let r = run(&touch, &mut once(98.0, 10_000), 0.0, SAFE);
        assert_eq!(
            (r.trades[0].exit, r.trades[0].stopped, r.trades[0].gapped),
            (98.0, true, false)
        );
        let gap = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(60, 100.0, 101.0, 99.0, 100.0),
            bar(120, 95.0, 96.0, 94.0, 95.5),
        ];
        let r = run(&gap, &mut once(98.0, 10_000), 0.0, SAFE);
        assert_eq!((r.trades[0].exit, r.trades[0].gapped), (95.0, true));
        assert!(
            r.trades[0].ret < 98.0 / 100.0 - 1.0,
            "a gap loses more than planned"
        );
    }

    /// The stop costs the level's share of the account, capped by its leverage.
    #[test]
    fn size_comes_from_the_stop_and_stops_at_the_leverage_cap() {
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(60, 100.0, 100.0, 98.0, 99.0),
        ];
        // A 2% stop at Medium (0.5% risk): weight 0.25; hit, the account loses 0.5%.
        let r = run(&bars, &mut once(98.0, 10_000), 0.0, MEDIUM);
        assert!((r.trades[0].weight - 0.25).abs() < 1e-12);
        assert!((r.equity[1] - 0.995).abs() < 1e-12);
        // A 0.1% stop at Aggressive (1% risk) would want 10×: capped at 5×.
        let r = run(&bars, &mut once(99.9, 10_000), 0.0, AGGRESSIVE);
        assert_eq!(r.trades[0].weight, 5.0);
    }

    /// A buy-stop fills when a bar trades through its level (at the level, or the open if it
    /// gapped past), waits until then, and is cancelled at its time.
    #[test]
    fn a_stop_order_fills_when_the_level_trades() {
        let order = |level: f64, until: i64| Once {
            order: Some(Order {
                side: Side::Long,
                entry: Entry::Stop { level, until },
                stop: 99.0,
                exit_by: 10_000,
            }),
            seen: Vec::new(),
        };
        let bars = [
            bar(0, 100.0, 100.5, 99.5, 100.0),
            bar(60, 100.0, 100.8, 99.6, 100.5),
            bar(120, 100.5, 101.5, 100.2, 101.2),
            bar(180, 101.5, 102.0, 101.0, 101.8),
        ];
        // Waits through bar 1 (high 100.8), fills on bar 2 at the level 101.
        let r = run(&bars, &mut order(101.0, 10_000), 0.0, SAFE);
        assert_eq!((r.trades[0].entry_bar, r.trades[0].entry), (2, 101.0));
        // Bar 3 opens at 101.5, past a 101.2 level: filled at the open.
        let r = run(&bars, &mut order(101.6, 10_000), 0.0, SAFE);
        assert_eq!((r.trades[0].entry_bar, r.trades[0].entry), (3, 101.6));
        // Cancelled before it trades: no trade.
        let r = run(&bars, &mut order(101.0, 120), 0.0, SAFE);
        assert!(r.trades.is_empty());
    }

    /// The opening-range breakout through the engine gives the same trades as the study's own
    /// code (`intraday::opening_range`, CHART-TO-QUANT §20) on 2,000 seeded random days: the
    /// engine reproduces §20 before §20 moves onto it (#379).
    #[test]
    fn the_opening_range_through_the_engine_matches_the_study() {
        use super::super::intraday::{self, Bar};
        use rand::{RngExt as _, SeedableRng};
        use rand_chacha::ChaCha8Rng;

        struct Orb {
            range: i64,
            end: i64,
            placed: bool,
        }
        impl Strategy for Orb {
            fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
                let start = seen[0].t;
                // Place the order once, when the last bar seen closes the opening range.
                if self.placed || seen.last()?.end - start != self.range * 60 {
                    return None;
                }
                self.placed = true;
                let high = seen.iter().map(|c| c.high).fold(f64::MIN, f64::max);
                let low = seen.iter().map(|c| c.low).fold(f64::MAX, f64::min);
                Some(Order {
                    side: Side::Long,
                    entry: Entry::Breakout {
                        high,
                        low,
                        until: start + (self.end + 1) * 60,
                    },
                    stop: 0.0,
                    exit_by: start + self.end * 60,
                })
            }
        }

        let mut rng = ChaCha8Rng::seed_from_u64(379);
        let cost = 0.00126;
        let mut compared = 0;
        for _ in 0..2000 {
            // A 75-bar session of 5-minute bars: a random walk with gaps between bars.
            let mut p = 100.0;
            let mut day = Vec::new();
            for k in 0..75u32 {
                let open: f64 = p * (1.0 + rng.random_range(-0.002..0.002));
                let close: f64 = open * (1.0 + rng.random_range(-0.006..0.006));
                let high = open.max(close) * (1.0 + rng.random_range(0.0..0.003));
                let low = open.min(close) * (1.0 - rng.random_range(0.0..0.003));
                day.push(Bar {
                    minute: k * 5,
                    open,
                    high,
                    low,
                    close,
                    volume: 1.0,
                });
                p = close;
            }
            let candles: Vec<Candle> = day
                .iter()
                .map(|b| Candle {
                    t: i64::from(b.minute) * 60,
                    end: i64::from(b.minute) * 60 + 300,
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                })
                .collect();
            for range in [15, 30] {
                let study = intraday::opening_range(&day, range, 360);
                let mut s = Orb {
                    range: i64::from(range),
                    end: 360,
                    placed: false,
                };
                let r = run(&candles, &mut s, cost, MEDIUM);
                match (study, r.trades.first()) {
                    (None, None) => {}
                    (Some(t), Some(e)) => {
                        compared += 1;
                        assert_eq!(t.side == intraday::Side::Long, e.side == Side::Long);
                        assert!((t.entry - e.entry).abs() < 1e-12, "{t:?} {e:?}");
                        assert!((t.exit - e.exit).abs() < 1e-12, "{t:?} {e:?}");
                        assert!((t.net(cost) - e.ret).abs() < 1e-12, "{t:?} {e:?}");
                        assert_eq!(t.stopped, e.stopped, "{t:?} {e:?}");
                    }
                    (t, e) => panic!("the study and the engine disagree: {t:?} {e:?}"),
                }
            }
        }
        assert!(compared > 2000, "too few trades to compare: {compared}");
    }

    /// A trail moves the stop up behind the price and never loosens it.
    #[test]
    fn a_trailing_stop_tightens_only() {
        struct Trail;
        impl Strategy for Trail {
            fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
                (seen.len() == 1).then_some(Order {
                    side: Side::Long,
                    entry: Entry::NextOpen,
                    stop: 90.0,
                    exit_by: i64::MAX,
                })
            }
            fn trail(&mut self, seen: &[Candle], _: Side, _: f64) -> f64 {
                // 2 under the last close; it asks for a looser stop after a fall.
                seen.last().unwrap().close - 2.0
            }
        }
        let bars = [
            bar(0, 100.0, 100.0, 100.0, 100.0),
            bar(60, 100.0, 105.0, 99.5, 104.0),
            bar(120, 104.0, 104.5, 102.5, 103.0),
            bar(180, 103.0, 103.5, 101.5, 102.0),
        ];
        let r = run(&bars, &mut Trail, 0.0, MEDIUM);
        // After bar 1 the stop is 102; bar 2 asks for 101 (kept at 102) and its low 102.5 holds;
        // bar 3's low 101.5 reaches 102: sold at 102.
        let t = &r.trades[0];
        assert_eq!((t.exit_bar, t.exit, t.stopped), (3, 102.0, true));
    }

    /// After the day's loss limit, no new entries that day.
    #[test]
    fn the_day_loss_limit_stops_new_entries() {
        struct Always;
        impl Strategy for Always {
            fn decide(&mut self, seen: &[Candle]) -> Option<Order> {
                let c = seen.last()?.close;
                Some(Order {
                    side: Side::Long,
                    entry: Entry::NextOpen,
                    stop: c * 0.99,
                    exit_by: i64::MAX,
                })
            }
        }
        // Every bar opens at 100 and falls to 98: each trade is stopped for −1% × weight.
        let bars: Vec<Candle> = (0..30)
            .map(|i| bar(i * 60, 100.0, 100.0, 98.0, 100.0))
            .collect();
        let r = run(&bars, &mut Always, 0.0, SAFE);
        // Safe risks 0.25% a trade (of the account as it is) and stops for the day at −0.75%.
        // Three losses compound to −0.748%, short of the limit, so a fourth is allowed; then
        // none. The day can overshoot the limit by at most one trade's risk.
        assert_eq!(r.trades.len(), 4, "{:?}", r.trades.len());
        let last = *r.equity.last().unwrap();
        assert!((last - 0.9975f64.powi(4)).abs() < 1e-12, "{last}");
        assert!(last > 1.0 - SAFE.day_loss - SAFE.risk_share);
    }
}
