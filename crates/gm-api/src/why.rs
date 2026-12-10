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
const BUY_RECORD: &str = "On NSE since 2016, shares rising and calm like this beat the average share by 0.84% a month (t 2.9), in both halves of the decade. A lean, not a proven edge.";
const AVOID_RECORD: &str = "On NSE since 2016, shares the lean said to avoid trailed the average share by 1.00% a month (t −5.6).";

/// NIFTY 50 against its 200-day average, and the small-cap cycle, from the stored index closes.
pub fn market(store: &crate::exchange::Store) -> (i8, String) {
    let nifty: Vec<f64> = store.indices.values().map(|v| v[0]).collect();
    let small: Vec<f64> = store.indices.values().map(|v| v[1]).collect();
    let trend = (nifty.len() >= 200).then(|| {
        let avg = nifty[nifty.len() - 200..].iter().sum::<f64>() / 200.0;
        nifty[nifty.len() - 1] / avg - 1.0
    });
    match (trend, gm_domain::analysis::penny::cycle(&small)) {
        (Some(t), Some(c)) => (
            if t > 0.0 { 1 } else { -1 },
            format!(
                "NIFTY 50 is {:.1}% {} its 200-day average; small caps are {:.0}% under their 2-year high.",
                t.abs() * 100.0,
                if t > 0.0 { "above" } else { "below" },
                -c.fall_from_high * 100.0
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
    let bare = symbol.trim_end_matches(".NS").to_string();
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
        None => (0, "No news moving it today.".to_string(), None),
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

/// `GET /api/v1/why?symbol=`: the four sides, or `available: false` outside NSE's files.
pub async fn route(State(state): State<AppState>, Query(q): Query<Q>) -> Json<serde_json::Value> {
    let overlay = crate::news_move::nse_overlay(&state).await;
    Json(match read(&state, &q.symbol, &overlay).await {
        Some(w) => serde_json::json!({
            "available": true, "symbol": w.symbol, "name": w.name, "action": w.action,
            "red_flag": w.red_flag,
            "verdict": verdict(w.action, w.red_flag, w.sides[1]["direction"] == -1),
            "sides": w.sides,
            "how": "Only the maths side is tested on NSE; the news, the company and its business are reasons that can hold a share back, never make it Buy now on their own.",
        }),
        None => serde_json::json!({"available": false, "symbol": q.symbol}),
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
