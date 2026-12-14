//! Seven classic day-trading rules on any bar size (0.31): `docs/CHART-TO-QUANT.md` §22, fixed
//! on 13 Dec 2026 before they were tested (`bin/indicators`).
//!
//! Common to every rule:
//! - longs only above the `TREND_EMA`-bar EMA, shorts only below it (known at entry);
//! - a stop `STOP_ATR` × ATR(14) from the entry, Wilder's smoothing; a bar that opens past the
//!   stop is taken at its open (the gap in full);
//! - out at the time limit's close (the caller gives the last bar each entry may reach);
//! - the stop first when a bar reaches both the stop and a target (the cautious reading).
//!
//! Rules entered at a bar's close are followed from the next bar; rules entered inside a bar
//! (yesterday's range, the gap fade) are followed from that same bar.
use super::structure::{Candle, Side};
use crate::indicators::{bollinger_series, ema_series, macd_series, rsi_series};

/// The trend filter's EMA length, in bars.
pub const TREND_EMA: usize = 200;
/// The stop's distance, in ATRs.
pub const STOP_ATR: f64 = 1.5;
/// The smallest gap the gap fade trades.
pub const GAP: f64 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    Rsi,
    Macd,
    BollingerReversion,
    BollingerBreakout,
    EmaCross,
    YesterdayRange,
    GapFade,
}

impl Rule {
    pub const ALL: [Rule; 7] = [
        Rule::Rsi,
        Rule::Macd,
        Rule::BollingerReversion,
        Rule::BollingerBreakout,
        Rule::EmaCross,
        Rule::YesterdayRange,
        Rule::GapFade,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Rule::Rsi => "RSI back from 30 or 70",
            Rule::Macd => "MACD cross",
            Rule::BollingerReversion => "Bollinger back inside the band",
            Rule::BollingerBreakout => "Bollinger breakout",
            Rule::EmaCross => "EMA 9/21 cross",
            Rule::YesterdayRange => "Yesterday's high or low broken",
            Rule::GapFade => "Gap fade to yesterday's close",
        }
    }
}

/// One finished trade: entry bar, exit bar, side and result after costs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trade {
    pub i: usize,
    pub exit_i: usize,
    pub side: Side,
    pub ret: f64,
}

/// Wilder's ATR at every bar; NaN until `period` true ranges exist.
pub fn atr_wilder(c: &[Candle], period: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; c.len()];
    if period == 0 || c.len() < period {
        return out;
    }
    let tr = |i: usize| {
        let x = &c[i];
        if i == 0 {
            x.high - x.low
        } else {
            let p = c[i - 1].close;
            (x.high - x.low)
                .max((x.high - p).abs())
                .max((x.low - p).abs())
        }
    };
    let mut a = (0..period).map(tr).sum::<f64>() / period as f64;
    out[period - 1] = a;
    for (i, o) in out.iter_mut().enumerate().skip(period) {
        a = (a * (period as f64 - 1.0) + tr(i)) / period as f64;
        *o = a;
    }
    out
}

/// Every indicator the rules read, computed once per series.
pub struct Prepared<'a> {
    pub c: &'a [Candle],
    /// Each bar's trading day (any key that changes between sessions).
    pub day: Vec<i64>,
    pub trend: Vec<f64>,
    pub atr: Vec<f64>,
    rsi: Vec<f64>,
    macd: [Vec<f64>; 3],
    boll: [Vec<f64>; 3],
    fast: Vec<f64>,
    slow: Vec<f64>,
}

impl<'a> Prepared<'a> {
    pub fn of(c: &'a [Candle], day: impl Fn(i64) -> i64) -> Self {
        let close: Vec<f64> = c.iter().map(|x| x.close).collect();
        Self {
            c,
            day: c.iter().map(|x| day(x.t)).collect(),
            trend: ema_series(&close, TREND_EMA),
            atr: atr_wilder(c, crate::indicators::ATR_PERIOD),
            rsi: rsi_series(&close, 14),
            macd: macd_series(&close, 12, 26, 9),
            boll: bollinger_series(&close, 20, 2.0),
            fast: ema_series(&close, 9),
            slow: ema_series(&close, 21),
        }
    }

    /// The side the trend filter allows from what is known at bar `k`'s close.
    pub fn allowed(&self, k: usize) -> Option<Side> {
        let (e, x) = (self.trend[k], self.c[k].close);
        if !e.is_finite() {
            None
        } else if x > e {
            Some(Side::Long)
        } else if x < e {
            Some(Side::Short)
        } else {
            None
        }
    }

    /// A rule's entries in order: (bar, side, price, follow from, target).
    fn entries(&self, rule: Rule) -> Vec<(usize, Side, f64, usize, Option<f64>)> {
        let c = self.c;
        let mut out = Vec::new();
        let cross_up = |a: &[f64], b: &[f64], i: usize| a[i - 1] <= b[i - 1] && a[i] > b[i];
        let at_close = |i: usize, side: Side| (i, side, c[i].close, i + 1, None);
        let mut prev_day: Option<(f64, f64, f64)> = None; // high, low, close
        let mut today: Option<(f64, f64)> = None;
        let mut broke = false;
        for i in 1..c.len() {
            let new_day = self.day[i] != self.day[i - 1];
            if new_day {
                prev_day = today.map(|(h, l)| (h, l, c[i - 1].close));
                today = None;
                broke = false;
            }
            let (h, l) = today.unwrap_or((c[i].high, c[i].low));
            today = Some((h.max(c[i].high), l.min(c[i].low)));
            let allowed = self.allowed(i);
            let before = self.allowed(i - 1);
            let fin = |v: &[f64]| v[i].is_finite() && v[i - 1].is_finite();
            match rule {
                Rule::Rsi if fin(&self.rsi) => {
                    let r = &self.rsi;
                    if r[i - 1] < 30.0 && r[i] >= 30.0 && allowed == Some(Side::Long) {
                        out.push(at_close(i, Side::Long));
                    } else if r[i - 1] > 70.0 && r[i] <= 70.0 && allowed == Some(Side::Short) {
                        out.push(at_close(i, Side::Short));
                    }
                }
                Rule::Macd if fin(&self.macd[1]) => {
                    let [line, sig, _] = &self.macd;
                    if cross_up(line, sig, i) && allowed == Some(Side::Long) {
                        out.push(at_close(i, Side::Long));
                    } else if cross_up(sig, line, i) && allowed == Some(Side::Short) {
                        out.push(at_close(i, Side::Short));
                    }
                }
                Rule::BollingerReversion if fin(&self.boll[0]) => {
                    let [_, up, lo] = &self.boll;
                    let x = |k: usize| c[k].close;
                    if x(i - 1) < lo[i - 1] && x(i) >= lo[i] && allowed == Some(Side::Long) {
                        out.push(at_close(i, Side::Long));
                    } else if x(i - 1) > up[i - 1] && x(i) <= up[i] && allowed == Some(Side::Short)
                    {
                        out.push(at_close(i, Side::Short));
                    }
                }
                Rule::BollingerBreakout if fin(&self.boll[0]) => {
                    let [_, up, lo] = &self.boll;
                    let x = |k: usize| c[k].close;
                    if x(i - 1) <= up[i - 1] && x(i) > up[i] && allowed == Some(Side::Long) {
                        out.push(at_close(i, Side::Long));
                    } else if x(i - 1) >= lo[i - 1] && x(i) < lo[i] && allowed == Some(Side::Short)
                    {
                        out.push(at_close(i, Side::Short));
                    }
                }
                Rule::EmaCross if fin(&self.slow) => {
                    if cross_up(&self.fast, &self.slow, i) && allowed == Some(Side::Long) {
                        out.push(at_close(i, Side::Long));
                    } else if cross_up(&self.slow, &self.fast, i) && allowed == Some(Side::Short) {
                        out.push(at_close(i, Side::Short));
                    }
                }
                // The first break of yesterday's range each day, in at the level (or the open
                // when the bar opens past it), with the trend known before the bar.
                Rule::YesterdayRange if !broke => {
                    if let Some((ph, pl, _)) = prev_day {
                        if c[i].high > ph && before == Some(Side::Long) {
                            out.push((i, Side::Long, c[i].open.max(ph), i, None));
                            broke = true;
                        } else if c[i].low < pl && before == Some(Side::Short) {
                            out.push((i, Side::Short, c[i].open.min(pl), i, None));
                            broke = true;
                        }
                    }
                }
                Rule::GapFade if new_day => {
                    if let Some((_, _, pc)) = prev_day {
                        let gap = c[i].open / pc - 1.0;
                        if gap <= -GAP && before == Some(Side::Long) {
                            out.push((i, Side::Long, c[i].open, i, Some(pc)));
                        } else if gap >= GAP && before == Some(Side::Short) {
                            out.push((i, Side::Short, c[i].open, i, Some(pc)));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Whether the rule's own exit fires at bar `j`'s close.
    fn exit_at(&self, rule: Rule, side: Side, j: usize) -> bool {
        let long = side == Side::Long;
        let x = self.c[j].close;
        match rule {
            Rule::Rsi => {
                if long {
                    self.rsi[j] >= 50.0
                } else {
                    self.rsi[j] <= 50.0
                }
            }
            Rule::Macd => (self.macd[0][j] < self.macd[1][j]) == long,
            Rule::BollingerReversion => {
                if long {
                    x >= self.boll[0][j]
                } else {
                    x <= self.boll[0][j]
                }
            }
            Rule::BollingerBreakout => {
                if long {
                    x < self.boll[0][j]
                } else {
                    x > self.boll[0][j]
                }
            }
            Rule::EmaCross => (self.fast[j] < self.slow[j]) == long,
            Rule::YesterdayRange | Rule::GapFade => false,
        }
    }

    /// Follows one position from bar `from` to at most `last`: (exit bar, result after cost).
    #[allow(clippy::too_many_arguments)]
    pub fn follow(
        &self,
        rule: Option<Rule>,
        side: Side,
        entry: f64,
        stop: f64,
        target: Option<f64>,
        from: usize,
        last: usize,
        cost: f64,
    ) -> (usize, f64) {
        let s = if side == Side::Long { 1.0 } else { -1.0 };
        let out = |j: usize, px: f64| (j, s * (px - entry) / entry - cost);
        let last = last.min(self.c.len() - 1);
        if from > last {
            return out(last.min(from.saturating_sub(1)), self.c[last].close);
        }
        for j in from..=last {
            let b = &self.c[j];
            let (gapped, touched) = if s > 0.0 {
                (b.open <= stop, b.low <= stop)
            } else {
                (b.open >= stop, b.high >= stop)
            };
            if gapped && j > from {
                return out(j, b.open);
            }
            if touched {
                return out(j, stop);
            }
            if let Some(t) = target
                && ((s > 0.0 && b.high >= t) || (s < 0.0 && b.low <= t))
            {
                return out(j, t);
            }
            if rule.is_some_and(|r| self.exit_at(r, side, j)) {
                return out(j, b.close);
            }
        }
        out(last, self.c[last].close)
    }

    /// Every trade of a rule, one at a time. `limit(i)` is the last bar an entry at `i` may
    /// reach (the session's last bar, or five days on).
    pub fn trades(&self, rule: Rule, limit: impl Fn(usize) -> usize, cost: f64) -> Vec<Trade> {
        let mut out = Vec::new();
        let mut free = 0;
        for (i, side, entry, from, target) in self.entries(rule) {
            if i < free {
                continue;
            }
            let a = self.atr[if from > i { i } else { i - 1 }];
            if !a.is_finite() || a <= 0.0 {
                continue;
            }
            let s = if side == Side::Long { 1.0 } else { -1.0 };
            let stop = entry - s * STOP_ATR * a;
            let (exit_i, ret) =
                self.follow(Some(rule), side, entry, stop, target, from, limit(i), cost);
            out.push(Trade {
                i,
                exit_i,
                side,
                ret,
            });
            free = exit_i + 1;
        }
        out
    }

    /// One account trading this series with `rule` at `leverage` (CHART-TO-QUANT §23): every
    /// signal taken, one trade at a time, until the day's account return reaches `up` or falls
    /// to `-down`, which become a nearer target and stop on the open trade (a gap past them is
    /// taken in full). Returns each traded day's key and account return (never below -100%).
    pub fn account_days(
        &self,
        rule: Rule,
        leverage: f64,
        up: f64,
        down: f64,
        limit: impl Fn(usize) -> usize,
        cost: f64,
    ) -> Vec<(i64, f64)> {
        let mut out: Vec<(i64, f64)> = Vec::new();
        let (mut free, mut done) = (0, false);
        for (i, side, entry, from, target) in self.entries(rule) {
            let day = self.day[i];
            if out.last().is_none_or(|d| d.0 != day) {
                out.push((day, 0.0));
                done = false;
            }
            if i < free || done {
                continue;
            }
            let a = self.atr[if from > i { i } else { i - 1 }];
            if !a.is_finite() || a <= 0.0 {
                continue;
            }
            let s = if side == Side::Long { 1.0 } else { -1.0 };
            let d = out.last().map_or(0.0, |x| x.1);
            // The account's limits as prices on this trade.
            let at = |r: f64| entry * (1.0 + s * ((r - d) / leverage + cost));
            let (goal, floor) = (at(up), at(-down));
            let stop = entry - s * STOP_ATR * a;
            let stop = if s > 0.0 {
                stop.max(floor)
            } else {
                stop.min(floor)
            };
            let target = Some(match target {
                Some(t) if s > 0.0 => t.min(goal),
                Some(t) => t.max(goal),
                None => goal,
            });
            let (exit_i, ret) =
                self.follow(Some(rule), side, entry, stop, target, from, limit(i), cost);
            free = exit_i + 1;
            if let Some(last) = out.last_mut() {
                last.1 = (last.1 + leverage * ret).max(-1.0);
                done = last.1 >= up - 1e-9 || last.1 <= -down + 1e-9;
            }
        }
        // Days with a signal but no trade taken (no ATR yet) stay at 0.
        out
    }

    /// The placebo for one real trade: in at bar `k`'s close on the side the trend allows, held
    /// as many bars with the same stop rule, no rule exit. None when the trend allows nothing.
    pub fn placebo(&self, k: usize, held: usize, last: usize, cost: f64) -> Option<f64> {
        let side = self.allowed(k)?;
        let a = self.atr[k];
        if !a.is_finite() || a <= 0.0 {
            return None;
        }
        let entry = self.c[k].close;
        let s = if side == Side::Long { 1.0 } else { -1.0 };
        let stop = entry - s * STOP_ATR * a;
        let end = (k + held.max(1)).min(last);
        Some(
            self.follow(None, side, entry, stop, None, k + 1, end, cost)
                .1,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(t: i64, o: f64, h: f64, l: f64, c: f64) -> Candle {
        Candle {
            t,
            end: t + 300,
            open: o,
            high: h,
            low: l,
            close: c,
        }
    }

    /// A slow rise (so the trend filter allows longs), flat bars, then a day that gaps down 2%.
    fn rising_then_gap() -> Vec<Candle> {
        let mut v: Vec<Candle> = (0..260)
            .map(|k| {
                let p = 100.0 + k as f64 * 0.05;
                bar(k * 300, p, p + 0.2, p - 0.2, p + 0.01)
            })
            .collect();
        let pc = v.last().unwrap().close;
        let day2 = 100_000;
        // Opens 2% down, recovers to yesterday's close within three bars.
        let o = pc * 0.98;
        v.push(bar(day2, o, o + 0.3, o - 0.1, o + 0.2));
        v.push(bar(day2 + 300, o + 0.2, o + 1.0, o + 0.1, o + 0.9));
        v.push(bar(day2 + 600, o + 0.9, pc + 0.5, o + 0.8, pc + 0.3));
        v.push(bar(day2 + 900, pc, pc + 0.1, pc - 0.1, pc));
        v
    }

    #[test]
    fn gap_fade_buys_the_gap_down_and_exits_at_yesterdays_close() {
        let c = rising_then_gap();
        let p = Prepared::of(&c, |t| t / 100_000);
        let last = c.len() - 1;
        let tr = p.trades(Rule::GapFade, |_| last, 0.001);
        assert_eq!(tr.len(), 1, "{tr:?}");
        let t = tr[0];
        assert_eq!((t.i, t.exit_i, t.side), (260, 262, Side::Long));
        let pc = c[259].close;
        let want = (pc - c[260].open) / c[260].open - 0.001;
        assert!((t.ret - want).abs() < 1e-12, "{} vs {want}", t.ret);
    }

    #[test]
    fn a_gap_past_the_stop_is_taken_in_full_and_the_stop_comes_first() {
        let c = rising_then_gap();
        let p = Prepared::of(&c, |t| t / 100_000);
        // Long at 100 with the stop at 99: a later bar opening at 98 exits at 98, not 99.
        let mut c2 = c.clone();
        c2[262] = bar(100_600, 98.0, 98.5, 97.5, 98.2);
        let p2 = Prepared::of(&c2, |t| t / 100_000);
        let (j, r) = p2.follow(None, Side::Long, 100.0, 99.0, None, 261, 263, 0.0);
        assert_eq!(j, 262);
        assert!((r + 0.02).abs() < 1e-12, "{r}");
        // A bar that reaches both the stop and the target: the stop.
        let (_, r) = p.follow(
            None,
            Side::Long,
            c[261].open,
            c[261].low,
            Some(c[261].high),
            261,
            261,
            0.0,
        );
        assert!(r < 0.0, "{r}");
    }

    #[test]
    fn rules_respect_the_trend_filter() {
        // A steady rise: shorts are never allowed, so every trade is long.
        let c: Vec<Candle> = (0..2000)
            .map(|k| {
                let p = 100.0 + k as f64 * 0.02 + ((k as f64) * 0.7).sin() * 0.8;
                bar(
                    k * 300,
                    p,
                    p + 0.3,
                    p - 0.3,
                    p + ((k as f64) * 1.3).cos() * 0.2,
                )
            })
            .collect();
        let p = Prepared::of(&c, |t| t / 30_000);
        for rule in Rule::ALL {
            for t in p.trades(rule, |i| (i + 50).min(c.len() - 1), 0.0) {
                assert_eq!(t.side, Side::Long, "{rule:?} {t:?}");
                assert!(t.exit_i >= t.i && t.ret.is_finite());
            }
        }
        assert!(!p.trades(Rule::Macd, |i| i + 50, 0.0).is_empty());
    }

    #[test]
    fn the_account_stops_at_its_daily_target_and_costs_scale_with_leverage() {
        // The gap-down day: long at the open, yesterday's close is about +2.04% away.
        let c = rising_then_gap();
        let p = Prepared::of(&c, |t| t / 100_000);
        let last = c.len() - 1;
        let one = p.account_days(Rule::GapFade, 1.0, 0.10, 0.05, |_| last, 0.001);
        let five = p.account_days(Rule::GapFade, 5.0, 0.10, 0.05, |_| last, 0.001);
        let gap = c[259].close / c[260].open - 1.0;
        // At 1x: out at yesterday's close, the move less one cost.
        assert!(
            (one.last().unwrap().1 - (gap - 0.001)).abs() < 1e-12,
            "{one:?}"
        );
        // At 5x the move and the cost are both five times: 5 x (2.04% - 0.1%) = 9.7%, short of
        // the target, so out at yesterday's close.
        assert!(
            (five.last().unwrap().1 - 5.0 * (gap - 0.001)).abs() < 1e-12,
            "{five:?}"
        );
        // Without costs 5 x 2.04% passes 10%: the account's target comes first, exactly.
        let free = p.account_days(Rule::GapFade, 5.0, 0.10, 0.05, |_| last, 0.0);
        assert!((free.last().unwrap().1 - 0.10).abs() < 1e-9, "{free:?}");
        // A tiny target at 1x: hit, and costs are paid once on the way.
        let small = p.account_days(Rule::GapFade, 1.0, 0.005, 0.05, |_| last, 0.001);
        assert!((small.last().unwrap().1 - 0.005).abs() < 1e-9, "{small:?}");
    }

    #[test]
    fn the_account_stop_limits_a_losing_day() {
        // A long that falls: in at 100, the next bar opens at 97 (a gap past a 2% account stop).
        let mut c: Vec<Candle> = (0..260)
            .map(|k| {
                let x = 50.0 + k as f64 * 0.2;
                bar(k * 300, x, x + 0.2, x - 0.2, x + 0.01)
            })
            .collect();
        let pc = c.last().unwrap().close;
        let o = pc * 0.98;
        c.push(bar(100_000, o, o + 0.05, o, o));
        c.push(bar(100_300, o * 0.97, o * 0.97, o * 0.96, o * 0.965));
        c.push(bar(100_600, o * 0.965, o * 0.97, o * 0.96, o * 0.965));
        let p = Prepared::of(&c, |t| t / 100_000);
        let last = c.len() - 1;
        let d = p.account_days(Rule::GapFade, 5.0, 0.10, 0.02, |_| last, 0.0);
        // Five times a 3% gap: -15%, taken in full, worse than the 2% stop; one trade only.
        assert!(
            (d.last().unwrap().1 - 5.0 * (0.97 - 1.0)).abs() < 1e-9,
            "{d:?}"
        );
        // Never below the whole account.
        let wiped = p.account_days(Rule::GapFade, 50.0, 0.10, 0.02, |_| last, 0.0);
        assert_eq!(wiped.last().unwrap().1, -1.0);
    }

    #[test]
    fn wilder_atr_smooths_the_true_range() {
        let c: Vec<Candle> = (0..20).map(|k| bar(k, 10.0, 11.0, 9.0, 10.0)).collect();
        let a = atr_wilder(&c, 14);
        assert!(a[12].is_nan());
        assert!((a[13] - 2.0).abs() < 1e-12 && (a[19] - 2.0).abs() < 1e-12);
    }
}
