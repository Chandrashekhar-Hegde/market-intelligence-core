//! Why, from five sides (0.26, the business added in 0.27): what the maths, the news, the market,
//! the company and its business against its industry say about one NSE share. `GET /api/v1/why?symbol=`; "Buy today" (`suggest`) uses the same sides.
//!
//! Only the maths side is tested (the lean's NSE record); the news and company sides are reasons
//! that can hold a share back, never make it Buy now on their own (the evidence ladder).
use axum::{
    Json,
    extract::{Query, State},
};
use gm_domain::analysis::lean::Action;

use crate::AppState;

/// The lean's NSE records (`bin/lean_study`, 0.26).
const BUY_RECORD: &str = "On NSE since 2016, shares rising and calm like this beat the average share by 0.84% a month, in both halves of the decade. A lean, not a proven edge.";
const AVOID_RECORD: &str = "On NSE since 2016, shares the lean said to avoid trailed the average share by 1.00% a month, in both halves of the decade.";

/// NIFTY 50 against its 200-day average, and the small-cap cycle, from the stored index closes.
pub fn market(store: &crate::exchange::Store) -> (i8, String) {
    let nifty: Vec<f64> = store.indices.values().map(|v| v[0]).collect();
    let small: Vec<f64> = store.indices.values().map(|v| v[1]).collect();
    let trend = (nifty.len() >= 200).then(|| {
        let avg = nifty[nifty.len() - 200..].iter().sum::<f64>() / 200.0;
        nifty[nifty.len() - 1] / avg - 1.0
    });
    // Small caps against their high over the stored two years (NIFTY Smallcap 100).
    let small_fall = (small.len() >= 200).then(|| {
        small[small.len() - 1] / small.iter().copied().fold(f64::NEG_INFINITY, f64::max) - 1.0
    });
    match (trend, small_fall) {
        (Some(t), Some(fall)) => (
            if t > 0.0 { 1 } else { -1 },
            format!(
                "NIFTY 50 is {:.1}% {} its 200-day average; small caps are {:.0}% under their 2-year high.",
                t.abs() * 100.0,
                if t > 0.0 { "above" } else { "below" },
                -fall * 100.0
            ),
        ),
        _ => (0, "The market's trend is still loading.".to_string()),
    }
}

/// The four sides for an NSE symbol ("CUPID" or "CUPID.NS"), whether the company has a red flag,
/// and its name, price, 12-1 rise and exits. None when NSE's files don't have it.
pub struct Why {
    pub symbol: String,
    pub name: String,
    pub price: f64,
    pub momentum: Option<f64>,
    pub action: Option<Action>,
    pub exit: serde_json::Value,
    pub red_flag: bool,
    pub sides: serde_json::Value,
}

pub async fn read(
    state: &AppState,
    symbol: &str,
    overlay: &std::collections::HashMap<String, crate::news_move::NewsLean>,
) -> Option<Why> {
    // A BSE listing is the same company as its NSE one: NSE's files answer for both.
    let bare = symbol
        .trim_end_matches(".NS")
        .trim_end_matches(".BO")
        .to_string();
    let (name, price, momentum, lean, exit, market_side) = {
        let guard = state.exchange.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let row = screened.iter().find(|s| s.symbol == bare)?;
        let pts = store.series.get(&bare)?;
        let lean = crate::exchange::lean_now(pts, None, store.days.last().copied());
        (
            store
                .names
                .get(&bare)
                .cloned()
                .unwrap_or_else(|| bare.clone()),
            row.last_close,
            row.momentum_12_1,
            row.lean,
            lean["exit"].clone(),
            market(store),
        )
    };
    let news = overlay.get(&bare);
    let action = news.map(|o| o.action).or(lean);
    let (profile, _facts, _events, view) = crate::company::read(state, &format!("{bare}.NS")).await;
    let rise = momentum.map_or(String::new(), |m| {
        format!(
            " It {} {:.0}% over the year to a month ago.",
            if m >= 0.0 { "rose" } else { "fell" },
            m.abs() * 100.0
        )
    });
    let maths = match lean {
        Some(Action::BuyNow) => (
            1,
            format!("Leans Buy now: rising and calm.{rise} {BUY_RECORD}"),
        ),
        Some(Action::Avoid) => (
            -1,
            format!("Leans Avoid: falling or swinging hard.{rise} {AVOID_RECORD}"),
        ),
        Some(Action::Wait) => (0, format!("Leans Wait: no clear trend.{rise}")),
        None => (0, format!("Too little history for a lean.{rise}")),
    };
    let news_side = match news.and_then(|o| o.driver.as_ref().map(|d| (o.action, d))) {
        Some((a, d)) => (
            if a == Action::BuyNow { 1 } else { -1 },
            d.words.clone(),
            d.url.clone(),
        ),
        // Worded so it never contradicts a news light above: news can be good or bad without
        // changing the lean (0.30 UI walk).
        None => (0, "No news changed its lean today.".to_string(), None),
    };
    // The business against its industry (0.27): its strongest reason, up or down first.
    let biz = profile
        .as_deref()
        .map(|p| crate::company::business_of(state, &bare, p).2);
    let biz_side = biz.as_ref().map(|b| {
        let top = b
            .reasons
            .iter()
            .find(|r| r.direction != 0)
            .or_else(|| b.reasons.first())
            .map_or("Its numbers aren't out yet.".to_string(), |r| {
                r.text.clone()
            });
        (b.direction, top)
    });
    let company = view
        .red_flags
        .first()
        .or_else(|| view.reasons.iter().find(|r| r.direction > 0))
        .or_else(|| view.reasons.first());
    let sides = serde_json::json!([
        {"side": "Maths", "direction": maths.0, "rung": "lean", "text": maths.1},
        {"side": "News", "direction": news_side.0, "rung": "untested", "text": news_side.1, "url": news_side.2},
        {"side": "Market", "direction": market_side.0, "rung": "context", "text": market_side.1},
        {"side": "Company", "direction": view.direction, "rung": "untested",
         "text": company.map_or("Nothing notable in its numbers or announcements.".to_string(), |r| r.text.clone()),
         "url": company.and_then(|r| r.url.clone()),
         "industry": profile.as_ref().and_then(|p| p.industry.clone())},
        {"side": "Business", "direction": biz_side.as_ref().map_or(0, |b| b.0), "rung": "untested",
         "text": biz_side.map_or("Its numbers aren't out yet.".to_string(), |b| b.1)},
    ]);
    Some(Why {
        symbol: bare,
        name,
        price,
        momentum,
        action,
        exit,
        red_flag: !view.red_flags.is_empty(),
        sides,
    })
}

/// What to do, from the four sides: the maths leads; a company red flag or news against it holds
/// a Buy now back.
pub fn verdict(action: Option<Action>, red_flag: bool, news_against: bool) -> &'static str {
    match action {
        Some(Action::BuyNow) if red_flag => {
            "So: wait. The maths leans Buy now, but the company has a red flag."
        }
        Some(Action::BuyNow) => {
            "So: it leans Buy now, and nothing on the other sides holds it back."
        }
        Some(Action::Avoid) => "So: avoid it for now; the maths leans against it.",
        Some(Action::Wait) if news_against => "So: wait. Today's news is against it.",
        _ => "So: wait. Nothing points clearly either way.",
    }
}

#[derive(serde::Deserialize)]
pub struct Q {
    symbol: String,
}

/// The trend study (`bin/trend_study`, 0.27): did the last year's move, or the 200-day average,
/// tell the next month for currencies, metals, energy and crypto?
const TREND_STUDY: &str = include_str!("trend_study.json");

/// The trend over a year and against the 200-day average, in words.
fn trend_words(closes: &[f64]) -> (i8, String) {
    let n = closes.len();
    if n < 253 {
        return (0, "Less than a year of prices.".into());
    }
    let year = closes[n - 1] / closes[n - 253] - 1.0;
    let avg = closes[n - 200..].iter().sum::<f64>() / 200.0;
    let gap = closes[n - 1] / avg - 1.0;
    (
        if year > 0.0 && gap > 0.0 {
            1
        } else if year < 0.0 && gap < 0.0 {
            -1
        } else {
            0
        },
        format!(
            "{} {:.1}% over the year; {:.1}% {} its 200-day average.",
            if year >= 0.0 { "Up" } else { "Down" },
            year.abs() * 100.0,
            gap.abs() * 100.0,
            if gap >= 0.0 { "above" } else { "below" }
        ),
    )
}

/// Why for anything NSE's files don't hold (0.27): another market's share, a currency, a metal,
/// energy or a coin, each by its own logic.
async fn other(state: &AppState, symbol: &str) -> Option<serde_json::Value> {
    use gm_domain::asset::AssetClass as C;
    let chart = state.yahoo.chart(symbol, "10y").await.ok()?;
    let meta = &chart.meta;
    let closes: Vec<f64> = chart
        .bars
        .iter()
        .map(|b| b.adjusted_close())
        .filter(|c| *c > 0.0)
        .collect();
    let class = gm_domain::asset::classify(
        symbol,
        meta.instrument_type.as_deref(),
        meta.name.as_deref(),
    );
    let name = meta.name.clone().unwrap_or_else(|| symbol.to_string());
    let (trend_dir, trend) = trend_words(&closes);
    let lean = gm_domain::analysis::lean::lean(&closes, None, None).map(|l| l.action);
    match class {
        C::Currency | C::Metal | C::Energy | C::Crypto | C::Future => {
            let label = match class {
                C::Currency => "Currencies",
                C::Metal => "Metals",
                C::Energy => "Energy",
                _ => "Crypto",
            };
            let study: serde_json::Value = serde_json::from_str(TREND_STUDY).unwrap_or_default();
            let row = study["rows"].as_array().and_then(|r| {
                r.iter()
                    .find(|x| x["class"] == label && x["rule"] == "12 months")
            });
            let record = row.map_or("Not tested.".to_string(), |r| {
                format!(
                    "On Yahoo's last 10 years of {}, the year's direction told nothing about the next month (gap {:+.2}%, t {:.1}){}.",
                    label.to_lowercase(),
                    // Round first, so a tiny negative reads "0.00", not "−0.00".
                    ((r["gap"].as_f64().unwrap_or(0.0) * 1e4).round() / 1e2) + 0.0,
                    ((r["t"].as_f64().unwrap_or(0.0) * 10.0).round() / 10.0) + 0.0,
                    if r["passes"] == true { "" } else { ": no tested rule" }
                )
            });
            // What usually moves it, with today's reading.
            let dollar = state.yahoo.chart("DX-Y.NYB", "1y").await.ok().map(|c| {
                let d: Vec<f64> = c.bars.iter().map(|b| b.adjusted_close()).collect();
                let n = d.len();
                let three = if n > 63 {
                    d[n - 1] / d[n - 64] - 1.0
                } else {
                    0.0
                };
                format!(
                    "The US dollar index is {} {:.1}% over 3 months.",
                    if three >= 0.0 { "up" } else { "down" },
                    three.abs() * 100.0
                )
            });
            let drivers = match class {
                C::Currency => {
                    "A pair moves with the two countries' interest rates and trade; the rupee also with crude oil and foreign money flowing into Indian shares."
                }
                C::Metal => {
                    "Metals priced in dollars tend to move against the dollar; gold also with real interest rates and fear, copper with factories' demand."
                }
                C::Energy => {
                    "Oil and gas move with supply decisions (OPEC+), stocks held and the economy's demand."
                }
                _ => {
                    "Coins move with risk appetite and flows into them; there are no earnings to anchor a price."
                }
            };
            Some(serde_json::json!({
                "available": true, "symbol": symbol, "name": name, "action": serde_json::Value::Null,
                "title": format!("Why, for {}", match class { C::Currency => "a currency", C::Metal => "a metal", C::Energy => "energy", _ => "a coin" }),
                "red_flag": false,
                "verdict": "So: no tested edge for the next month either way: don't trade it on its trend. For holding it for years, see the 3-year answer below.",
                "sides": [
                    {"side": "Trend", "direction": trend_dir, "rung": "tested-none", "text": format!("{trend} {record}")},
                    {"side": "Drivers", "direction": 0, "rung": "context",
                     "text": format!("{drivers} {}", dollar.unwrap_or_default()).trim().to_string()},
                    {"side": "How to hold it", "direction": 0, "rung": "context",
                     "text": gm_domain::asset::route(symbol, class).unwrap_or_else(|| "No Indian route recorded for it.".to_string())},
                ],
                "how": "Currencies, metals, energy and coins have no company, earnings or (for currencies) volume, so the share rules don't apply; their own rule, the trend, was tested and found nothing.",
            }))
        }
        _ => {
            // A share elsewhere (or an index or fund): the lean's votes, with no tested record here.
            let maths = match lean {
                Some(Action::BuyNow) => (1, "Leans Buy now: rising and calm."),
                Some(Action::Avoid) => (-1, "Leans Avoid: falling or swinging hard."),
                Some(Action::Wait) => (0, "Leans Wait: no clear trend."),
                None => (0, "Too little history for a lean."),
            };
            let benchmark = gm_integrations::markets::default_benchmark(
                symbol,
                meta.instrument_type.as_deref(),
                meta.currency.as_deref(),
            );
            let market = match benchmark {
                Some((index, index_name)) => match state.yahoo.chart(index, "2y").await {
                    Ok(c) => {
                        let d: Vec<f64> = c.bars.iter().map(|b| b.adjusted_close()).collect();
                        let (dir, words) = trend_words(&d);
                        (dir, format!("{index_name}: {words}"))
                    }
                    Err(_) => (0, format!("{index_name}: not read just now.")),
                },
                None => (0, "No home index recorded.".to_string()),
            };
            let (company, business) = if class == C::Share {
                let (profile, _, _, view) = crate::company::read(state, symbol).await;
                let top = view
                    .red_flags
                    .first()
                    .or_else(|| view.reasons.iter().find(|r| r.direction > 0))
                    .or_else(|| view.reasons.first());
                let biz = profile
                    .as_deref()
                    .map(|p| crate::company::business_of(state, symbol, p).2);
                let biz_top = biz.as_ref().and_then(|b| {
                    b.reasons
                        .iter()
                        .find(|r| r.direction != 0)
                        .or_else(|| b.reasons.first())
                });
                (
                    Some((
                        view.direction,
                        top.map_or("Nothing notable in its numbers.".to_string(), |r| {
                            r.text.clone()
                        }),
                    )),
                    Some((
                        biz.as_ref().map_or(0, |b| b.direction),
                        biz_top.map_or("Its numbers aren't out yet.".to_string(), |r| {
                            r.text.clone()
                        }),
                    )),
                )
            } else {
                (None, None)
            };
            // A US listing (no exchange suffix, in dollars): the lean was tested there and failed
            // (bin/lean_study --market us, 0.28: Buy now −0.00% a month over the average share).
            let us = !symbol.contains('.') && meta.currency.as_deref() == Some("USD");
            let (rung, record) = if us {
                (
                    "tested-none",
                    "Tested on today's S&P 500 shares since 2016, the lean showed no edge there: shares it said to buy did no better than the average share.",
                )
            } else {
                (
                    "untested-here",
                    "The lean was tested on NSE shares only, not on this market.",
                )
            };
            // In the US the lean showed no edge (0.29): its lights as facts, no Buy now / Avoid.
            let maths: (i8, String) = if us {
                (0, crate::boards::lights(&closes).unwrap_or_default())
            } else {
                (maths.0, maths.1.to_string())
            };
            let mut sides = vec![
                serde_json::json!({"side": "Maths", "direction": maths.0, "rung": rung,
                    "text": format!("{} {trend} {record}", maths.1)}),
                serde_json::json!({"side": "Market", "direction": market.0, "rung": "context", "text": market.1}),
            ];
            if let Some((d, t)) = company {
                sides.push(serde_json::json!({"side": "Company", "direction": d, "rung": "untested", "text": t}));
            }
            if let Some((d, t)) = business {
                sides.push(serde_json::json!({"side": "Business", "direction": d, "rung": "untested", "text": format!("{t} (its own numbers: no peers read on this market)")}));
            }
            Some(serde_json::json!({
                "available": true, "symbol": symbol, "name": name, "action": lean,
                "title": "Why, from its sides", "red_flag": false,
                "verdict": "So: no tested rule on this market. The lean is a pattern from NSE; here it is untested.",
                "sides": sides,
                "how": "The lean and its records come from NSE's files; on this market nothing has been tested, so every side here is a reason, not an edge.",
            }))
        }
    }
}

/// `GET /api/v1/why?symbol=`: NSE shares from NSE's files; anything else by its own logic.
pub async fn route(State(state): State<AppState>, Query(q): Query<Q>) -> Json<serde_json::Value> {
    let overlay = crate::news_move::nse_overlay(&state).await;
    Json(match read(&state, &q.symbol, &overlay).await {
        Some(w) => serde_json::json!({
            "title": "Why, from five sides",
            "available": true, "symbol": w.symbol, "name": w.name, "action": w.action,
            "red_flag": w.red_flag,
            "verdict": verdict(w.action, w.red_flag, w.sides[1]["direction"] == -1),
            "sides": w.sides,
            "how": "Only the maths side is tested on NSE; the news, the company and its business are reasons that can hold a share back, never make it Buy now on their own.",
        }),
        None => match other(&state, &q.symbol).await {
            Some(v) => v,
            None => serde_json::json!({"available": false, "symbol": q.symbol}),
        },
    })
}

#[cfg(test)]
mod tests {
    use gm_domain::analysis::lean::Action;

    #[test]
    fn a_red_flag_holds_a_buy_now_back() {
        assert!(super::verdict(Some(Action::BuyNow), true, false).starts_with("So: wait."));
        assert!(
            super::verdict(Some(Action::BuyNow), false, false).starts_with("So: it leans Buy now")
        );
        assert!(super::verdict(Some(Action::Avoid), false, false).starts_with("So: avoid"));
        assert_eq!(
            super::verdict(Some(Action::Wait), false, true),
            "So: wait. Today's news is against it."
        );
    }
}
