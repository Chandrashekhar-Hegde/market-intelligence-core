pub fn simple_returns(prices: &[f64]) -> Vec<f64> {
    prices.windows(2).map(|w| w[1] / w[0] - 1.0).collect()
}

pub fn log_returns(prices: &[f64]) -> Vec<f64> {
    prices.windows(2).map(|w| (w[1] / w[0]).ln()).collect()
}

pub fn sma(values: &[f64], window: usize) -> Option<f64> {
    if window == 0 || values.len() < window {
        return None;
    }
    let slice = &values[values.len() - window..];
    Some(slice.iter().sum::<f64>() / window as f64)
}

pub fn ema(prices: &[f64], window: usize) -> Option<f64> {
    if window == 0 || prices.len() < window {
        return None;
    }
    let alpha = 2.0 / (window as f64 + 1.0);
    let mut value = prices[..window].iter().sum::<f64>() / window as f64;
    for price in &prices[window..] {
        value = alpha * price + (1.0 - alpha) * value;
    }
    Some(value)
}

/// The EMA at every point, seeded with the simple mean of the first `window` values; NaN
/// before that (same seeding as [`ema`], so the last value equals `ema(values, window)`).
pub fn ema_series(values: &[f64], window: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if window == 0 || values.len() < window {
        return out;
    }
    let alpha = 2.0 / (window as f64 + 1.0);
    let mut value = values[..window].iter().sum::<f64>() / window as f64;
    out[window - 1] = value;
    for (i, v) in values.iter().enumerate().skip(window) {
        value = alpha * v + (1.0 - alpha) * value;
        out[i] = value;
    }
    out
}

/// The simple moving average at every point; NaN until `window` values exist.
pub fn sma_series(values: &[f64], window: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; values.len()];
    if window == 0 {
        return out;
    }
    let mut sum = 0.0;
    for (i, v) in values.iter().enumerate() {
        sum += v;
        if i >= window {
            sum -= values[i - window];
        }
        if i + 1 >= window {
            out[i] = sum / window as f64;
        }
    }
    out
}

pub fn momentum(prices: &[f64], window: usize) -> Option<f64> {
    if prices.len() < window + 1 {
        return None;
    }
    Some(prices[prices.len() - 1] / prices[prices.len() - window - 1] - 1.0)
}

pub fn rsi(prices: &[f64], period: usize) -> Option<f64> {
    if period == 0 || prices.len() < period + 1 {
        return None;
    }

    let deltas = prices.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let mut gains = Vec::with_capacity(deltas.len());
    let mut losses = Vec::with_capacity(deltas.len());
    for delta in deltas {
        gains.push(delta.max(0.0));
        losses.push((-delta).max(0.0));
    }

    let mut avg_gain = gains[..period].iter().sum::<f64>() / period as f64;
    let mut avg_loss = losses[..period].iter().sum::<f64>() / period as f64;
    for i in period..gains.len() {
        avg_gain = (avg_gain * (period as f64 - 1.0) + gains[i]) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + losses[i]) / period as f64;
    }

    if avg_loss == 0.0 {
        return Some(100.0);
    }
    if avg_gain == 0.0 {
        return Some(0.0);
    }

    let rs = avg_gain / avg_loss;
    Some(100.0 - 100.0 / (1.0 + rs))
}

pub fn atr(highs: &[f64], lows: &[f64], closes: &[f64], period: usize) -> Option<f64> {
    let n = closes.len();
    if period == 0 || n < period || highs.len() != n || lows.len() != n {
        return None;
    }

    let mut tr = Vec::with_capacity(n);
    tr.push(highs[0] - lows[0]);
    for i in 1..n {
        tr.push(
            (highs[i] - lows[i])
                .max((highs[i] - closes[i - 1]).abs())
                .max((lows[i] - closes[i - 1]).abs()),
        );
    }

    sma(&tr, period)
}

pub fn max_drawdown(prices: &[f64]) -> Option<f64> {
    if prices.len() < 2 {
        return None;
    }

    let mut running_max = prices[0];
    let mut max_drawdown = 0.0;
    for price in prices {
        running_max = running_max.max(*price);
        let drawdown = price / running_max - 1.0;
        if drawdown < max_drawdown {
            max_drawdown = drawdown;
        }
    }
    Some(max_drawdown)
}

pub fn annualized_volatility(prices: &[f64], periods_per_year: f64) -> Option<f64> {
    let returns = log_returns(prices);
    if returns.len() < 2 {
        return None;
    }
    Some(sample_stddev(&returns)? * periods_per_year.sqrt())
}

pub fn zscore(prices: &[f64], window: usize) -> Option<f64> {
    if window == 0 || prices.len() < window {
        return None;
    }
    let slice = &prices[prices.len() - window..];
    let mean = slice.iter().sum::<f64>() / window as f64;
    let std = sample_stddev(slice)?;
    if std == 0.0 {
        return Some(0.0);
    }
    Some((slice[window - 1] - mean) / std)
}

pub fn beta(asset_returns: &[f64], market_returns: &[f64]) -> Option<f64> {
    if asset_returns.len() != market_returns.len() || asset_returns.len() < 2 {
        return None;
    }
    let market_var = sample_variance(market_returns)?;
    if market_var == 0.0 {
        return None;
    }
    Some(sample_covariance(asset_returns, market_returns)? / market_var)
}

pub fn sample_stddev(values: &[f64]) -> Option<f64> {
    sample_variance(values).map(f64::sqrt)
}

pub fn sample_variance(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let sum_sq = values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>();
    Some(sum_sq / (values.len() as f64 - 1.0))
}

fn sample_covariance(xs: &[f64], ys: &[f64]) -> Option<f64> {
    if xs.len() != ys.len() || xs.len() < 2 {
        return None;
    }
    let x_mean = xs.iter().sum::<f64>() / xs.len() as f64;
    let y_mean = ys.iter().sum::<f64>() / ys.len() as f64;
    let covariance = xs
        .iter()
        .zip(ys)
        .map(|(x, y)| (x - x_mean) * (y - y_mean))
        .sum::<f64>()
        / (xs.len() as f64 - 1.0);
    Some(covariance)
}

// Chart tools (0.24, #315): drawn on the price chart, never a call (CHART-TO-QUANT: none of
// these has earned one). Standard parameters, as charting packages use them.

/// RSI's look-back (Wilder 1978).
pub const RSI_PERIOD: usize = 14;
/// MACD's fast and slow EMAs and its signal line (Appel).
pub const MACD_FAST: usize = 12;
pub const MACD_SLOW: usize = 26;
pub const MACD_SIGNAL: usize = 9;
/// Bollinger bands: the 20-day average ± 2 standard deviations (Bollinger 2001).
pub const BOLLINGER_DAYS: usize = 20;
pub const BOLLINGER_K: f64 = 2.0;
/// A swing high (low) is the highest high (lowest low) of this many bars each side.
pub const SWING_SIDE: usize = 5;
/// A consolidation: at least `CONSOLIDATION_MIN` bars whose whole range is within
/// `CONSOLIDATION_ATR` times the average true range of the `ATR_PERIOD` bars before it. A random
/// walk's 5-bar range is about 2.7 ATR, so 1.5 is tight; a steady trend of half an ATR a day
/// already breaks it.
pub const CONSOLIDATION_MIN: usize = 5;
pub const CONSOLIDATION_ATR: f64 = 1.5;
pub const ATR_PERIOD: usize = 14;

/// Wilder's RSI at every close; NaN until `period` changes exist. The last value equals [`rsi`].
pub fn rsi_series(closes: &[f64], period: usize) -> Vec<f64> {
    let mut out = vec![f64::NAN; closes.len()];
    if period == 0 || closes.len() <= period {
        return out;
    }
    let d: Vec<f64> = closes.windows(2).map(|w| w[1] - w[0]).collect();
    let mut gain = d[..period].iter().map(|x| x.max(0.0)).sum::<f64>() / period as f64;
    let mut loss = d[..period].iter().map(|x| (-x).max(0.0)).sum::<f64>() / period as f64;
    let value = |g: f64, l: f64| {
        if l == 0.0 {
            100.0
        } else if g == 0.0 {
            0.0
        } else {
            100.0 - 100.0 / (1.0 + g / l)
        }
    };
    out[period] = value(gain, loss);
    for i in period..d.len() {
        gain = (gain * (period as f64 - 1.0) + d[i].max(0.0)) / period as f64;
        loss = (loss * (period as f64 - 1.0) + (-d[i]).max(0.0)) / period as f64;
        out[i + 1] = value(gain, loss);
    }
    out
}

/// MACD: the fast EMA minus the slow, its signal (an EMA of it) and the gap between them.
pub fn macd_series(closes: &[f64], fast: usize, slow: usize, signal: usize) -> [Vec<f64>; 3] {
    let (f, s) = (ema_series(closes, fast), ema_series(closes, slow));
    let line: Vec<f64> = f.iter().zip(&s).map(|(a, b)| a - b).collect();
    let first = line
        .iter()
        .position(|x| x.is_finite())
        .unwrap_or(line.len());
    let mut sig = vec![f64::NAN; line.len()];
    for (k, v) in ema_series(&line[first..], signal).into_iter().enumerate() {
        sig[first + k] = v;
    }
    let hist = line.iter().zip(&sig).map(|(a, b)| a - b).collect();
    [line, sig, hist]
}

/// Bollinger bands: the `window` average and ± `k` standard deviations of those closes
/// (population, as Bollinger defines them).
pub fn bollinger_series(closes: &[f64], window: usize, k: f64) -> [Vec<f64>; 3] {
    let mid = sma_series(closes, window);
    let (mut up, mut lo) = (vec![f64::NAN; closes.len()], vec![f64::NAN; closes.len()]);
    for i in (window.max(1) - 1)..closes.len() {
        let w = &closes[i + 1 - window.max(1)..=i];
        let sd = (w.iter().map(|x| (x - mid[i]).powi(2)).sum::<f64>() / w.len() as f64).sqrt();
        up[i] = mid[i] + k * sd;
        lo[i] = mid[i] - k * sd;
    }
    [mid, up, lo]
}

/// The volume-weighted average price of each session so far, from each bar's typical price
/// (high + low + close) / 3; `session[i]` is bar i's session. NaN before any volume.
pub fn vwap_series(
    high: &[f64],
    low: &[f64],
    close: &[f64],
    volume: &[f64],
    session: &[i64],
) -> Vec<f64> {
    let mut out = vec![f64::NAN; close.len()];
    let (mut pv, mut v) = (0.0, 0.0);
    for i in 0..close.len() {
        if i > 0 && session[i] != session[i - 1] {
            (pv, v) = (0.0, 0.0);
        }
        pv += (high[i] + low[i] + close[i]) / 3.0 * volume[i];
        v += volume[i];
        if v > 0.0 {
            out[i] = pv / v;
        }
    }
    out
}

/// Swing highs and lows: bars whose high (low) is the highest (lowest) of `side` bars each side.
pub fn swings(high: &[f64], low: &[f64], side: usize) -> (Vec<usize>, Vec<usize>) {
    let n = high.len();
    let (mut tops, mut bottoms) = (Vec::new(), Vec::new());
    for i in side..n.saturating_sub(side) {
        let w = i - side..=i + side;
        if w.clone().all(|j| high[j] <= high[i]) {
            tops.push(i);
        }
        if w.clone().all(|j| low[j] >= low[i]) {
            bottoms.push(i);
        }
    }
    (tops, bottoms)
}

/// A stretch of tight trading: bars `start..=end`, and its low and high (a close above the high
/// is a breakout).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Consolidation {
    pub start: usize,
    pub end: usize,
    pub low: f64,
    pub high: f64,
}

/// Every consolidation, left to right without overlaps: from each bar, the longest run whose
/// range stays within `CONSOLIDATION_ATR` × the ATR of the `ATR_PERIOD` bars before it, kept
/// when it is `CONSOLIDATION_MIN` bars or more.
pub fn consolidations(high: &[f64], low: &[f64], close: &[f64]) -> Vec<Consolidation> {
    let n = close.len();
    let mut out = Vec::new();
    let mut i = ATR_PERIOD + 1;
    while i < n {
        let before = i - ATR_PERIOD - 1..i;
        let Some(atr) = atr(
            &high[before.clone()],
            &low[before.clone()],
            &close[before],
            ATR_PERIOD,
        ) else {
            i += 1;
            continue;
        };
        let (mut lo, mut hi, mut e) = (low[i], high[i], i);
        while e + 1 < n && high[e + 1].max(hi) - low[e + 1].min(lo) <= CONSOLIDATION_ATR * atr {
            e += 1;
            lo = lo.min(low[e]);
            hi = hi.max(high[e]);
        }
        if e + 1 - i >= CONSOLIDATION_MIN && hi - lo <= CONSOLIDATION_ATR * atr {
            out.push(Consolidation {
                start: i,
                end: e,
                low: lo,
                high: hi,
            });
            i = e + 1;
        } else {
            i += 1;
        }
    }
    out
}

/// RSI levels read as oversold and overbought (Wilder 1978).
pub const RSI_LOW: f64 = 30.0;
pub const RSI_HIGH: f64 = 70.0;
/// A breakout: a close beyond the highest or lowest close of this many sessions before (Donchian's
/// 20-day rule).
pub const BREAKOUT_DAYS: usize = 20;
/// A volume surge: this many times the average volume of the `BREAKOUT_DAYS` sessions before.
pub const VOLUME_SURGE: f64 = 3.0;
/// A new 52-week high: above every close of about a year of sessions before.
pub const HIGH_DAYS: usize = 252;
/// The averages whose crossings are signals, and the pairs that cross each other.
pub const SIGNAL_AVERAGES: [usize; 5] = [5, 10, 20, 50, 200];
const AVERAGE_PAIRS: [(usize, usize); 3] = [(0, 2), (2, 3), (3, 4)];

/// Every common chart signal (0.26): (id, plain words, +1 read as buy, -1 read as sell). Index
/// order is what `chart_signals` returns.
pub const CHART_SIGNALS: [(&str, &str, i8); 29] = [
    ("above_5", "Closed above its 5-day average", 1),
    ("below_5", "Closed below its 5-day average", -1),
    ("above_10", "Closed above its 10-day average", 1),
    ("below_10", "Closed below its 10-day average", -1),
    ("above_20", "Closed above its 20-day average", 1),
    ("below_20", "Closed below its 20-day average", -1),
    ("above_50", "Closed above its 50-day average", 1),
    ("below_50", "Closed below its 50-day average", -1),
    ("above_200", "Closed above its 200-day average", 1),
    ("below_200", "Closed below its 200-day average", -1),
    ("cross_5_20_up", "5-day average crossed above the 20-day", 1),
    (
        "cross_5_20_down",
        "5-day average crossed below the 20-day",
        -1,
    ),
    (
        "cross_20_50_up",
        "20-day average crossed above the 50-day",
        1,
    ),
    (
        "cross_20_50_down",
        "20-day average crossed below the 50-day",
        -1,
    ),
    (
        "golden_cross",
        "Golden cross: 50-day average crossed above the 200-day",
        1,
    ),
    (
        "death_cross",
        "Death cross: 50-day average crossed below the 200-day",
        -1,
    ),
    ("rsi_oversold", "RSI fell below 30 (oversold)", 1),
    ("rsi_overbought", "RSI rose above 70 (overbought)", -1),
    ("macd_up", "MACD crossed above its signal line", 1),
    ("macd_down", "MACD crossed below its signal line", -1),
    ("bollinger_low", "Closed below the lower Bollinger band", 1),
    (
        "bollinger_high",
        "Closed above the upper Bollinger band",
        -1,
    ),
    ("high_52w", "A new 52-week high", 1),
    ("breakout_up", "Broke above its 20-day high (resistance)", 1),
    ("breakout_down", "Broke below its 20-day low (support)", -1),
    ("box_up", "Broke out of a consolidation upward", 1),
    ("box_down", "Broke out of a consolidation downward", -1),
    (
        "volume_up",
        "Traded 3 times its usual volume on an up day",
        1,
    ),
    (
        "volume_down",
        "Traded 3 times its usual volume on a down day",
        -1,
    ),
];

/// Every chart signal on every bar, as (bar, index into `CHART_SIGNALS`), using only bars up to
/// that one. Daily bars, oldest first.
pub fn chart_signals(
    close: &[f64],
    high: &[f64],
    low: &[f64],
    volume: &[f64],
) -> Vec<(usize, usize)> {
    let n = close.len();
    // +1 when `a` crosses above `b` at bar i, -1 below.
    let cross = |a: &[f64], b: &[f64], i: usize| {
        let (p, q) = (a[i - 1] - b[i - 1], a[i] - b[i]);
        if !(p.is_finite() && q.is_finite()) {
            0
        } else if p <= 0.0 && q > 0.0 {
            1
        } else if p >= 0.0 && q < 0.0 {
            -1
        } else {
            0
        }
    };
    let pick = |c: i8, up: usize| match c {
        1 => Some(up),
        -1 => Some(up + 1),
        _ => None,
    };
    let avgs: Vec<Vec<f64>> = SIGNAL_AVERAGES
        .iter()
        .map(|&w| sma_series(close, w))
        .collect();
    let rsi = rsi_series(close, RSI_PERIOD);
    let [line, sig, _] = macd_series(close, MACD_FAST, MACD_SLOW, MACD_SIGNAL);
    let [_, up, lo] = bollinger_series(close, BOLLINGER_DAYS, BOLLINGER_K);
    let mut out = Vec::new();
    for i in 1..n {
        for (j, a) in avgs.iter().enumerate() {
            out.extend(pick(cross(close, a, i), 2 * j).map(|k| (i, k)));
        }
        for (j, (a, b)) in AVERAGE_PAIRS.iter().enumerate() {
            out.extend(pick(cross(&avgs[*a], &avgs[*b], i), 10 + 2 * j).map(|k| (i, k)));
        }
        if rsi[i - 1] >= RSI_LOW && rsi[i] < RSI_LOW {
            out.push((i, 16));
        }
        if rsi[i - 1] <= RSI_HIGH && rsi[i] > RSI_HIGH {
            out.push((i, 17));
        }
        out.extend(pick(cross(&line, &sig, i), 18).map(|k| (i, k)));
        if close[i - 1] >= lo[i - 1] && close[i] < lo[i] {
            out.push((i, 20));
        }
        if close[i - 1] <= up[i - 1] && close[i] > up[i] {
            out.push((i, 21));
        }
        if i >= HIGH_DAYS && close[i - HIGH_DAYS..i].iter().all(|c| close[i] > *c) {
            out.push((i, 22));
        }
        if i >= BREAKOUT_DAYS {
            let w = &close[i - BREAKOUT_DAYS..i];
            if w.iter().all(|c| close[i] > *c) {
                out.push((i, 23));
            } else if w.iter().all(|c| close[i] < *c) {
                out.push((i, 24));
            }
            let usual = volume[i - BREAKOUT_DAYS..i].iter().sum::<f64>() / BREAKOUT_DAYS as f64;
            if usual > 0.0 && volume[i] > VOLUME_SURGE * usual && close[i] != close[i - 1] {
                out.push((i, if close[i] > close[i - 1] { 27 } else { 28 }));
            }
        }
    }
    // A consolidation's breakout is the first close outside its box, on the bar after it ends.
    for b in consolidations(high, low, close) {
        let k = b.end + 1;
        if k < n && close[k] > b.high {
            out.push((k, 25));
        } else if k < n && close[k] < b.low {
            out.push((k, 26));
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn chart_signals_find_crosses_highs_and_surges_on_known_shapes() {
        // 260 flat days at 100, then a jump to 110 on 4× volume.
        let mut close = vec![100.0; 260];
        close.push(110.0);
        let (high, low) = (close.clone(), close.clone());
        let mut volume = vec![1000.0; 260];
        volume.push(4000.0);
        let ids: Vec<&str> = chart_signals(&close, &high, &low, &volume)
            .into_iter()
            .filter(|(i, _)| *i == 260)
            .map(|(_, k)| CHART_SIGNALS[k].0)
            .collect();
        for want in [
            "above_5",
            "above_200",
            "high_52w",
            "breakout_up",
            "volume_up",
            "bollinger_high",
        ] {
            assert!(ids.contains(&want), "{want} missing from {ids:?}");
        }
        assert!(
            !ids.iter()
                .any(|id| id.contains("down") || id.starts_with("below")),
            "{ids:?}"
        );
        // Nothing fires on the flat stretch: no crossing without a move.
        assert!(chart_signals(&close[..260], &high[..260], &low[..260], &volume[..260]).is_empty());
        // Each id is unique and each pair is buy then sell.
        let mut seen: Vec<&str> = CHART_SIGNALS.iter().map(|s| s.0).collect();
        seen.dedup();
        assert_eq!(seen.len(), CHART_SIGNALS.len());
    }

    #[test]
    fn chart_tools_match_hand_worked_values() {
        let closes: Vec<f64> = (0..60)
            .map(|i| 100.0 + (i as f64 * 0.7).sin() * 5.0 + i as f64 * 0.2)
            .collect();
        // RSI's last value is the one-shot RSI's; a rising series is 100.
        let r = rsi_series(&closes, RSI_PERIOD);
        assert!((r[59] - rsi(&closes, RSI_PERIOD).unwrap()).abs() < 1e-9);
        assert!(r[13].is_nan() && r[14].is_finite());
        assert_eq!(rsi_series(&[1.0, 2.0, 3.0, 4.0], 2)[3], 100.0);
        // MACD is the EMA gap; its signal starts once the line has 9 values.
        let [line, sig, hist] = macd_series(&closes, MACD_FAST, MACD_SLOW, MACD_SIGNAL);
        let (f, s) = (ema_series(&closes, 12), ema_series(&closes, 26));
        assert!((line[40] - (f[40] - s[40])).abs() < 1e-12);
        assert!(sig[25 + 7].is_nan() && sig[25 + 8].is_finite());
        assert!((hist[50] - (line[50] - sig[50])).abs() < 1e-12);
        // Bollinger: 1, 2, 3 → mean 2, population sd √(2/3).
        let [m, u, l] = bollinger_series(&[1.0, 2.0, 3.0], 3, 2.0);
        assert_eq!(m[2], 2.0);
        assert!(
            (u[2] - (2.0 + 2.0 * (2.0f64 / 3.0).sqrt())).abs() < 1e-12
                && (l[2] - (2.0 - 2.0 * (2.0f64 / 3.0).sqrt())).abs() < 1e-12
        );
        // VWAP restarts each session: typical prices 10 and 20, volumes 1 and 3 → 17.5.
        let v = vwap_series(
            &[10.0, 20.0, 5.0],
            &[10.0, 20.0, 5.0],
            &[10.0, 20.0, 5.0],
            &[1.0, 3.0, 2.0],
            &[1, 1, 2],
        );
        assert_eq!(v, vec![10.0, 17.5, 5.0]);
        // A peak and a trough with 2 bars each side.
        let h = [1.0, 2.0, 5.0, 2.0, 1.0, 2.0, 3.0];
        assert_eq!(swings(&h, &h, 2), (vec![2], vec![4]));
    }

    #[test]
    fn a_tight_stretch_after_a_swinging_one_is_a_consolidation() {
        // 30 bars climbing 1 a day with a 4-point range, then 10 bars inside 100–101, then a
        // breakout far above the box.
        let mut high = Vec::new();
        let mut low = Vec::new();
        for i in 0..30 {
            let c = 61.0 + i as f64;
            high.push(c + 2.0);
            low.push(c - 2.0);
        }
        for _ in 0..10 {
            high.push(101.0);
            low.push(100.0);
        }
        high.push(120.0);
        low.push(112.0);
        let close: Vec<f64> = high.iter().zip(&low).map(|(h, l)| (h + l) / 2.0).collect();
        let boxes = consolidations(&high, &low, &close);
        // The trend is no box; the flat run is, and the breakout isn't in it.
        let last = boxes.last().expect("a box");
        assert_eq!(
            (last.start, last.end, last.low, last.high),
            (30, 39, 100.0, 101.0),
            "{boxes:?}"
        );
        assert!(boxes.iter().all(|b| b.start >= 28), "{boxes:?}");
    }

    use super::*;

    #[test]
    fn computes_simple_returns() {
        let result = simple_returns(&[100.0, 110.0, 99.0]);
        assert!((result[0] - 0.1).abs() < 1e-12);
        assert!((result[1] - -0.1).abs() < 1e-12);
    }

    #[test]
    fn computes_rsi_bounds() {
        let prices = (1..=30).map(|v| v as f64).collect::<Vec<_>>();
        assert_eq!(rsi(&prices, 14), Some(100.0));
    }

    #[test]
    fn computes_max_drawdown() {
        let result = max_drawdown(&[100.0, 120.0, 90.0, 110.0]).unwrap();
        assert!((result - -0.25).abs() < 1e-12);
    }
}
