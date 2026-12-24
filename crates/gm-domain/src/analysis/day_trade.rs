//! The day trade (0.24): a share that opens `GAP` or more below yesterday's close, bought at
//! 09:20 with a `STOP` under the buy, sold by 15:20.
//!
//! Why this one (`gm-api/src/bin/day_trade.rs`, METHODOLOGY "Day trades"). Of 13 rules known at
//! 09:15, tested on NSE's daily files from 2015, two passed at the official open: buying gap-downs
//! and shorting gap-ups. That open is the pre-open auction price, which is skewed. At a price you
//! could get (Yahoo's 5-minute bars, 09:20), only the gap-down buy kept a profit after costs:
//! +0.14% a trade with this stop over 55 sessions, t 0.26 (`day_trade.json`, 7 Dec 2026). Not a
//! proven edge: recorded and scored every day.
use serde::{Deserialize, Serialize};

use super::sizing::RISK_NORMAL;
use crate::asset::EQUITY_INTRADAY;

/// How far under yesterday's close the first trade must be.
pub const GAP: f64 = 0.02;
/// The stop under the buy.
pub const STOP: f64 = 0.01;
/// Minutes after midnight IST: the first trade, the buy (09:20) and the latest sell (15:20).
pub const OPEN_MINUTE: u32 = 9 * 60 + 15;
pub const ENTRY_MINUTE: u32 = 9 * 60 + 20;
pub const EXIT_MINUTE: u32 = 15 * 60 + 20;
/// How many of the most traded NSE shares are scanned.
pub const UNIVERSE: usize = 150;
/// A market-wide gap-down (0.26): at least `BREADTH` of the scanned shares opened `BREADTH_GAP`
/// or more lower. On 2 years of hourly bars, 2% gap-downs bought at the first trade with the
/// stop made +0.84% a trade on such days (24 days, t 1.6) and fell on (−0.10% by 10:15, t −5.3)
/// when the share gapped down on its own (`bin/day_trade intraday 1h`).
pub const BREADTH: f64 = 0.30;
pub const BREADTH_GAP: f64 = 0.01;

/// Whether today's opening gaps (first trade over yesterday's close, minus 1) make a
/// market-wide gap-down.
pub fn market_wide(gaps: &[f64]) -> bool {
    !gaps.is_empty()
        && gaps.iter().filter(|g| **g <= -BREADTH_GAP).count() as f64 / gaps.len() as f64 >= BREADTH
}

/// One minute of trading: its start (minutes after midnight IST), open, high, low and close.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Minute {
    pub minute: u32,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

/// The order for a pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub prev_close: f64,
    /// The day's first trade, and how far it was from yesterday's close.
    pub first_trade: f64,
    pub gap: f64,
    /// The 09:20 price, the stop and the size that loses `RISK_NORMAL` of `capital` at it.
    pub entry: f64,
    pub stop: f64,
    pub shares: u64,
    pub amount: f64,
    pub loss_at_stop: f64,
}

/// Where a pick stands: still open, sold at the stop, or sold at 15:20.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Stopped,
    Closed,
}

/// A pick's result so far after costs (or final, once stopped or closed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub price: f64,
    pub low_since: f64,
    pub result: f64,
    pub state: State,
}

/// The order when today's bars make `prev_close`'s share a pick (a first trade `GAP` or more
/// lower, and bars to 09:20), sized for `capital`.
pub fn order(prev_close: f64, bars: &[Minute], capital: f64) -> Option<Order> {
    let first = bars.first().filter(|b| b.minute == OPEN_MINUTE)?;
    let gap = first.open / prev_close - 1.0;
    if prev_close <= 0.0 || gap > -GAP {
        return None;
    }
    // The price at 09:20: the close of the last minute that started before it.
    let entry = bars
        .iter()
        .take_while(|b| b.minute < ENTRY_MINUTE)
        .last()
        .filter(|b| b.minute == ENTRY_MINUTE - 1)?
        .close;
    let stop = entry * (1.0 - STOP);
    let by_risk = (capital * RISK_NORMAL / (entry - stop)).floor();
    let shares = by_risk.min((capital / entry).floor()).max(0.0) as u64;
    Some(Order {
        prev_close,
        first_trade: first.open,
        gap,
        entry,
        stop,
        shares,
        amount: shares as f64 * entry,
        loss_at_stop: shares as f64 * (entry - stop) + shares as f64 * entry * EQUITY_INTRADAY.rate,
    })
}

/// The pick after 09:20: sold at the stop the first minute a low reaches it, else at 15:20's
/// price (the close of the 15:19 minute); in between, open at the latest close. Results are a
/// share of the buy, after intraday costs.
pub fn progress(o: &Order, bars: &[Minute]) -> Option<Progress> {
    let after: Vec<&Minute> = bars
        .iter()
        .filter(|b| b.minute >= ENTRY_MINUTE && b.minute < EXIT_MINUTE)
        .collect();
    let net = |p: f64| p / o.entry - 1.0 - EQUITY_INTRADAY.rate;
    let mut low = o.entry;
    for b in &after {
        low = low.min(b.low);
        if b.low <= o.stop {
            return Some(Progress {
                price: o.stop,
                low_since: low,
                result: net(o.stop),
                state: State::Stopped,
            });
        }
    }
    let last = after.last()?;
    Some(Progress {
        price: last.close,
        low_since: low,
        result: net(last.close),
        state: if last.minute == EXIT_MINUTE - 1 {
            State::Closed
        } else {
            State::Open
        },
    })
}

/// A record of finished picks: how many, the share that made money, the average result.
pub fn record(results: &[f64]) -> (usize, f64, f64) {
    let n = results.len();
    if n == 0 {
        return (0, 0.0, 0.0);
    }
    (
        n,
        results.iter().filter(|r| **r > 0.0).count() as f64 / n as f64,
        results.iter().sum::<f64>() / n as f64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(prices: &[(u32, f64, f64)]) -> Vec<Minute> {
        prices
            .iter()
            .map(|&(minute, low, close)| Minute {
                minute,
                open: close,
                high: close.max(low),
                low,
                close,
            })
            .collect()
    }

    fn morning(first: f64) -> Vec<Minute> {
        let mut bars = day(&[(OPEN_MINUTE, first, first)]);
        bars.extend(day(&(556..ENTRY_MINUTE)
            .map(|m| (m, 97.5, 98.0))
            .collect::<Vec<_>>()));
        bars
    }

    #[test]
    fn a_share_two_percent_down_at_the_open_is_bought_at_0920_with_a_1pc_stop() {
        // Yesterday 100, first trade 97.9 (−2.1%), 09:19's close 98.
        let o = order(100.0, &morning(97.9), 1_000_000.0).expect("a pick");
        assert!((o.gap + 0.021).abs() < 1e-12);
        assert_eq!(o.entry, 98.0);
        assert!((o.stop - 97.02).abs() < 1e-9);
        // 0.6% of ₹10 lakh at risk over a ₹0.98 stop: 6,122 shares, but ₹10 lakh buys 10,204.
        assert_eq!(o.shares, 6_122);
        // A first trade 1.9% down is not a pick; nor is a day without its 09:15 minute.
        assert!(order(100.0, &morning(98.1), 1e6).is_none());
        assert!(order(100.0, &morning(97.9)[1..], 1e6).is_none());
    }

    #[test]
    fn a_pick_is_sold_at_the_stop_or_at_1520() {
        let o = order(100.0, &morning(97.9), 1e6).unwrap();
        let mut bars = morning(97.9);
        bars.extend(day(&[(ENTRY_MINUTE, 97.8, 98.5), (700, 98.2, 99.0)]));
        let p = progress(&o, &bars).unwrap();
        assert_eq!(p.state, State::Open);
        assert!((p.result - (99.0 / 98.0 - 1.0 - EQUITY_INTRADAY.rate)).abs() < 1e-12);
        // A low through 97.02 sells there, whatever comes after.
        let mut stopped = bars.clone();
        stopped.extend(day(&[(800, 96.9, 97.5), (EXIT_MINUTE - 1, 99.0, 101.0)]));
        let p = progress(&o, &stopped).unwrap();
        assert_eq!(p.state, State::Stopped);
        assert!((p.result - (-0.01 - EQUITY_INTRADAY.rate)).abs() < 1e-9);
        // Otherwise the 15:19 minute's close is the sale.
        bars.push(Minute {
            minute: EXIT_MINUTE - 1,
            open: 99.5,
            high: 99.6,
            low: 99.4,
            close: 99.5,
        });
        bars.push(Minute {
            minute: EXIT_MINUTE + 5,
            open: 90.0,
            high: 90.0,
            low: 90.0,
            close: 90.0,
        });
        let p = progress(&o, &bars).unwrap();
        assert_eq!((p.state, p.price), (State::Closed, 99.5));
        assert_eq!(record(&[0.01, -0.005, 0.002]), (3, 2.0 / 3.0, 0.007 / 3.0));
        // Three of ten opened 1% lower: market-wide. Two of ten: not.
        let mut gaps = vec![0.0; 7];
        gaps.extend([-0.02, -0.015, -0.01]);
        assert!(market_wide(&gaps));
        assert!(!market_wide(&gaps[1..9]));
    }
}
