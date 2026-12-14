//! The lean (0.20, #276) as the API serves it: `gm_domain::analysis::lean` on a Yahoo chart, the
//! 5-Star check for single NSE/BSE shares, what buying now would look like, and a proven call in
//! its place when one exists.
use gm_domain::{
    PriceBar,
    analysis::{
        lean,
        setup::{self, Ohlcv},
        signals::{Advice, Basis, Stance},
    },
    indicators::ema_series,
};

/// What the "what to do" numbers are sized for: ₹10 lakh, as on the 5-Star card.
pub const CAPITAL: f64 = 1_000_000.0;
/// Days in a sparkline: about six weeks of closes.
pub const SPARK_DAYS: usize = 30;

/// The median value traded a day over the last year, when there is volume.
pub fn daily_value(bars: &[PriceBar]) -> Option<f64> {
    let mut v: Vec<f64> = bars[bars.len().saturating_sub(250)..]
        .iter()
        .map(|b| b.close * b.volume as f64)
        .filter(|v| *v > 0.0)
        .collect();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied()
}

pub fn spark(bars: &[PriceBar]) -> Vec<f64> {
    bars[bars.len().saturating_sub(SPARK_DAYS)..]
        .iter()
        .map(|b| b.adjusted_close())
        .collect()
}

/// The lean as JSON (null when the history is too short, or outside India's listings).
pub fn view(
    symbol: &str,
    bars: &[PriceBar],
    single: bool,
    news: Option<&crate::news_move::NewsMove>,
    advice: Option<&Advice>,
) -> serde_json::Value {
    // The lean is tested on NSE (Buy now +0.84% a month over the average share); on the S&P
    // 500 every lean group was flat (0.32), and other markets are untested. Elsewhere: no lean,
    // as Explore and the US boards already do; a proven call still shows on its own.
    if !crate::news_move::indian(symbol) && !advice.is_some_and(|a| a.basis == Basis::Proven) {
        return serde_json::Value::Null;
    }
    let closes: Vec<f64> = bars.iter().map(|b| b.adjusted_close()).collect();
    let five_star = (single && (symbol.ends_with(".NS") || symbol.ends_with(".BO")))
        .then(|| {
            let o: Vec<Ohlcv> = bars
                .iter()
                .map(|b| Ohlcv {
                    open: b.open,
                    high: b.high,
                    low: b.low,
                    close: b.close,
                    volume: b.volume as f64,
                })
                .collect();
            let raw: Vec<f64> = o.iter().map(|b| b.close).collect();
            let t = o.len().checked_sub(1)?;
            setup::check(
                &o,
                &ema_series(&raw, setup::TREND_FAST),
                &ema_series(&raw, setup::TREND_SLOW),
                t,
            )
            .map(|c| c.passes)
        })
        .flatten();
    let Some(mut l) = lean::lean(&closes, news.map(|n| n.stance), five_star) else {
        return serde_json::Value::Null;
    };
    // What the news was, with its link (shown on its own line; the News dot stays short).
    if let Some(d) = news.and_then(|n| n.driver.as_ref()) {
        l.driver = Some(d.clone());
    }
    // A proven call replaces the lean.
    if let Some(a) = advice.filter(|a| a.basis == Basis::Proven && a.stance != Stance::Hold) {
        l.action = if a.stance == Stance::Buy {
            lean::Action::BuyNow
        } else {
            lean::Action::Avoid
        };
        l.headline = a.headline.clone();
        l.proven = true;
        l.news_driven = false;
    }
    // Every instrument gets the trade and its replayed record, so a Wait or Avoid shows what
    // buying anyway has done on days like today.
    let todo = lean::todo(&closes, l.flip_level, CAPITAL, daily_value(bars));
    let mut v = serde_json::to_value(&l).unwrap_or_default();
    v["todo"] = serde_json::to_value(todo).unwrap_or_default();
    v["exit"] = crate::exchange::exit_of(&closes, Some(&l), bars.last().map(|b| b.date));
    v
}
