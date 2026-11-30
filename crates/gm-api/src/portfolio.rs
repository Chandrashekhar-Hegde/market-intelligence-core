//! `POST /api/v1/portfolio/analyze`: the risk of holdings pasted in (symbol and quantity), from
//! five years of daily closes. Nothing is stored (#91).
//!
//! Values are in rupees: each holding's last close × quantity × its currency's rupee rate
//! (Yahoo's `{CUR}INR=X`). Each holding's returns stay in its own currency, so the volatility
//! leaves out exchange-rate moves; the answer says so when currencies differ.
use axum::{Json, extract::State};
use gm_domain::analysis::portfolio::{MAX_HOLDINGS, analyze};
use serde::Deserialize;

use crate::{ApiError, AppState};

#[derive(Debug, Deserialize)]
pub struct Holding {
    pub symbol: String,
    pub quantity: f64,
}

#[derive(Debug, Deserialize)]
pub struct Body {
    pub holdings: Vec<Holding>,
}

pub async fn analyze_route(
    State(state): State<AppState>,
    Json(body): Json<Body>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let n = body.holdings.len();
    if !(1..=MAX_HOLDINGS).contains(&n) {
        return Err(ApiError::bad_request(format!(
            "paste 1 to {MAX_HOLDINGS} holdings ({n} given)"
        )));
    }
    if let Some(h) = body
        .holdings
        .iter()
        .find(|h| !(h.quantity.is_finite() && h.quantity > 0.0))
    {
        return Err(ApiError::bad_request(format!(
            "{}: the quantity must be a number above 0",
            h.symbol
        )));
    }
    let mut values = Vec::with_capacity(n);
    let mut series = Vec::with_capacity(n);
    let mut rows = Vec::with_capacity(n);
    let mut currencies = std::collections::BTreeSet::new();
    for h in &body.holdings {
        let symbol = h.symbol.trim().to_ascii_uppercase();
        let chart = state
            .yahoo
            .chart(&symbol, "5y")
            .await
            .map_err(|e| ApiError::bad_request(format!("{symbol}: no price history ({e})")))?;
        let Some(last) = chart.bars.last() else {
            return Err(ApiError::bad_request(format!("{symbol}: no daily history")));
        };
        let currency = chart.meta.currency.clone().unwrap_or_else(|| "INR".into());
        let rate = crate::boards::inr_rate(&state, &currency).await;
        if !rate.is_finite() {
            return Err(ApiError::bad_request(format!(
                "{symbol}: no rupee rate for {currency} right now"
            )));
        }
        let value = last.close * h.quantity * rate;
        currencies.insert(currency.clone());
        values.push((chart.meta.symbol.clone(), value));
        series.push(
            chart
                .bars
                .iter()
                .map(|b| (b.date, b.adjusted_close()))
                .collect::<Vec<_>>(),
        );
        rows.push(serde_json::json!({
            "symbol": chart.meta.symbol,
            "name": chart.meta.name,
            "quantity": h.quantity,
            "price": last.close,
            "currency": currency,
            "value_inr": value,
        }));
    }
    let result = tokio::task::spawn_blocking(move || analyze(&values, &series))
        .await
        .map_err(|e| ApiError::bad_request(format!("portfolio task failed: {e}")))?
        .map_err(|e| ApiError::bad_request(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "portfolio": result,
        "holdings": rows,
        "stored": false,
        "note": if currencies.len() > 1 {
            "Values are in rupees at today's rates; each holding's swings are in its own currency, so exchange-rate moves are left out of the risk."
        } else {
            "Nothing you paste is stored."
        },
    })))
}
