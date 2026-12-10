// The OpenAPI document is one large json! literal.
#![recursion_limit = "256"]

use std::{collections::BTreeSet, convert::Infallible, path::PathBuf, sync::Arc};

use axum::{
    Form, Json, Router,
    body::Bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        Html, IntoResponse, Redirect, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post},
};
use gm_domain::{
    DECISION_MODEL_VERSION, EntityType, EventClass, MacroContext, NormalizedEvent, PriceBar,
    RuleRegistry, build_macro_context, classify, compute_features, gbm_flow_prediction,
    score_event,
};
use gm_integrations::{
    CheckoutRequest, CheckoutSession, CheckoutVerification, CheckoutVerificationRequest,
    MockPaymentProvider, PaymentProvider, ProviderError, ProviderStatus, WebhookPayload,
    WebhookVerification, markets,
    yahoo::{ChartData, YahooClient, validate_symbol},
    yahoo_stream::{MAX_SYMBOLS, YahooStream},
};
use gm_persistence::{PaymentEventRecord, PaymentOrderRecord, PgStore};
use serde::{Deserialize, Serialize};
use tower_http::{
    cors::{Any, CorsLayer},
    services::ServeDir,
    trace::TraceLayer,
};
use uuid::Uuid;

const SERVICE_NAME: &str = "gm-api";
const RAZORPAY_SIGNATURE_HEADER: &str = "x-razorpay-signature";
const ACCESS_COOKIE: &str = "gm_access";

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub database_url: Option<String>,
    pub migrations: PathBuf,
    pub run_migrations: bool,
    pub web_assets: Option<PathBuf>,
    pub payment_key_id: String,
    pub payment_checkout_secret: String,
    pub payment_webhook_secret: String,
    /// Private-beta gate: when set, every route except `/health`, `/access` and the signed
    /// Razorpay webhook needs this token as a bearer header or `gm_access` cookie.
    pub access_token: Option<String>,
    /// Extra origins allowed to call the API cross-origin (local Vite dev). Empty = same-origin only.
    pub cors_origins: Vec<String>,
    /// Override Yahoo endpoints (tests point these at local stubs).
    pub yahoo_base_url: Option<String>,
    pub yahoo_stream_url: Option<String>,
    /// Override the GDELT news endpoint (tests point it at a local stub).
    pub gdelt_base_url: Option<String>,
    /// Serve Google News and the publisher feeds from one stub (tests).
    pub news_base_url: Option<String>,
    /// Optional OpenAI-compatible model that reads headlines (GM_LLM_* env vars).
    pub llm: Option<gm_integrations::llm::LlmConfig>,
    /// Where the news recorder keeps `news.jsonl` (GM_DATA_DIR, a Railway volume). None = off.
    pub data_dir: Option<PathBuf>,
    /// Keep the daily list warm in the background (on in the server, off in tests).
    pub warm_today: bool,
    /// OpenFIGI, the search backup when Yahoo finds nothing (on in the server; off in tests
    /// unless a test points it at a stub).
    pub openfigi_url: Option<String>,
}

impl Default for ApiConfig {
    fn default() -> Self {
        Self {
            database_url: None,
            migrations: PathBuf::from("migrations"),
            run_migrations: true,
            web_assets: None,
            payment_key_id: "rzp_test_local".to_string(),
            payment_checkout_secret: "local_checkout_signing_key".to_string(),
            payment_webhook_secret: "local_webhook_signing_key".to_string(),
            access_token: None,
            cors_origins: Vec::new(),
            yahoo_base_url: None,
            yahoo_stream_url: None,
            gdelt_base_url: None,
            news_base_url: None,
            llm: None,
            data_dir: None,
            warm_today: false,
            openfigi_url: None,
        }
    }
}

mod boards;
mod brief;
mod chart_signals;
mod company;
mod day_trade;
mod exchange;
mod explain;
mod funds;
mod lean;
mod news_move;
pub mod plan;
mod portfolio;
pub mod recorder;
mod setup;
mod suggest;
mod today;
mod why;

#[derive(Clone)]
struct AppState {
    registry: Arc<RuleRegistry>,
    store: Option<PgStore>,
    payment_provider: Arc<MockPaymentProvider>,
    yahoo: YahooClient,
    stream: YahooStream,
    /// Symbols whose quote was asked for recently, kept subscribed to the live stream so the
    /// next quote carries a tick seconds old (see `LIVE_WATCH`).
    live_watch: Arc<std::sync::Mutex<LiveWatch>>,
    gdelt: gm_integrations::gdelt::GdeltClient,
    news: gm_integrations::news::NewsClient,
    openfigi: Option<gm_integrations::openfigi::OpenFigiClient>,
    llm: Option<gm_integrations::llm::LlmReader>,
    live_fits: Arc<std::sync::Mutex<std::collections::HashMap<String, Arc<LiveFit>>>>,
    recorder: Option<Arc<recorder::Recorder>>,
    /// The historical backfill file beside the live recording (filled by `/calibration/import`).
    backfill: Option<Arc<recorder::Recorder>>,
    /// NIFTY 50 panel priors for the trading rules (refreshed daily by the Today pass).
    rule_priors: today::Priors,
    /// News weights fitted by the calibration run; None until enough has been recorded.
    news_weights: Arc<std::sync::RwLock<Option<gm_domain::analysis::news_reader::FittedWeights>>>,
    today: today::Cache,
    /// Asset prices, the desk reading and Explore's news-changed leans (`news_move`).
    news_moves: news_move::Caches,
    brief: brief::Cache,
    /// The news desk's latest build (every minute), each source's last good copy and its lag.
    desk: Arc<std::sync::Mutex<DeskCache>>,
    /// Recent analyses by request, answered again for `ANALYZE_KEEP` (#239).
    analyzed: Arc<std::sync::Mutex<AnalyzeCache>>,
    /// Gemini's plain-words explanations, per section and facts (`explain`).
    explained: explain::Cache,
    /// Every NSE listing's last two years and the screen built on them.
    exchange: exchange::Shared,
    /// Today's warnings across NSE and the study behind them (`exchange::compute_warnings`).
    warnings: exchange::SharedWarnings,
    /// Other exchanges' index members, screened (`boards`).
    markets: boards::Shared,
    /// AMFI's mutual funds, grouped by use.
    funds: funds::Shared,
    /// The data volume (GM_DATA_DIR): snapshots of the Today list and the brief live here.
    data_dir: Option<PathBuf>,
    /// Today's day-trade picks (`day_trade`, 0.24).
    day_trades: day_trade::Shared,
    /// Every NSE announcement kept as it arrives (`company`, 0.26).
    company_events: company::Shared,
    /// Every company's business numbers read so far, for industry medians (`company`, 0.27).
    business_book: company::Book,
    /// "Buy today" from the whole NSE with its four-sided reasons (`suggest`, 0.26).
    suggest: suggest::Shared,
    access_token: Option<Arc<str>>,
}

/// Writes `bytes` to `path` via a temporary file and a rename, so a reader never sees half a file.
fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(tmp, path)
}

/// What a live forecast needs from the daily history, fitted once per new daily close.
/// ponytail: one entry per symbol ever viewed, never evicted; fine for a private beta, add an
/// LRU if memory matters.
struct LiveFit {
    last_date: chrono::NaiveDate,
    last_close: f64,
    returns: Vec<f64>,
    garch: Option<gm_domain::analysis::volatility::Garch>,
    /// Today's bull/bear regime and whether knowing it has helped, per period.
    regime: Option<gm_domain::analysis::regime::Regime>,
    /// Whether filtered historical simulation's range held better, per period.
    filtered: Vec<gm_domain::analysis::filtered::FilteredCheck>,
}

#[derive(Debug, Serialize)]
struct HealthResponse {
    status: &'static str,
    service: &'static str,
}

#[derive(Debug, Serialize)]
struct VersionResponse {
    service: &'static str,
    version: &'static str,
    model_version: &'static str,
}

#[derive(Debug, Serialize)]
struct ReadyResponse {
    status: &'static str,
    service: &'static str,
    version: &'static str,
    persistence: PersistenceStatus,
}

#[derive(Debug, Serialize)]
struct PersistenceStatus {
    configured: bool,
    connected: bool,
    migrations: &'static str,
}

#[derive(Debug, Clone, Serialize)]
struct EventReviewSummary {
    event_id: String,
    version: i32,
    headline: String,
    occurred_at: chrono::DateTime<chrono::Utc>,
    source: Option<String>,
    region: Option<String>,
    sector: Option<String>,
    symbol: Option<String>,
    event_class: EventClass,
    confidence: f64,
    severity: String,
    entity_mapping_status: String,
    source_reliability: SourceReliability,
}

#[derive(Debug, Clone, Serialize)]
struct EventReviewDetail {
    summary: EventReviewSummary,
    event: NormalizedEvent,
    raw_source: RawSourceMetadata,
    normalized_facts: NormalizedFacts,
    entity_mappings: Vec<EntityMapping>,
    source_reliability: SourceReliability,
}

#[derive(Debug, Clone, Serialize)]
struct RawSourceMetadata {
    provider: String,
    source_id: String,
    url: Option<String>,
    received_at: chrono::DateTime<chrono::Utc>,
    language: String,
    raw_headline: String,
}

#[derive(Debug, Clone, Serialize)]
struct NormalizedFacts {
    event_type: Option<String>,
    symbol: Option<String>,
    sector: Option<String>,
    region: Option<String>,
    impact_level: Option<String>,
    impact_category: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct EntityMapping {
    entity_id: String,
    entity_type: EntityType,
    label: String,
    confidence: f64,
}

#[derive(Debug, Clone, Serialize)]
struct SourceReliability {
    tier: String,
    score: f64,
    rationale: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct FeatureRequest {
    symbol: String,
    as_of: chrono::NaiveDate,
    bars: Vec<PriceBar>,
}

#[derive(Debug, Deserialize, Serialize)]
struct PredictionRequest {
    symbol: String,
    as_of: chrono::NaiveDate,
    horizon: u32,
    fii_flow_norm: f64,
    bars: Vec<PriceBar>,
}

#[derive(Debug, Deserialize, Serialize)]
struct MacroContextRequest {
    sector: String,
    inputs: gm_domain::MacroInputs,
}

#[derive(Debug, Deserialize, Serialize)]
struct PaymentOrderRequest {
    account_id: String,
    amount_paise: u64,
    currency: String,
    description: String,
    success_url: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct PaymentVerifyRequest {
    order_id: String,
    payment_id: String,
    signature: String,
}

#[derive(Debug, Serialize)]
struct PaymentStateResponse {
    provider: ProviderStatus,
    mode: &'static str,
    live_billing_enabled: bool,
    checkout_verification: &'static str,
    webhook_verification: &'static str,
    recent_events: Vec<PaymentEventResponse>,
}

#[derive(Debug, Clone, Serialize)]
struct PaymentEventResponse {
    event_id: String,
    provider: String,
    event_type: String,
    provider_order_id: Option<String>,
    provider_payment_id: Option<String>,
    verified: bool,
    received_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Serialize)]
struct PaymentWebhookResponse {
    verification: WebhookVerification,
    event: PaymentEventResponse,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn persistence(error: anyhow::Error) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: format!("persistence failed: {error}"),
        }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: message.into(),
        }
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.into(),
        }
    }

    fn provider(error: ProviderError) -> Self {
        let status = match error {
            ProviderError::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            ProviderError::VerificationFailed(_) | ProviderError::InvalidRequest(_) => {
                StatusCode::BAD_REQUEST
            }
            ProviderError::SymbolNotFound(_) => StatusCode::NOT_FOUND,
            ProviderError::UnsupportedMode(_) => StatusCode::BAD_REQUEST,
        };
        Self {
            status,
            message: error.to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "error": self.message,
        });
        (self.status, Json(body)).into_response()
    }
}

pub async fn build_app(config: ApiConfig) -> anyhow::Result<Router> {
    let store = match config.database_url.as_deref() {
        Some(database_url) if !database_url.trim().is_empty() => {
            let store = PgStore::connect(database_url).await?;
            if config.run_migrations {
                store.run_migrations(&config.migrations).await?;
            }
            Some(store)
        }
        _ => None,
    };

    let state = AppState {
        live_fits: Arc::default(),
        news_weights: Arc::default(),
        rule_priors: Arc::default(),
        today: Arc::default(),
        analyzed: Arc::default(),
        news_moves: Default::default(),
        brief: Arc::default(),
        desk: Arc::default(),
        explained: Arc::default(),
        exchange: Arc::default(),
        markets: Arc::default(),
        warnings: Arc::default(),
        funds: Arc::default(),
        data_dir: config.data_dir.clone(),
        day_trades: Arc::default(),
        company_events: Arc::default(),
        business_book: Arc::default(),
        suggest: Arc::default(),
        registry: Arc::new(RuleRegistry::builtin()),
        store,
        payment_provider: Arc::new(MockPaymentProvider::test_mode(
            config.payment_key_id,
            config.payment_checkout_secret,
            config.payment_webhook_secret,
        )),
        yahoo: config
            .yahoo_base_url
            .map(YahooClient::new)
            .unwrap_or_default(),
        openfigi: config
            .openfigi_url
            .clone()
            .map(gm_integrations::openfigi::OpenFigiClient::new),
        stream: config
            .yahoo_stream_url
            .map(YahooStream::new)
            .unwrap_or_default(),
        live_watch: Arc::default(),
        gdelt: config
            .gdelt_base_url
            .map(gm_integrations::gdelt::GdeltClient::new)
            .unwrap_or_default(),
        news: config
            .news_base_url
            .as_deref()
            .map(gm_integrations::news::NewsClient::stub)
            .unwrap_or_default(),
        llm: config.llm.map(gm_integrations::llm::LlmReader::new),
        // A recorder that cannot open its file is logged and switched off; it never stops the
        // server from starting.
        backfill: config
            .data_dir
            .as_deref()
            .and_then(|dir| recorder::Recorder::open_backfill(dir).ok().map(Arc::new)),
        recorder: config.data_dir.as_deref().and_then(|dir| {
            recorder::Recorder::open(dir)
                .inspect_err(
                    |error| tracing::warn!(%error, ?dir, "news recorder off: cannot open its file"),
                )
                .ok()
                .map(Arc::new)
        }),
        access_token: config
            .access_token
            .filter(|token| !token.trim().is_empty())
            .map(Arc::from),
    };
    // Answer at once after a restart: the last Today list and brief from the data volume.
    today::load_snapshot(&state);
    brief::load_snapshot(&state);
    exchange::load_snapshot(&state);
    boards::load_snapshot(&state);
    funds::load_snapshot(&state);
    company::load(&state);
    company::load_book(&state);
    // The model's readings from before the restart, so the desk doesn't wait ~30 minutes for
    // them again (0.22).
    if let (Some(llm), Some(rec)) = (state.llm.clone(), state.recorder.clone()) {
        tokio::task::spawn_blocking(move || {
            let (company, market) = (rec.model_readings(), rec.market_readings());
            tracing::info!(
                company = company.len(),
                market = market.len(),
                "model readings loaded"
            );
            llm.remember(company, market);
        });
    }
    if config.warm_today {
        // The desk is built every minute around the clock: nobody's request waits for the feeds.
        let desk_state = state.clone();
        tokio::spawn(async move {
            loop {
                desk_build(&desk_state).await;
                tokio::time::sleep(DESK_EVERY).await;
            }
        });
        today::spawn_warmer(state.clone());
        exchange::spawn(state.clone());
        boards::spawn(state.clone());
        funds::spawn(state.clone());
        day_trade::spawn(state.clone());
        company::spawn(state.clone());
        company::spawn_sweep(state.clone());
        suggest::spawn(state.clone());
    }
    if let Some(rec) = state.recorder.clone() {
        let state = state.clone();
        tokio::spawn(async move {
            let mut refitted: Option<std::time::Instant> = None;
            let mut market_known: Option<std::collections::HashSet<String>> = None;
            loop {
                let (_, stories, _) = desk_snapshot(&state).await;
                // Keep the model's readings warm for the desk and company news.
                if let Some(llm) = &state.llm {
                    let titles: Vec<String> = stories.iter().map(|s| s.title.clone()).collect();
                    let named: Vec<String> = titles
                        .iter()
                        .filter(|t| !gm_integrations::universe::companies_named(t).is_empty())
                        .cloned()
                        .collect();
                    llm.read_in_background(&named, false);
                    llm.read_in_background(&titles, true);
                }
                // Keep the model's readings of company headlines with the recording.
                if let Some(llm) = &state.llm {
                    let known = rec.model_readings();
                    let named: Vec<String> = stories
                        .iter()
                        .map(|s| s.title.clone())
                        .filter(|t| {
                            !known.contains_key(t)
                                && !gm_integrations::universe::companies_named(t).is_empty()
                        })
                        .collect();
                    let rows: Vec<_> = named
                        .iter()
                        .cloned()
                        .zip(llm.cached(&named))
                        .filter_map(|(t, r)| r.map(|r| (t, r)))
                        .collect();
                    if let Err(error) = rec.append_model_readings(&rows) {
                        tracing::warn!(%error, "could not store model readings");
                    }
                    // And its market readings of every desk headline.
                    let known = market_known
                        .get_or_insert_with(|| rec.market_readings().into_keys().collect());
                    let titles: Vec<String> = stories
                        .iter()
                        .map(|s| s.title.clone())
                        .filter(|t| !known.contains(t))
                        .collect();
                    let rows: Vec<_> = titles
                        .iter()
                        .cloned()
                        .zip(llm.cached_market(&titles))
                        .filter_map(|(t, r)| r.map(|r| (t, r)))
                        .collect();
                    match rec.append_market_readings(&rows) {
                        Ok(()) => known.extend(rows.into_iter().map(|(t, _)| t)),
                        Err(error) => tracing::warn!(%error, "could not store market readings"),
                    }
                }
                let writer = Arc::clone(&rec);
                match tokio::task::spawn_blocking(move || writer.record(&stories)).await {
                    Ok(Ok(new)) => tracing::info!(new, "news recorder"),
                    Ok(Err(error)) => tracing::warn!(%error, "news recorder could not write"),
                    Err(error) => tracing::warn!(%error, "news recorder task failed"),
                }
                // After the NSE close, keep today's 1-minute bars for the NIFTY 50 and NIFTY.
                keep_intraday(&state, &rec).await;
                // Refit the news weights on everything recorded so far (every half hour: the
                // refit reads the whole recording).
                if refitted.is_none_or(|t| t.elapsed() >= RECORD_EVERY) {
                    refitted = Some(std::time::Instant::now());
                    match calibrate(&state, Arc::clone(&rec), ReaderChoice::Best).await {
                        Ok((_, weights)) => {
                            tracing::info!(
                                events = weights.n_events,
                                voting_kinds = weights.per_kind.len(),
                                "news weights refitted"
                            );
                            *state.news_weights.write().expect("weights lock") = Some(weights);
                        }
                        Err(error) => tracing::warn!(error = ?error, "news weights not refitted"),
                    }
                }
                // Every minute while NSE trades (headlines reach the desk and the model within
                // about a minute), every half hour otherwise.
                let live = nse_hours(chrono::Utc::now());
                tokio::time::sleep(if live { LIVE_EVERY } else { RECORD_EVERY }).await;
            }
        });
    }
    let cors_origins = config
        .cors_origins
        .iter()
        .map(|origin| HeaderValue::from_str(origin.trim()))
        .collect::<Result<Vec<_>, _>>()?;

    let router = Router::new()
        .route("/health", get(health))
        .route("/ready", get(ready))
        .route("/version", get(version))
        .route("/openapi.json", get(openapi))
        .route("/events", get(events))
        .route("/events/{event_id}", get(event_detail))
        .route("/rules", get(rules))
        .route("/score", post(score))
        .route("/decide", post(decide_retired))
        .route("/quant/features", post(features))
        .route("/predict/gbm", post(predict_gbm))
        .route("/macro/context", post(macro_context))
        .route("/payments/state", get(payment_state))
        .route("/payments/orders", post(create_payment_order))
        .route("/payments/verify", post(verify_payment))
        .route("/payments/webhooks/razorpay", post(razorpay_webhook))
        .route("/api/v1/instruments/search", get(search_instruments))
        .route("/api/v1/bars", get(bars))
        .route("/api/v1/quote", get(quote))
        .route("/api/v1/fundamentals", get(fundamentals))
        .route("/api/v1/live", get(live))
        .route("/api/v1/health/detail", get(health_detail))
        .route("/api/v1/explain", post(explain::explain))
        .route("/api/v1/setup", get(setup::setup))
        .route("/api/v1/intraday", get(intraday))
        .route("/api/v1/news", get(news))
        .route("/api/v1/desk", get(desk))
        .route("/api/v1/calibration", get(calibration))
        .route("/api/v1/calibration/import", post(import_calibration))
        .route("/api/v1/today", get(today::today))
        .route("/api/v1/brief", get(brief::brief))
        .route("/api/v1/universe", get(exchange::universe))
        .route("/api/v1/market", get(exchange::market))
        .route("/api/v1/warnings", get(exchange::warnings))
        .route("/api/v1/funds", get(funds::funds))
        .route("/api/v1/plan", get(plan::plan_route))
        .route("/api/v1/daytrade", get(day_trade::route))
        .route("/api/v1/company", get(company::route))
        .route("/api/v1/chart_signals", get(chart_signals::route))
        .route("/api/v1/suggest", get(suggest::route))
        .route("/api/v1/why", get(why::route))
        .route("/api/v1/stream", get(stream))
        .route("/api/v1/analyze", get(analyze_instrument))
        .route("/api/v1/projection", get(live_projection))
        .route("/api/v1/goal", get(goal_odds))
        .route("/api/v1/compare", get(compare_instruments))
        .route("/api/v1/portfolio/analyze", post(portfolio::analyze_route))
        .route("/access", post(grant_access))
        // The app lived at /app/ while React held /; old links land on the one app now.
        .route("/app", get(|| async { Redirect::permanent("/") }))
        .route("/app/", get(|| async { Redirect::permanent("/") }))
        .route("/app/{*rest}", get(|| async { Redirect::permanent("/") }));
    let router = match config.web_assets {
        Some(web_assets) => router.fallback_service(ServeDir::new(web_assets)),
        None => router,
    };
    // Gate wraps the static fallback too, so the bundle is private as well.
    let router = router
        .layer(middleware::from_fn_with_state(state.clone(), access_gate))
        .layer(TraceLayer::new_for_http());
    let router = if cors_origins.is_empty() {
        router
    } else {
        router.layer(
            CorsLayer::new()
                .allow_origin(cors_origins)
                .allow_methods(Any)
                .allow_headers(Any),
        )
    };
    Ok(router.with_state(state))
}

// ---- private-beta access gate ----------------------------------------------------------------

// ponytail: one shared token, no accounts. Real auth arrives with portfolios in Phase 2.
async fn access_gate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let Some(token) = state.access_token.as_deref() else {
        return next.run(request).await;
    };
    let path = request.uri().path();
    // Health for the platform probe; the webhook carries its own HMAC; /access is the login form.
    let exempt = matches!(path, "/health" | "/access" | "/payments/webhooks/razorpay");
    let presented = presented_token(request.headers());
    if exempt || presented.is_some_and(|t| constant_time_eq(t, token)) {
        return next.run(request).await;
    }
    // Programs (the app, scripts) get JSON they can read; people get the sign-in form (#250).
    if path.starts_with("/api/") {
        let error = if presented.is_some() {
            "That access token was refused."
        } else {
            "An access token is required."
        };
        return (
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({ "error": error })),
        )
            .into_response();
    }
    access_form(StatusCode::UNAUTHORIZED, "")
}

fn presented_token(headers: &HeaderMap) -> Option<&str> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    bearer.or_else(|| {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .find_map(|pair| pair.trim().strip_prefix("gm_access="))
    })
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn access_form(status: StatusCode, message: &str) -> Response {
    let page = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Private beta</title></head>
<body style="font-family:system-ui;max-width:24rem;margin:4rem auto;padding:0 1rem">
<h1>Private beta</h1><p>{message}</p>
<form method="post" action="/access"><label for="token">Access token</label><br>
<input id="token" name="token" type="password" autocomplete="current-password" required style="width:100%;margin:.5rem 0">
<button type="submit">Enter</button></form></body></html>"#
    );
    (status, Html(page)).into_response()
}

#[derive(Debug, Deserialize)]
struct AccessForm {
    token: String,
}

async fn grant_access(State(state): State<AppState>, Form(form): Form<AccessForm>) -> Response {
    let Some(token) = state.access_token.as_deref() else {
        return Redirect::to("/").into_response();
    };
    if !constant_time_eq(form.token.trim(), token) {
        return access_form(StatusCode::UNAUTHORIZED, "That token is not valid.");
    }
    let cookie =
        format!("{ACCESS_COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=Lax; Max-Age=2592000");
    match HeaderValue::from_str(&cookie) {
        Ok(cookie) => ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response(),
        Err(_) => access_form(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Server token is not cookie-safe.",
        ),
    }
}

// ---- /api/v1 market data ---------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: String,
    /// Keep only listings in this country ("India", "USA", …); case-insensitive.
    country: Option<String>,
    /// Keep only listings on this exchange ("NSE", "BSE", "NASDAQ", …); case-insensitive.
    exchange: Option<String>,
    /// Typing: answer from the lists kept here only (NSE listings, the world boards, Today's
    /// assets), with no call out, so suggestions appear as the user types (0.27).
    #[serde(default)]
    quick: bool,
}

#[derive(Debug, Deserialize)]
struct BarsQuery {
    symbol: String,
    range: Option<String>,
}

#[derive(Debug, Deserialize)]
struct QuoteQuery {
    symbol: String,
}

async fn search_instruments(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_integrations::yahoo::SearchHit;
    let wants = |filter: &Option<String>, value: &str| {
        filter.as_deref().map(str::trim).is_none_or(|f| {
            f.is_empty() || f.eq_ignore_ascii_case("all") || f.eq_ignore_ascii_case(value)
        })
    };
    let india_ok = wants(&query.country, "India");
    if query.quick {
        let mut hits = local_listings(&state, &query.q);
        hits.retain(|h| wants(&query.country, &h.country) && wants(&query.exchange, &h.exchange));
        return Ok(Json(
            serde_json::json!({ "results": hits, "markets": [], "sources": ["kept here"] }),
        ));
    }
    // Yahoo ranks by region; India first unless the user asked for another market.
    let region = if india_ok { "IN" } else { "US" };
    let (mut hits, sources) = search_with_backups(&state, &query.q, region).await?;

    // Yahoo's search rarely returns BSE listings, and a typed ticker may not be "found" by
    // name. Both are resolved through the (cached) quote endpoint and kept only if they exist.
    let mut candidates = Vec::new();
    let typed = query.q.trim();
    if typed.contains(['.', '^', '=', '-'])
        && !hits.iter().any(|h| h.symbol.eq_ignore_ascii_case(typed))
    {
        candidates.push(typed.to_uppercase());
    }
    if india_ok && wants(&query.exchange, "BSE") {
        candidates.extend(
            hits.iter()
                .filter(|h| h.symbol.ends_with(".NS") && h.quote_type == "EQUITY")
                .map(|h| h.symbol.replace(".NS", ".BO"))
                .filter(|twin| !hits.iter().any(|h| &h.symbol == twin))
                .take(6),
        );
    }
    let resolved = futures_util::future::join_all(candidates.iter().map(|symbol| {
        let yahoo = state.yahoo.clone();
        async move { yahoo.chart(symbol, "5d").await.ok() }
    }))
    .await;
    for chart in resolved.into_iter().flatten() {
        let meta = &chart.meta;
        let (exchange, country) = markets::listing_market(&meta.symbol, None);
        hits.push(SearchHit {
            symbol: meta.symbol.clone(),
            name: meta.name.clone().unwrap_or_else(|| meta.symbol.clone()),
            exchange: exchange.to_string(),
            country: country.to_string(),
            quote_type: meta.instrument_type.clone().unwrap_or_default(),
        });
    }

    // Which markets the matches came from, before filtering, so the UI can offer them.
    let mut summary: std::collections::BTreeMap<(String, String), usize> = Default::default();
    for h in &hits {
        *summary
            .entry((h.country.clone(), h.exchange.clone()))
            .or_default() += 1;
    }
    let markets: Vec<_> = summary
        .into_iter()
        .map(|((country, exchange), count)| serde_json::json!({ "country": country, "exchange": exchange, "count": count }))
        .collect();

    hits.retain(|h| wants(&query.country, &h.country) && wants(&query.exchange, &h.exchange));
    // Indian listings first, each BSE twin right after its NSE listing; otherwise Yahoo's
    // relevance order (the sort is stable).
    let base = |symbol: &str| {
        symbol
            .rsplit_once('.')
            .map_or(symbol, |(code, _)| code)
            .to_string()
    };
    let first_seen: Vec<String> = hits.iter().map(|h| base(&h.symbol)).collect();
    let rank = |h: &SearchHit| first_seen.iter().position(|b| *b == base(&h.symbol));
    hits.sort_by_key(|h| (h.country != "India", rank(h)));
    Ok(Json(
        serde_json::json!({ "results": hits, "markets": markets, "sources": sources }),
    ))
}

/// Yahoo's search, and when it finds nothing (it sometimes answers cloud servers with an empty
/// list), NSE's own listings from the daily files and then OpenFIGI. Says which answered.
/// A Yahoo error is returned only when the backups find nothing either.
async fn search_with_backups(
    state: &AppState,
    q: &str,
    region: &str,
) -> Result<(Vec<gm_integrations::yahoo::SearchHit>, Vec<&'static str>), ApiError> {
    let yahoo = state.yahoo.search(q, region).await;
    match &yahoo {
        Ok(hits) if !hits.is_empty() => return Ok((hits.clone(), vec!["Yahoo"])),
        Ok(_) => tracing::warn!(q, "Yahoo search found nothing; trying the backups"),
        Err(error) => tracing::warn!(%error, q, "Yahoo search failed; trying the backups"),
    }
    let mut hits = nse_listings(state, q);
    let mut sources = Vec::new();
    if !hits.is_empty() {
        sources.push("NSE daily file");
    }
    if let Some(figi) = &state.openfigi {
        match figi.search(q).await {
            Ok(found) => {
                let before = hits.len();
                for h in found {
                    if !hits.iter().any(|x| x.symbol == h.symbol) {
                        hits.push(h);
                    }
                }
                if hits.len() > before {
                    sources.push("OpenFIGI (Bloomberg)");
                }
            }
            Err(error) => tracing::warn!(%error, q, "OpenFIGI search failed"),
        }
    }
    match yahoo {
        Err(e) if hits.is_empty() => Err(ApiError::provider(e)),
        _ => Ok((hits, sources)),
    }
}

/// How many listings a quick (typing) search returns.
const QUICK_MATCHES: usize = 12;

/// Every listing kept here that matches: NSE's (all ~2,800), then the world boards' index
/// members, currencies and metals; ranked exact symbol, symbol prefix, then name.
fn local_listings(state: &AppState, q: &str) -> Vec<gm_integrations::yahoo::SearchHit> {
    let wanted = q.trim().to_uppercase();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(u8, gm_integrations::yahoo::SearchHit)> = nse_listings(state, q)
        .into_iter()
        .map(|h| {
            let code = h.symbol.trim_end_matches(".NS").to_string();
            let rank = if code == wanted.trim_end_matches(".NS") {
                0
            } else if code.starts_with(wanted.trim_end_matches(".NS")) {
                1
            } else {
                2
            };
            (rank, h)
        })
        .collect();
    for (_, _, _, file) in boards::MARKETS {
        for (symbol, name) in boards::members(file) {
            let (s, n) = (symbol.to_uppercase(), name.to_uppercase());
            let code = s.split(['.', '=']).next().unwrap_or(&s);
            let rank = if s == wanted || code == wanted {
                0
            } else if s.starts_with(&wanted) {
                1
            } else if n.contains(&wanted) {
                2
            } else {
                continue;
            };
            let (exchange, country) = markets::listing_market(symbol, None);
            let quote_type = if symbol.ends_with("=X") {
                "CURRENCY"
            } else if symbol.ends_with("=F") {
                "FUTURE"
            } else {
                "EQUITY"
            };
            hits.push((
                rank,
                gm_integrations::yahoo::SearchHit {
                    symbol: symbol.to_string(),
                    name: name.to_string(),
                    exchange: exchange.to_string(),
                    country: country.to_string(),
                    quote_type: quote_type.into(),
                },
            ));
        }
    }
    // Stable: within a rank NSE comes first, as listed.
    hits.sort_by_key(|(rank, _)| *rank);
    hits.dedup_by(|a, b| a.1.symbol == b.1.symbol);
    hits.into_iter()
        .take(QUICK_MATCHES)
        .map(|(_, h)| h)
        .collect()
}

/// How many NSE listings a backup search returns: an exact symbol first, then symbols that
/// start with the text, then names that contain it.
const NSE_MATCHES: usize = 15;

fn nse_listings(state: &AppState, q: &str) -> Vec<gm_integrations::yahoo::SearchHit> {
    let wanted = q.trim().to_uppercase();
    let wanted = wanted.strip_suffix(".NS").unwrap_or(&wanted);
    if wanted.is_empty() {
        return Vec::new();
    }
    let guard = state.exchange.read().expect("exchange lock");
    let (store, screened) = &*guard;
    let etf = |s: &str| screened.iter().any(|x| x.symbol == s && x.etf);
    // Within a rank, the most traded first (RELIANCE before RELIABLE).
    let traded: std::collections::HashMap<&str, f64> = screened
        .iter()
        .map(|x| (x.symbol.as_str(), x.median_value))
        .collect();
    let mut found: Vec<(u8, &String)> = store
        .series
        .keys()
        .filter_map(|s| {
            let name = store.names.get(s).map(|n| n.to_uppercase());
            let rank = if s == wanted {
                0
            } else if s.starts_with(wanted) {
                1
            } else if name.is_some_and(|n| n.contains(wanted)) {
                2
            } else {
                return None;
            };
            Some((rank, s))
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.cmp(&b.0).then(
            traded
                .get(b.1.as_str())
                .unwrap_or(&0.0)
                .total_cmp(traded.get(a.1.as_str()).unwrap_or(&0.0)),
        )
    });
    found
        .into_iter()
        .take(NSE_MATCHES)
        .map(|(_, s)| gm_integrations::yahoo::SearchHit {
            symbol: format!("{s}.NS"),
            name: store.names.get(s).cloned().unwrap_or_else(|| s.clone()),
            exchange: "NSE".into(),
            country: "India".into(),
            quote_type: if etf(s) { "ETF" } else { "EQUITY" }.into(),
        })
        .collect()
}

async fn bars(
    State(state): State<AppState>,
    Query(query): Query<BarsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let range = query.range.as_deref().unwrap_or("1y");
    let chart = match state.yahoo.chart(&query.symbol, range).await {
        Ok(chart) => chart,
        Err(error) => {
            // An NSE listing up to 3 months back can be served from NSE's own daily files.
            let Some(fallback) = nse_bars(&state, &query.symbol, range) else {
                return Err(ApiError::provider(error));
            };
            tracing::warn!(symbol = %query.symbol, %error, "bars: Yahoo failed, serving NSE's daily files");
            let quality = quality_report(&fallback, None);
            return Ok(Json(serde_json::json!({
                "chart": fallback,
                "quality": quality,
                "calendar_reference": null,
                "source": "nse_bhavcopy",
                "note": format!("Yahoo didn't answer ({error}), so these are NSE's own daily closes (unadjusted, close only; no intraday high or low)."),
            })));
        }
    };
    let calendar = home_calendar(&state, &chart, range).await;
    let mut quality = quality_report(&chart, calendar.as_ref().map(|(_, days)| days.as_slice()));
    let cross_check = nse_closes(&state, &chart.meta.symbol).map(|exchange| {
        let actions: Vec<_> = chart.corporate_actions.iter().map(|a| a.date()).collect();
        let c = gm_domain::quality::cross_check(&chart.bars, &exchange, &actions);
        if !c.mismatches.is_empty() {
            quality.warnings.push(format!(
                "{} of the last {} closes differ from NSE's own daily file by more than a tick and 0.1%: {}",
                c.mismatches.len(),
                c.compared,
                c.mismatches
                    .iter()
                    .map(|m| format!("{} (₹{:.2} vs NSE ₹{:.2})", m.date, m.vendor, m.exchange))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        c
    });
    Ok(Json(serde_json::json!({
        "chart": &*chart,
        "quality": quality,
        "calendar_reference": calendar.map(|(symbol, _)| symbol),
        "nse_cross_check": cross_check,
    })))
}

/// NSE's own closes for an NSE listing (RELIANCE.NS → RELIANCE), oldest first, from the
/// exchange store; None for other symbols or before the store has loaded.
fn nse_closes(state: &AppState, symbol: &str) -> Option<Vec<(chrono::NaiveDate, f64)>> {
    let code = symbol.strip_suffix(".NS")?;
    let guard = state.exchange.read().expect("exchange lock");
    let store = &guard.0;
    let points = store.series.get(code)?;
    Some(
        points
            .iter()
            .filter_map(|p| store.days.get(p.0 as usize).map(|d| (*d, f64::from(p.1))))
            .collect(),
    )
}

/// Sessions served from NSE's files when Yahoo fails: ranges up to 3 months only (longer
/// histories need the vendor's split adjustments, which NSE's files don't carry).
fn nse_fallback_sessions(range: &str) -> Option<usize> {
    match range {
        "1d" => Some(1),
        "5d" => Some(5),
        "1mo" => Some(21),
        "3mo" => Some(63),
        _ => None,
    }
}

/// Daily bars for an NSE listing built from NSE's own files (close only: open, high and low
/// are set to the close), marked with their source.
fn nse_bars(state: &AppState, symbol: &str, range: &str) -> Option<ChartData> {
    let sessions = nse_fallback_sessions(range)?;
    let closes = nse_closes(state, symbol)?;
    let volumes: Vec<i64> = {
        let code = symbol.strip_suffix(".NS")?;
        let guard = state.exchange.read().expect("exchange lock");
        guard
            .0
            .series
            .get(code)?
            .iter()
            .map(|p| (f64::from(p.3) / f64::from(p.1).max(1e-9)) as i64)
            .collect()
    };
    let start = closes.len().saturating_sub(sessions);
    let bars: Vec<gm_domain::types::PriceBar> = closes[start..]
        .iter()
        .zip(&volumes[start..])
        .map(|(&(date, close), &volume)| gm_domain::types::PriceBar {
            symbol: symbol.to_string(),
            date,
            open: close,
            high: close,
            low: close,
            close,
            adj_close: None,
            volume,
            source: "nse_bhavcopy".into(),
        })
        .collect();
    if bars.is_empty() {
        return None;
    }
    Some(ChartData {
        meta: gm_integrations::yahoo::InstrumentMeta {
            symbol: symbol.to_string(),
            name: None,
            currency: Some("INR".into()),
            exchange: Some("NSE".into()),
            instrument_type: None,
            timezone: Some("Asia/Kolkata".into()),
            last_price: bars.last().map(|b| b.close),
            last_trade_at: None,
            change: None,
            change_pct: None,
            day_volume: None,
            market_open: false,
            tradingview_symbol: None,
        },
        bars,
        corporate_actions: Vec::new(),
        dropped_partial_bar: false,
        bad_prints_removed: Vec::new(),
        splits_inferred: Vec::new(),
        source: "nse_bhavcopy".into(),
        fetched_at: chrono::Utc::now(),
    })
}

/// Trading days of the instrument's home-market index, as the exchange calendar for gap
/// checks (any exchange in `markets::MARKETS`, plus US). None when there is no local index or
/// it can't be fetched; the quality report then falls back to a calendar-day staleness check.
async fn home_calendar(
    state: &AppState,
    chart: &ChartData,
    range: &str,
) -> Option<(String, Vec<chrono::NaiveDate>)> {
    let meta = &chart.meta;
    let (benchmark, _) = markets::default_benchmark(
        &meta.symbol,
        meta.instrument_type.as_deref(),
        meta.currency.as_deref(),
    )?;
    if !markets::is_local_benchmark(&meta.symbol, benchmark) {
        return None;
    }
    let reference = state.yahoo.chart(benchmark, range).await.ok()?;
    Some((
        benchmark.to_string(),
        reference.bars.iter().map(|b| b.date).collect(),
    ))
}

#[derive(Debug, Deserialize)]
struct CompareQuery {
    symbols: String,
    range: Option<String>,
}

/// Compare 2–10 instruments on their common trading days: correlation (daily, rank, weekly),
/// Ledoit–Wolf covariance, PCA, Engle–Granger cointegration per pair, relative performance.
async fn compare_instruments(
    State(state): State<AppState>,
    Query(query): Query<CompareQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_domain::analysis::multi::{MAX_SYMBOLS as MAX, MIN_SYMBOLS as MIN, compare};
    let range = query.range.as_deref().unwrap_or("5y");
    let mut symbols = Vec::new();
    for raw in query.symbols.split(',').filter(|s| !s.trim().is_empty()) {
        let symbol = validate_symbol(raw).map_err(ApiError::provider)?;
        if !symbols.contains(&symbol) {
            symbols.push(symbol);
        }
    }
    if !(MIN..=MAX).contains(&symbols.len()) {
        return Err(ApiError::bad_request(format!(
            "compare {MIN}-{MAX} distinct symbols"
        )));
    }
    let charts =
        futures_util::future::join_all(symbols.iter().map(|s| state.yahoo.chart(s, range))).await;
    // One that can't be loaded is left out and named, not allowed to sink the rest (0.22).
    let mut loaded = Vec::new();
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for (symbol, chart) in symbols.iter().zip(charts) {
        match chart {
            Ok(c) if c.bars.len() > 1 => {
                loaded.push(c);
                kept.push(symbol.clone());
            }
            Ok(_) => skipped.push(format!("{symbol}: no prices")),
            Err(e) => skipped.push(format!("{symbol}: {}", ApiError::provider(e).message)),
        }
    }
    if kept.len() < MIN {
        return Err(ApiError::bad_request(format!(
            "Need at least {MIN} instruments with prices to compare. Left out: {}.",
            skipped.join("; ")
        )));
    }
    let symbols = kept;
    // Name each series by the symbol requested (validated, distinct), not Yahoo's echo of it.
    let series = symbols
        .iter()
        .zip(&loaded)
        .map(|(symbol, c)| {
            (
                symbol.clone(),
                c.bars
                    .iter()
                    .map(|b| (b.date, b.adjusted_close()))
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    let comparison = tokio::task::spawn_blocking(move || compare(&series))
        .await
        .map_err(|e| ApiError::bad_request(format!("comparison task failed: {e}")))?
        .map_err(|e| ApiError::bad_request(e.to_string()))?;

    let currencies = loaded
        .iter()
        .filter_map(|c| c.meta.currency.clone())
        .collect::<BTreeSet<_>>();
    let zones = loaded
        .iter()
        .filter_map(|c| c.meta.timezone.clone())
        .collect::<BTreeSet<_>>();
    let mut notes = Vec::new();
    if currencies.len() > 1 {
        notes.push(format!(
            "Prices are in different currencies ({}). Each return is in its own currency, so performance includes currency moves and isn't directly comparable.",
            currencies.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if !skipped.is_empty() {
        notes.push(format!("Left out, no prices: {}.", skipped.join("; ")));
    }
    if zones.len() > 1 {
        notes.push("These markets close at different times of day. Daily correlations are biased down; use the weekly figures.".to_string());
    }
    Ok(Json(serde_json::json!({
        "comparison": comparison,
        "instruments": loaded.iter().map(|c| serde_json::json!({
            "symbol": c.meta.symbol,
            "name": c.meta.name,
            "currency": c.meta.currency,
            "exchange": c.meta.exchange,
            "timezone": c.meta.timezone,
            "source": c.source,
            "fetched_at": c.fetched_at,
        })).collect::<Vec<_>>(),
        "range": range,
        "notes": notes,
        "skipped": skipped,
    })))
}

#[derive(Debug, Deserialize)]
struct AnalyzeQuery {
    symbol: String,
    range: Option<String>,
    /// "auto" (default): home-market index, S&P 500 for US, MSCI ACWI otherwise;
    /// "none": skip exposure; or any symbol.
    benchmark: Option<String>,
    /// A number, "random", or nothing for a seed taken from the data (see `seed_for`).
    seed: Option<String>,
    paths: Option<usize>,
    /// Fixed-deposit rate a year the long-term answer compares with (default `DEPOSIT_RATE`).
    fd: Option<f64>,
}

/// What the instrument is and what a round trip through its Indian route costs.
fn asset_of(
    meta: &gm_integrations::yahoo::InstrumentMeta,
) -> (gm_domain::asset::AssetClass, gm_domain::asset::Costs) {
    let class = gm_domain::asset::classify(
        &meta.symbol,
        meta.instrument_type.as_deref(),
        meta.name.as_deref(),
    );
    (class, gm_domain::asset::costs(&meta.symbol, class))
}

/// An instrument priced in another currency, seen from India: its prices in rupees (each day's
/// price times that day's rate), with the rate's own move. None for rupee prices, for currency
/// pairs (USD/INR already is the rupee view) and when the rate can't be fetched.
pub(crate) struct RupeeView {
    pub(crate) prices: Vec<(chrono::NaiveDate, f64)>,
    pair: String,
    currency: String,
    rate_from: (chrono::NaiveDate, f64),
    rate_to: (chrono::NaiveDate, f64),
}

pub(crate) async fn rupee_view(
    state: &AppState,
    chart: &ChartData,
    range: &str,
) -> Option<RupeeView> {
    let meta = &chart.meta;
    if asset_of(meta).0 == gm_domain::asset::AssetClass::Currency {
        return None;
    }
    let cur = meta.currency.as_deref()?;
    // London prices in pence: the pound's rate, scaled.
    let (code, scale) = match cur {
        "INR" => return None,
        "GBp" | "GBX" => ("GBP", 0.01),
        c => (c, 1.0),
    };
    let pair = format!("{code}INR=X");
    let rates = state.yahoo.chart(&pair, range).await.ok()?;
    let rate: Vec<(chrono::NaiveDate, f64)> = rates
        .bars
        .iter()
        .map(|b| (b.date, b.close * scale))
        .collect();
    let prices: Vec<(chrono::NaiveDate, f64)> = chart
        .bars
        .iter()
        .map(|b| (b.date, b.adjusted_close()))
        .collect();
    let prices = gm_domain::fx::in_rupees(&prices, &rate);
    let first = prices.first()?.0;
    let rate_from = *rate.iter().rev().find(|r| r.0 <= first)?;
    let rate_to = *rate.last()?;
    Some(RupeeView {
        prices,
        pair,
        currency: code.to_string(),
        rate_from,
        rate_to,
    })
}

/// How the plain-words module should treat an instrument.
fn plain_kind(
    instrument_type: Option<&str>,
    name: Option<&str>,
) -> gm_domain::analysis::plain::Kind {
    use gm_domain::analysis::plain::Kind;
    if instrument_type == Some("CURRENCY") {
        Kind::Currency
    } else if is_single_stock(instrument_type, name) {
        Kind::SingleStock
    } else {
        Kind::Other
    }
}

/// Full single-instrument analysis for any symbol Yahoo knows: distribution, predictability,
/// volatility (EWMA, GARCH-t), Monte Carlo fan charts, VaR/ES, drawdown, and benchmark
/// exposure when a benchmark applies.
/// How long an identical analysis is answered from memory: the price data under it is cached
/// for about a minute anyway, and the maths is deterministic for a given seed. In market hours a
/// fresh 10-year analysis took 7.8 s on production (#239); a repeat now takes milliseconds.
const ANALYZE_KEEP: std::time::Duration = std::time::Duration::from_secs(60);

type AnalyzeCache = std::collections::HashMap<String, (std::time::Instant, serde_json::Value)>;

async fn analyze_instrument(
    State(state): State<AppState>,
    Query(query): Query<AnalyzeQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // "random" asks for a fresh draw every time: never from memory.
    let key = (query.seed.as_deref() != Some("random")).then(|| {
        format!(
            "{}|{:?}|{:?}|{:?}|{:?}|{:?}",
            query.symbol.to_ascii_uppercase(),
            query.range,
            query.benchmark,
            query.seed,
            query.paths,
            query.fd
        )
    });
    if let Some(k) = &key
        && let Some((at, v)) = state.analyzed.lock().expect("analyze cache").get(k)
        && at.elapsed() < ANALYZE_KEEP
    {
        return Ok(Json(v.clone()));
    }
    let analyzed = Arc::clone(&state.analyzed);
    let Json(value) = analyze_fresh(state, query).await?;
    if let Some(k) = key {
        let mut cache = analyzed.lock().expect("analyze cache");
        cache.retain(|_, (at, _)| at.elapsed() < ANALYZE_KEEP);
        cache.insert(k, (std::time::Instant::now(), value.clone()));
    }
    Ok(Json(value))
}

async fn analyze_fresh(
    state: AppState,
    query: AnalyzeQuery,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_domain::analysis::{AnalysisInput, DEFAULT_HORIZONS, DEFAULT_PATHS, MAX_PATHS, analyze};
    // Ten years by default: more out-of-sample days for validation (owner, 27 Nov 2026).
    let range = query.range.as_deref().unwrap_or("10y");
    let paths = query.paths.unwrap_or(DEFAULT_PATHS);
    if !(100..=MAX_PATHS).contains(&paths) {
        return Err(ApiError::bad_request(format!(
            "paths must be 100-{MAX_PATHS}"
        )));
    }
    let chart = state
        .yahoo
        .chart(&query.symbol, range)
        .await
        .map_err(ApiError::provider)?;
    let meta = &chart.meta;
    let seed = match chart.bars.last() {
        Some(last) => seed_for(
            query.seed.as_deref(),
            &meta.symbol,
            last.date,
            last.adjusted_close(),
        )?,
        None => seed_for(
            query.seed.as_deref(),
            &meta.symbol,
            chrono::NaiveDate::MIN,
            0.0,
        )?,
    };

    let (benchmark, selection) = match query.benchmark.as_deref().map(str::trim) {
        Some("none") => (None, "none"),
        Some(symbol) if !symbol.is_empty() && symbol != "auto" => (
            Some((validate_symbol(symbol).map_err(ApiError::provider)?, None)),
            "requested",
        ),
        _ => (
            markets::default_benchmark(
                &meta.symbol,
                meta.instrument_type.as_deref(),
                meta.currency.as_deref(),
            )
            .map(|(symbol, name)| (symbol.to_string(), Some(name.to_string()))),
            "auto",
        ),
    };
    let benchmark = benchmark.filter(|(symbol, _)| *symbol != meta.symbol);
    let bench_chart = match &benchmark {
        // A benchmark the caller asked for must work; an automatic one is best-effort.
        Some((symbol, _)) if selection == "requested" => Some(
            state
                .yahoo
                .chart(symbol, range)
                .await
                .map_err(ApiError::provider)?,
        ),
        Some((symbol, _)) => state.yahoo.chart(symbol, range).await.ok(),
        None => None,
    };

    let calendar = match (&benchmark, &bench_chart) {
        (Some((symbol, _)), Some(b)) if markets::is_local_benchmark(&meta.symbol, symbol) => {
            Some(b.bars.iter().map(|bar| bar.date).collect::<Vec<_>>())
        }
        _ => None,
    };
    let quality = quality_report(&chart, calendar.as_deref());

    let prices = chart
        .bars
        .iter()
        .map(|b| (b.date, b.adjusted_close()))
        .collect::<Vec<_>>();
    let bench_prices = bench_chart.as_ref().map(|b| {
        b.bars
            .iter()
            .map(|bar| (bar.date, bar.adjusted_close()))
            .collect::<Vec<_>>()
    });
    // The maths runs while the rules are tested and the news is fetched.
    let single = is_single_stock(meta.instrument_type.as_deref(), meta.name.as_deref());
    let symbol = meta.symbol.clone();
    let bench_symbol = benchmark.as_ref().map(|(s, _)| s.clone());
    let report_task = tokio::task::spawn_blocking(move || {
        analyze(&AnalysisInput {
            symbol: &symbol,
            prices: &prices,
            benchmark: bench_symbol.as_deref().zip(bench_prices.as_deref()),
            horizons: &DEFAULT_HORIZONS,
            n_paths: paths,
            seed,
            long_run_drift_from: single
                .then(|| bench_symbol.as_deref().zip(bench_prices.as_deref()))
                .flatten(),
        })
    });
    // Rules are tested on up to 10 years: the 3-month horizon needs 30+ separate calls.
    // Best-effort: the rest of the analysis does not depend on it.
    let mut news_vote = None;
    let mut company_story: Option<gm_integrations::news::Story> = None;
    let (signals, advice, signals_note) = match state.yahoo.chart(&meta.symbol, "10y").await {
        Ok(long) => match tokio::task::spawn_blocking(move || trading_signals(&long))
            .await
            .ok()
            .flatten()
        {
            Some((mut signals, every_day)) => {
                today::grade(&state, &meta.symbol, &mut signals);
                // Today's news can drive or veto the call (owner decision, 27 Nov 2026), but
                // only for a company: news found for "NIFTY 50" or "Bitcoin" is market
                // commentary, which the reader isn't built for.
                // Best-effort: a news outage leaves the rules' advice as it is.
                let name = meta.name.clone().unwrap_or_else(|| meta.symbol.clone());
                let news =
                    match is_single_stock(meta.instrument_type.as_deref(), meta.name.as_deref()) {
                        false => None,
                        true => match gather_news(&state, &name).await {
                            Ok((_, stories, _)) => {
                                let readings = read_stories(&state, &stories).await;
                                let v = vote_on(&state, &stories, &readings);
                                company_story =
                                    v.0.drivers.first().and_then(|&i| stories.get(i)).cloned();
                                Some(v)
                            }
                            Err(_) => None,
                        },
                    };
                let input = news.as_ref().map(|(vote, headlines)| {
                    gm_domain::analysis::signals::NewsInput { vote, headlines }
                });
                let advice = gm_domain::analysis::signals::advise_with_news(
                    &signals,
                    every_day,
                    input.as_ref(),
                );
                news_vote = news.map(|(vote, _)| vote);
                (Some(signals), Some(advice), None)
            }
            None => (
                None,
                None,
                Some(
                    "Not enough history to test the trading rules (needs about 1.5 years)."
                        .to_string(),
                ),
            ),
        },
        Err(e) => (
            None,
            None,
            Some(format!("Trading rules could not be tested: {e}")),
        ),
    };

    let report = report_task
        .await
        .map_err(|e| ApiError::bad_request(format!("analysis task failed: {e}")))?
        .map_err(|e| ApiError::bad_request(e.to_string()))?;

    let bench_currency = bench_chart.as_ref().and_then(|b| b.meta.currency.clone());
    let currency_note = match (&meta.currency, &bench_currency) {
        (Some(a), Some(b)) if a != b => Some(format!(
            "{} trades in {a} and the benchmark in {b}; beta and alpha include currency moves.",
            meta.symbol
        )),
        _ => None,
    };
    let fd = query
        .fd
        .filter(|r| (0.0..0.5).contains(r))
        .unwrap_or(gm_domain::analysis::DEPOSIT_RATE);
    let mut plain = gm_domain::analysis::plain::plain(
        &report,
        advice.as_ref(),
        fd,
        plain_kind(meta.instrument_type.as_deref(), meta.name.as_deref()),
    );
    // In rupees: what an Indian holding it gets back includes the currency's own move, so the
    // rows behind every ₹ figure are rebuilt from the price in rupees.
    let rupees = match rupee_view(&state, &chart, range).await {
        Some(v) => {
            let returns = gm_domain::fx::log_returns(&v.prices);
            let rows = tokio::task::spawn_blocking(move || {
                gm_domain::analysis::plain::range_rows(
                    &gm_domain::analysis::validation::chance_checks(&returns),
                )
            })
            .await
            .unwrap_or_default();
            if !rows.is_empty() {
                plain.ranges = rows;
            }
            let ((d0, r0), (d1, r1)) = (v.rate_from, v.rate_to);
            Some(serde_json::json!({
                "pair": v.pair,
                "rate_from": {"date": d0, "rate": r0},
                "rate_to": {"date": d1, "rate": r1},
                "note": format!(
                    "Every ₹ figure is in rupees: it includes the {}'s move against the rupee, from ₹{:.2} on {} to ₹{:.2} on {} ({:+.1}%). The other figures are in {}.",
                    v.currency, r0, d0.format("%-d %b %Y"), r1, d1.format("%-d %b %Y"), (r1 / r0 - 1.0) * 100.0, v.currency
                ),
            }))
        }
        None => None,
    };
    let (class, costs) = asset_of(meta);
    // Today's news and market moves, for every instrument (owner decision, 5 Dec 2026).
    let ctx = news_move::context(&state).await;
    let dated: Vec<(chrono::NaiveDate, f64)> = chart
        .bars
        .iter()
        .map(|b| (b.date, b.adjusted_close()))
        .collect();
    let news_move = news_move::for_share(
        &ctx,
        &meta.symbol,
        meta.name.as_deref().unwrap_or(&meta.symbol),
        &dated,
        news_vote.as_ref().map(|v| (v, company_story.as_ref())),
    );
    let lean = lean::view(
        &meta.symbol,
        &chart.bars,
        single,
        Some(&news_move),
        advice.as_ref(),
    );
    news_move::remember(&state, &meta.symbol, &lean, news_move.stance);
    Ok(Json(serde_json::json!({
        "lean": lean,
        "news_move": news_move,
        "spark": lean::spark(&chart.bars),
        "rupees": rupees,
        "asset": {
            "class": class,
            "route": gm_domain::asset::route(&meta.symbol, class),
            "costs": costs,
        },
        "report": report,
        "plain": plain,
        "scoreboard": gm_domain::analysis::plain::scoreboard(&report, signals.as_ref()),
        "signals": signals,
        "advice": advice,
        "signals_note": signals_note,
        "news_vote": news_vote,
        "news_weights": weights_summary(&state),
        "data": {
            "symbol": meta.symbol,
            "name": meta.name,
            "currency": meta.currency,
            "exchange": meta.exchange,
            "instrument_type": meta.instrument_type,
            "tradingview_symbol": meta.tradingview_symbol,
            "range": range,
            "source": chart.source,
            "fetched_at": chart.fetched_at,
            "quality": quality,
        },
        "benchmark": benchmark.map(|(symbol, name)| serde_json::json!({
            "symbol": symbol,
            "name": name.or_else(|| bench_chart.as_ref().and_then(|b| b.meta.name.clone())),
            "selection": selection,
            "used": report.benchmark.is_some(),
            "currency": bench_currency,
            "note": currency_note,
        })),
    })))
}

#[derive(Debug, Deserialize)]
struct GoalQuery {
    symbol: String,
    /// ₹ put in (default 10,000).
    amount: Option<f64>,
    /// ₹ profit wanted after costs; 0 or none answers with the realistic goals only.
    goal: Option<f64>,
    /// ₹ the most you'd lose before selling (default 5% of the amount).
    max_loss: Option<f64>,
}

/// "I want to make ₹X": for each holding period, how often the instrument's past stretches of
/// that length ended at or above the goal after costs, touched it along the way, reached it
/// before the loss limit, and what goal was realistic (`analysis/goal.rs`).
async fn goal_odds(
    State(state): State<AppState>,
    Query(q): Query<GoalQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_domain::analysis::goal::{GOAL_HORIZONS, goal_odds};
    let amount = q.amount.unwrap_or(10_000.0);
    if !(100.0..=1e10).contains(&amount) {
        return Err(ApiError::bad_request("amount must be ₹100 to ₹1,000 crore"));
    }
    let goal = q.goal.unwrap_or(0.0).max(0.0);
    let max_loss = q.max_loss.unwrap_or(amount * 0.05).max(0.0);
    let chart = state
        .yahoo
        .chart(&q.symbol, "10y")
        .await
        .map_err(ApiError::provider)?;
    // In rupees for a foreign-currency instrument, as the analysis' ₹ rows.
    let returns: Vec<f64> = match rupee_view(&state, &chart, "10y").await {
        Some(v) => gm_domain::fx::log_returns(&v.prices),
        None => {
            let closes: Vec<f64> = chart.bars.iter().map(|b| b.adjusted_close()).collect();
            closes.windows(2).map(|w| (w[1] / w[0]).ln()).collect()
        }
    };
    if returns.len() < GOAL_HORIZONS[0] + 20 {
        return Err(ApiError::bad_request(format!(
            "{}: too little history",
            chart.meta.symbol
        )));
    }
    let (_, costs) = asset_of(&chart.meta);
    let rows = tokio::task::spawn_blocking(move || {
        goal_odds(&returns, &GOAL_HORIZONS, amount, goal, max_loss, costs)
    })
    .await
    .map_err(|e| ApiError::bad_request(format!("goal task failed: {e}")))?;
    Ok(Json(serde_json::json!({
        "symbol": chart.meta.symbol,
        "amount": amount,
        "goal": goal,
        "max_loss": max_loss,
        "model": "past stretches",
        "rows": rows,
    })))
}

#[derive(Debug, Deserialize)]
struct ProjectionQuery {
    symbol: String,
    price: f64,
    seed: Option<String>,
    /// One fan this many trading days long (1 to `FUTURES_MAX_DAYS`), for the futures chart;
    /// without it, the standard 5, 21 and 63 days.
    days: Option<usize>,
}

/// The longest futures chart: five years of trading days.
const FUTURES_MAX_DAYS: usize = 1_250;
/// A drawn fan never needs more points than this; longer ones keep every k-th day.
const CHART_POINTS: usize = 250;

/// The Monte Carlo seed: a number if given, fresh OS entropy for "random", otherwise one taken
/// from the data (symbol, last close date, price): reproducible for the same data, a fresh draw
/// for every new price. The domain stays seeded; only this layer touches entropy.
fn seed_for(
    asked: Option<&str>,
    symbol: &str,
    last_date: chrono::NaiveDate,
    price: f64,
) -> Result<u64, ApiError> {
    use std::hash::{BuildHasher, Hasher};
    match asked.map(str::trim) {
        None | Some("") => Ok(gm_domain::analysis::montecarlo::data_seed(
            symbol,
            &last_date.to_string(),
            price,
        )),
        // ponytail: std's per-process random keys as entropy; no rand crate in this layer.
        Some("random") => Ok(std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()),
        Some(n) => n
            .parse()
            .map_err(|_| ApiError::bad_request("seed must be a number or \"random\"")),
    }
}

/// Keeps every k-th day (and the last) of a long fan, so a 5-year chart stays a few hundred
/// points; each path keeps the same days as the fan, whose `day` says which they are.
fn thin(p: &mut gm_domain::analysis::Projection, max_points: usize) {
    let n = p.fan.len();
    if n <= max_points {
        return;
    }
    let step = n.div_ceil(max_points);
    let keep = |i: usize| (i + 1).is_multiple_of(step) || i + 1 == n;
    let pick = |v: &mut Vec<f64>| {
        *v = v
            .iter()
            .enumerate()
            .filter(|(i, _)| keep(*i))
            .map(|(_, x)| *x)
            .collect();
    };
    p.fan = p
        .fan
        .iter()
        .enumerate()
        .filter(|(i, _)| keep(*i))
        .map(|(_, f)| f.clone())
        .collect();
    p.sample_paths.iter_mut().for_each(pick);
    pick(&mut p.typical_path);
    p.highlights.iter_mut().for_each(|h| pick(&mut h.path));
}

/// The forecast fan from a live price: the daily fit (10 years, refitted once per new close)
/// re-anchored at `price`, with today's move so far fed into GARCH. Milliseconds once fitted.
async fn live_projection(
    State(state): State<AppState>,
    Query(query): Query<ProjectionQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_domain::analysis::{DEFAULT_HORIZONS, DEFAULT_PATHS, LiveInput, live_projections};
    let chart = state
        .yahoo
        .chart(&query.symbol, "10y")
        .await
        .map_err(ApiError::provider)?;
    let symbol = chart.meta.symbol.clone();
    let Some(last) = chart.bars.last() else {
        return Err(ApiError::bad_request(format!("{symbol}: no daily history")));
    };
    let (last_date, last_close) = (last.date, last.adjusted_close());
    // A live price more than 50% from the last close is a bad input, not a market move.
    if !(query.price.is_finite()
        && query.price > 0.0
        && (query.price / last_close).ln().abs() < 0.7)
    {
        return Err(ApiError::bad_request(format!(
            "price must be a positive live price near the last close ({last_close:.2})"
        )));
    }
    let cached = state
        .live_fits
        .lock()
        .expect("live fits lock")
        .get(&symbol)
        .filter(|f| f.last_date == last_date)
        .cloned();
    let fit = match cached {
        Some(fit) => fit,
        None => {
            let closes: Vec<f64> = chart.bars.iter().map(|b| b.adjusted_close()).collect();
            let fit = tokio::task::spawn_blocking(move || {
                let returns: Vec<f64> = closes.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
                let garch = gm_domain::analysis::volatility::fit_garch(&returns, 252.0);
                let regime = gm_domain::analysis::regime::assess(&returns);
                let filtered = gm_domain::analysis::filtered::check(&returns, 252.0);
                Arc::new(LiveFit {
                    last_date,
                    last_close,
                    returns,
                    garch,
                    regime,
                    filtered,
                })
            })
            .await
            .map_err(|e| ApiError::bad_request(format!("fit failed: {e}")))?;
            state
                .live_fits
                .lock()
                .expect("live fits lock")
                .insert(symbol.clone(), Arc::clone(&fit));
            fit
        }
    };
    if fit.returns.len() < 60 {
        return Err(ApiError::bad_request(format!(
            "{symbol}: too little history"
        )));
    }
    let seed = seed_for(query.seed.as_deref(), &symbol, last_date, query.price)?;
    let horizons: Vec<usize> = match query.days {
        None => DEFAULT_HORIZONS.to_vec(),
        Some(d) if (1..=FUTURES_MAX_DAYS).contains(&d) => vec![d],
        Some(_) => {
            return Err(ApiError::bad_request(format!(
                "days must be 1-{FUTURES_MAX_DAYS}"
            )));
        }
    };
    let history_days = fit.returns.len();
    // A single stock grows like its market (long_run.rs): its days keep their own swings, but
    // their average is moved to the home index's. Over a year or five, growth is most of the fan.
    let meta = &chart.meta;
    let index = if is_single_stock(meta.instrument_type.as_deref(), meta.name.as_deref()) {
        match markets::default_benchmark(
            &symbol,
            meta.instrument_type.as_deref(),
            meta.currency.as_deref(),
        ) {
            Some((bench, name)) => state.yahoo.chart(bench, "10y").await.ok().and_then(|c| {
                let closes: Vec<f64> = c.bars.iter().map(|b| b.adjusted_close()).collect();
                (closes.len() > 250).then(|| {
                    let r: Vec<f64> = closes.windows(2).map(|w| (w[1] / w[0]).ln()).collect();
                    (r.iter().sum::<f64>() / r.len() as f64, name.to_string())
                })
            }),
            None => None,
        }
    } else {
        None
    };
    let drift_from = index
        .as_ref()
        .map_or("own history".to_string(), |(_, n)| n.clone());
    // The average daily move the futures use, as a yearly rate (252 sessions), for the
    // "how this forecast is made" panel.
    let drift_annual = 252.0
        * index.as_ref().map_or_else(
            || fit.returns.iter().sum::<f64>() / fit.returns.len() as f64,
            |(m, _)| *m,
        );
    let first_date = chart.bars.first().map(|b| b.date);
    // The tested period this chart falls in (the longest tested one not longer than it); beyond
    // three months nothing is tested, so neither the regime nor the filtered fan is used.
    let tested = query.days.and_then(|d| {
        gm_domain::analysis::validation::CHANCE_HORIZONS
            .iter()
            .rev()
            .find(|h| **h <= d && d <= gm_domain::analysis::validation::JUMP_DIFFUSION_FROM)
            .copied()
    });
    let regime_check = fit
        .regime
        .as_ref()
        .and_then(|g| g.checks.iter().find(|c| Some(c.horizon_days) == tested))
        .cloned();
    let filtered_check = fit
        .filtered
        .iter()
        .find(|c| Some(c.horizon_days) == tested)
        .cloned();
    let chart_model = if fit.garch.is_some() && filtered_check.as_ref().is_some_and(|c| c.better) {
        "filtered"
    } else {
        "bootstrap"
    };
    // A regime that beat ignoring it out of sample at this period sets the growth: the average
    // day of past windows that started in the same regime.
    let tilt = regime_check
        .as_ref()
        .filter(|c| c.used)
        .map(|c| c.mean_daily_in_state);
    let (drift_from, drift_annual) = match (&tilt, &fit.regime) {
        (Some(m), Some(g)) => (
            format!(
                "past {}s like today's",
                match g.state {
                    gm_domain::analysis::regime::State::Uptrend => "uptrend",
                    gm_domain::analysis::regime::State::Downtrend => "downtrend",
                }
            ),
            252.0 * m,
        ),
        _ => (drift_from, drift_annual),
    };
    let (price, sym) = (query.price, symbol.clone());
    let regime_now = fit.regime.clone();
    let projections = tokio::task::spawn_blocking(move || {
        let own = fit.returns.iter().sum::<f64>() / fit.returns.len() as f64;
        let returns: Vec<f64> = match (tilt, index) {
            (Some(m), _) => fit.returns.iter().map(|r| r - own + m).collect(),
            (None, Some((index_mean, _))) => {
                fit.returns.iter().map(|r| r - own + index_mean).collect()
            }
            (None, None) => fit.returns.clone(),
        };
        let mut out = live_projections(&LiveInput {
            symbol: &sym,
            returns: &returns,
            garch: fit.garch.as_ref(),
            last_close: fit.last_close,
            live_price: price,
            horizons: &horizons,
            n_paths: DEFAULT_PATHS,
            seed,
        });
        out.iter_mut().for_each(|p| thin(p, CHART_POINTS));
        out
    })
    .await
    .map_err(|e| ApiError::bad_request(format!("projection failed: {e}")))?;
    Ok(Json(serde_json::json!({
        "symbol": symbol,
        "price": query.price,
        "last_close": last_close,
        "last_date": last_date,
        "computed_at": chrono::Utc::now(),
        "history_days": history_days,
        "first_date": first_date,
        "drift_from": drift_from,
        "drift_annual": drift_annual,
        "chart_model": chart_model,
        "regime": regime_now.as_ref().map(|g| serde_json::json!({
            "state": g.state,
            "days_in_state": g.days_in_state,
            "trend": g.trend,
            "return_3m": g.return_3m,
            "vol_ratio": g.vol_ratio,
            "check": regime_check,
        })),
        "filtered": filtered_check,
        "projections": projections,
    })))
}

fn quality_report(
    chart: &ChartData,
    reference_days: Option<&[chrono::NaiveDate]>,
) -> gm_domain::quality::QualityReport {
    let action_days = chart
        .corporate_actions
        .iter()
        .map(|a| a.date())
        .collect::<Vec<_>>();
    let mut report = gm_domain::quality::assess(
        &chart.bars,
        reference_days,
        &action_days,
        chart.fetched_at.date_naive(),
    );
    if !chart.bad_prints_removed.is_empty() {
        report.warnings.push(format!(
            "{} bad price{} from the data vendor removed (a price that jumps away and straight back): {}",
            chart.bad_prints_removed.len(),
            if chart.bad_prints_removed.len() == 1 { "" } else { "s" },
            chart.bad_prints_removed.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", ")
        ));
        report.bad_prints_removed = chart.bad_prints_removed.clone();
    }
    report
}

#[derive(Debug, Deserialize)]
struct StreamQuery {
    symbols: String,
}

/// Server-Sent Events of live ticks for up to `MAX_SYMBOLS` symbols. The last known tick per
/// symbol is sent first so the UI isn't blank between trades.
async fn stream(
    State(state): State<AppState>,
    Query(query): Query<StreamQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let symbols = query
        .symbols
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(validate_symbol)
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(ApiError::provider)?;
    if symbols.is_empty() || symbols.len() > MAX_SYMBOLS {
        return Err(ApiError::bad_request(format!(
            "symbols must list 1-{MAX_SYMBOLS} instruments"
        )));
    }
    let initial = symbols
        .iter()
        .filter_map(|s| state.stream.last(s))
        .collect::<Vec<_>>();
    // NSE ticks carry no day high, day low or currency (#252): take them from today's minute
    // bars (cached) once, then widen the high and low with each tick.
    let mut day = std::collections::HashMap::new();
    for symbol in &symbols {
        if let Ok(Ok(d)) = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            state.yahoo.intraday(symbol, "1d"),
        )
        .await
        {
            let high = d.points.iter().map(|p| p.high).fold(f64::NAN, f64::max);
            let low = d.points.iter().map(|p| p.low).fold(f64::NAN, f64::min);
            day.insert(symbol.clone(), (high, low, d.meta.currency.clone()));
        }
    }
    let subscription = state.stream.subscribe(symbols);
    let live = futures_util::stream::unfold(subscription, |mut sub| async move {
        loop {
            match sub.ticks.recv().await {
                Ok(tick) if sub.symbols.contains(&tick.symbol) => return Some((tick, sub)),
                // Lagged: a slow client skipped ticks; the next one is still current.
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
            }
        }
    });
    let events = futures_util::StreamExt::map(
        futures_util::StreamExt::chain(futures_util::stream::iter(initial), live),
        move |mut tick| {
            fill_day(&mut tick, &mut day);
            Ok(Event::default()
                .event("tick")
                .json_data(&tick)
                .unwrap_or_else(|_| Event::default().comment("unserializable tick")))
        },
    );
    Ok(Sse::new(events).keep_alive(KeepAlive::default()))
}

/// Fills a tick's missing day high, low and currency from what is known of the day so far.
fn fill_day(
    tick: &mut gm_integrations::yahoo_stream::Tick,
    day: &mut std::collections::HashMap<String, (f64, f64, Option<String>)>,
) {
    let Some((high, low, currency)) = day.get_mut(&tick.symbol) else {
        return;
    };
    // NaN (no bars yet) loses to the price in max/min.
    *high = high.max(tick.price);
    *low = low.min(tick.price);
    tick.day_high = tick.day_high.or(Some(*high));
    tick.day_low = tick.day_low.or(Some(*low));
    if tick.currency.is_none() {
        tick.currency.clone_from(currency);
    }
}

type LiveWatch = std::collections::HashMap<
    String,
    (
        gm_integrations::yahoo_stream::Subscription,
        std::time::Instant,
    ),
>;

/// Most symbols one `/live` request may ask for: a page of Explore's table.
const LIVE_MAX: usize = 50;

#[derive(Debug, Deserialize)]
struct LiveQuery {
    symbols: String,
}

/// The latest streamed tick for each of up to `LIVE_MAX` symbols, keeping each on the stream
/// while it is asked for. A symbol with no tick yet (just subscribed, or its market closed) is
/// null, and the caller keeps the price it has. Nothing is fetched from Yahoo per symbol, so a
/// page of 50 can be asked for every 2 s.
async fn live(
    State(state): State<AppState>,
    Query(query): Query<LiveQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let symbols: Vec<String> = query
        .symbols
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(gm_integrations::yahoo::validate_symbol)
        .collect::<Result<_, _>>()
        .map_err(ApiError::provider)?;
    if symbols.is_empty() || symbols.len() > LIVE_MAX {
        return Err(ApiError::bad_request(format!(
            "symbols must list 1-{LIVE_MAX} instruments"
        )));
    }
    let ticks: serde_json::Map<String, serde_json::Value> = symbols
        .iter()
        .map(|s| {
            watch(&state, s);
            let tick = state.stream.last(s).map(|t| {
                serde_json::json!({
                    "price": t.price,
                    "change": t.change,
                    "change_pct": t.change_pct,
                    "at": t.tick_time,
                })
            });
            (s.clone(), tick.unwrap_or(serde_json::Value::Null))
        })
        .collect();
    Ok(Json(
        serde_json::json!({ "ticks": ticks, "source": "yahoo stream" }),
    ))
}

/// A symbol stays subscribed to the live stream this long after its last quote request.
const LIVE_WATCH: std::time::Duration = std::time::Duration::from_secs(120);

/// Keeps `symbol` on the live stream while someone is asking for it, and drops the ones nobody
/// asked for within `LIVE_WATCH`.
fn watch(state: &AppState, symbol: &str) {
    let mut watched = state.live_watch.lock().expect("live watch lock");
    let now = std::time::Instant::now();
    watched.retain(|_, (_, at)| now.duration_since(*at) < LIVE_WATCH);
    match watched.get_mut(symbol) {
        Some((_, at)) => *at = now,
        None => {
            let sub = state.stream.subscribe(BTreeSet::from([symbol.to_string()]));
            watched.insert(symbol.to_string(), (sub, now));
        }
    }
}

/// A company's annual and quarterly statements (#86), with where and when they came from.
async fn fundamentals(
    State(state): State<AppState>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let f = state
        .yahoo
        .fundamentals(&query.symbol)
        .await
        .map_err(ApiError::provider)?;
    // Each year's ratios (#87), its balance sheet averaged with the year before.
    let quality: Vec<serde_json::Value> = f
        .annual
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let prev = i.checked_sub(1).map(|j| &f.annual[j].values);
            serde_json::json!({
                "end": p.end,
                "ratios": gm_domain::analysis::company::quality(prev, &p.values),
            })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "symbol": f.symbol,
        "currency": f.currency,
        "quality": quality,
        "annual": f.annual,
        "quarterly": f.quarterly,
        "source": "Yahoo Finance fundamentals time series (as the company reported, in its currency)",
        "fetched_at": chrono::Utc::now(),
        "note": if f.annual.is_empty() { "No statements: an index, fund, currency or a company Yahoo has no figures for." } else { "About four years of annual figures and five quarters: all Yahoo serves free." },
    })))
}

async fn quote(
    State(state): State<AppState>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let chart = state
        .yahoo
        .chart(&query.symbol, "5d")
        .await
        .map_err(ApiError::provider)?;
    let mut meta = chart.meta.clone();
    // The chart is cached for a minute; the live stream's last tick is seconds old. While the
    // market is open, a newer tick replaces the price, its change and the time of the trade.
    watch(&state, &meta.symbol);
    let tick = state
        .stream
        .last(&meta.symbol)
        .filter(|t| meta.last_trade_at.is_none_or(|at| t.tick_time > at));
    let live = tick.is_some();
    if let Some(t) = tick {
        meta.last_price = Some(t.price);
        meta.change = Some(t.change);
        meta.change_pct = Some(t.change_pct);
        meta.last_trade_at = Some(t.tick_time);
        if t.day_volume.is_some() {
            meta.day_volume = t.day_volume;
        }
    }
    let mut close_range = close_range(&state, &meta).await;
    // BSE serves no minute bars for many listings; its NSE twin trades the same share (#252).
    if close_range.is_none()
        && let Some(base) = meta.symbol.strip_suffix(".BO")
    {
        let mut twin = meta.clone();
        twin.symbol = format!("{base}.NS");
        close_range = self::close_range(&state, &twin).await;
    }
    // How far behind the market the price is: a delayed feed (BSE about 15 min, CME futures
    // about 10) or a share nobody has traded for a while. Only while the market is open.
    let behind_secs = meta
        .last_trade_at
        .filter(|_| meta.market_open)
        .map(|at| (chrono::Utc::now() - at).num_seconds().max(0));
    Ok(Json(serde_json::json!({
        "quote": meta,
        "source": if live { "yahoo stream" } else { chart.source.as_str() },
        "fetched_at": chart.fetched_at,
        "delayed": behind_secs.is_some_and(|s| s > LIVE_WITHIN_SECS),
        "behind_secs": behind_secs,
        "close_range": close_range,
    })))
}

/// A price is "live" when its last trade is at most this old while the market is open: NSE and
/// crypto ticks arrive every 1-3 s (measured 25 Nov 2026), so a minute without one means a
/// delayed feed or a share nobody is trading.
const LIVE_WITHIN_SECS: i64 = 60;

/// While the session runs: where today's close is likely to land (9 in 10), from the price now,
/// a year of open-to-close moves and the share of the session gone (the server's clock against
/// the exchange's own session times). Best-effort: None when any part is missing.
async fn close_range(
    state: &AppState,
    meta: &gm_integrations::yahoo::InstrumentMeta,
) -> Option<[f64; 2]> {
    use gm_domain::analysis::close_range::{close_range_today, open_to_close_vol};
    let price = meta.last_price.filter(|_| meta.market_open)?;
    let day = state.yahoo.intraday(&meta.symbol, "1d").await.ok()?;
    let (start, end) = (day.session_start?, day.session_end?);
    let now = chrono::Utc::now().timestamp();
    let elapsed = (now - start) as f64 / (end - start).max(1) as f64;
    let year = state.yahoo.chart(&meta.symbol, "1y").await.ok()?;
    let moves: Vec<(f64, f64)> = year.bars.iter().map(|b| (b.open, b.close)).collect();
    let (lo, hi) = close_range_today(price, open_to_close_vol(&moves)?, elapsed)?;
    Some([lo, hi])
}

/// Stories naming the company from every news source, newest first and de-duplicated, with
/// each source's outcome. Errors only when every source fails.
const NEWS_WAIT: std::time::Duration = std::time::Duration::from_secs(6);

async fn gather_news(
    state: &AppState,
    name: &str,
) -> Result<
    (
        String,
        Vec<gm_integrations::news::Story>,
        Vec<serde_json::Value>,
    ),
    ApiError,
> {
    use gm_integrations::news::Story;
    use gm_integrations::{
        gdelt::{company_phrase, news_query},
        news::{dedupe_key, mentions},
    };
    let phrase = company_phrase(name).ok_or_else(|| {
        ApiError::bad_request(format!("{name:?} is too short to search news for"))
    })?;
    let gdelt_query = news_query(name).unwrap_or_default();

    // Every source at once; each one's outcome is reported, and one failing never hides others.
    // GDELT paces callers through one lock; a request never waits more than this for it.
    let gdelt = async {
        tokio::time::timeout(NEWS_WAIT, state.gdelt.articles(&gdelt_query))
            .await
            .unwrap_or_else(|_| {
                Err(gm_integrations::ProviderError::Unavailable(
                    "gdelt: busy, skipped for this request".into(),
                ))
            })
    };
    let (google, feeds, gdelt) =
        tokio::join!(state.news.google(&phrase), state.news.feeds(), gdelt,);
    let mut sources = Vec::new();
    let mut stories: Vec<Story> = Vec::new();
    let mut report = |name: &str, result: Result<Vec<Story>, String>| match result {
        Ok(found) => {
            sources.push(serde_json::json!({ "name": name, "ok": true, "count": found.len(), "error": null }));
            stories.extend(found);
        }
        Err(e) => {
            sources.push(serde_json::json!({ "name": name, "ok": false, "count": 0, "error": e }))
        }
    };
    report(
        gm_integrations::news::GOOGLE_NEWS,
        google.map(|s| s.to_vec()).map_err(|e| e.to_string()),
    );
    for (name, result) in feeds {
        report(
            name,
            result
                .map(|s| s.iter().filter(|x| mentions(x, &phrase)).cloned().collect())
                .map_err(|e| e.to_string()),
        );
    }
    report(
        "GDELT",
        gdelt
            .map(|found| {
                found
                    .into_iter()
                    .map(|a| Story {
                        title: a.title,
                        url: a.url,
                        publisher: a.domain,
                        source: "GDELT".to_string(),
                        seen_at: a.seen_at,
                        summary: None,
                    })
                    .collect()
            })
            .map_err(|e| e.to_string()),
    );
    if sources.iter().all(|s| s["ok"] == false) {
        let errors: Vec<_> = sources.iter().filter_map(|s| s["error"].as_str()).collect();
        return Err(ApiError::provider(
            gm_integrations::ProviderError::Unavailable(errors.join("; ")),
        ));
    }
    // Newest first, one entry per story across sources. Every source is already recent
    // (Google News `when:3d`, GDELT 3 days, publisher feeds hold their latest items).
    stories.sort_by_key(|s| std::cmp::Reverse(s.seen_at));
    let mut seen = std::collections::HashSet::new();
    stories.retain(|s| seen.insert(dedupe_key(&s.title)));
    Ok((phrase, stories, sources))
}

/// One reading per story: the configured model's when it answers, otherwise the built-in reader.
async fn read_stories(
    state: &AppState,
    stories: &[gm_integrations::news::Story],
) -> Vec<gm_domain::analysis::news_reader::Reading> {
    use gm_domain::analysis::news_reader::read_headline;
    if let Some(llm) = &state.llm
        && !stories.is_empty()
    {
        // Never wait for the model: use what it has read, queue the rest, and let the built-in
        // reader cover until then.
        let titles: Vec<String> = stories.iter().map(|s| s.title.clone()).collect();
        llm.read_in_background(&titles, false);
        return llm
            .cached(&titles)
            .into_iter()
            .zip(stories)
            .map(|(cached, s)| cached.unwrap_or_else(|| read_headline(&s.title)))
            .collect();
    }
    stories.iter().map(|s| read_headline(&s.title)).collect()
}

/// A single company's shares. Company news votes only for these, and their long-run growth is
/// taken from their market. Yahoo labels Indian ETFs (GOLDBEES, MON100) "EQUITY", so names that
/// say ETF, BeES, fund or index are not single companies.
fn is_single_stock(instrument_type: Option<&str>, name: Option<&str>) -> bool {
    let fund = name.is_some_and(|n| {
        let n = n.to_lowercase();
        ["etf", "bees", " fund", "index", "nifty", "sensex"]
            .iter()
            .any(|w| n.contains(w))
    });
    instrument_type == Some("EQUITY") && !fund
}

/// Today's news vote from the readings, and the headlines behind it.
/// What the news vote is weighed with, for the page to say.
fn weights_summary(state: &AppState) -> serde_json::Value {
    match state.news_weights.read().expect("weights lock").as_ref() {
        Some(w) if w.is_authoritative() => serde_json::json!({
            "fitted": true,
            // Since 0.21 the vote uses the judgement weights; the fit is the evidence.
            "used_for_vote": false,
            "n_events": w.n_events,
            "first": w.first,
            "last": w.last,
            "voting_kinds": w.per_kind,
        }),
        _ => serde_json::json!({ "fitted": false }),
    }
}

/// The news vote on a company's headlines, with the judgement weights (owner decision, 5 Dec
/// 2026); the calibration's fitted weights are reported beside it as evidence.
fn vote_on(
    _state: &AppState,
    stories: &[gm_integrations::news::Story],
    readings: &[gm_domain::analysis::news_reader::Reading],
) -> (gm_domain::analysis::news_reader::NewsVote, Vec<String>) {
    let now = chrono::Utc::now();
    let aged: Vec<_> = readings
        .iter()
        .cloned()
        .zip(stories)
        .map(|(r, s)| (r, (now - s.seen_at).num_minutes() as f64 / 60.0))
        .collect();
    // The judgement weights decide the stance (owner decision, 5 Dec 2026: news changes the
    // action both ways, labelled "no track record yet"). The fitted study found no kind of news
    // that kept moving prices after the day; it is shown as the evidence, not used to silence
    // the vote.
    let vote = gm_domain::analysis::news_reader::news_vote(&aged);
    let headlines = vote
        .drivers
        .iter()
        .map(|&i| stories[i].title.clone())
        .collect();
    (vote, headlines)
}

/// Recent news that mentions the instrument (GDELT), the tone of its coverage, and how the price
/// moved after each story beyond what the market explains. Measurement only; nothing is stored.
/// Google News topic searches behind the desk (last day), besides the publisher feeds.
const DESK_QUERIES: [(&str, &str); 4] = [
    (
        "Google News: India",
        "RBI OR rupee OR FII OR FPI OR Sensex OR Nifty when:1d",
    ),
    (
        "Google News: global",
        "\"Federal Reserve\" OR \"crude oil\" OR \"gold price\" OR \"silver price\" OR \"Wall Street\" OR dollar when:1d",
    ),
    (
        "Google News: AI",
        "Groq OR OpenAI OR Nvidia OR xAI OR Anthropic OR \"AI stocks\" when:1d",
    ),
    // Moneycontrol's own RSS answers 403 to automated readers (30 Nov 2026) and served a 2017
    // story before that; Google News carries its stories, minutes old.
    ("Google News: Moneycontrol", "site:moneycontrol.com when:1d"),
];
/// Stories older than this leave the desk.
const DESK_HOURS: f64 = 36.0;
const DESK_MAX: usize = 150;

/// The market news desk: every publisher feed and a few topic searches, newest first, each
/// headline read for what it means for gold, the rupee, banks, IT, oil marketers and US shares,
/// and the resulting lean per asset (uncalibrated; shown as a lean, never as a call).
/// How often the news recorder reads the desk sources.
const RECORD_EVERY: std::time::Duration = std::time::Duration::from_secs(30 * 60);
/// How often the desk sources are read while NSE trades.
const LIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Weekdays 09:00–16:00 IST: NSE's session (09:15–15:30) with its pre-open and the first
/// half hour after the close, when results and filings land. Holidays count as trading days;
/// polling a quiet feed once a minute costs little.
fn nse_hours(now: chrono::DateTime<chrono::Utc>) -> bool {
    use chrono::{Datelike, Timelike, Weekday};
    let ist = now + chrono::Duration::minutes(330);
    let minute = ist.hour() * 60 + ist.minute();
    !matches!(ist.weekday(), Weekday::Sat | Weekday::Sun) && (9 * 60..16 * 60).contains(&minute)
}

/// Every desk source at once (each with its outcome), stories newest first, one per title.
async fn desk_stories(
    state: &AppState,
) -> (Vec<serde_json::Value>, Vec<gm_integrations::news::Story>) {
    use gm_integrations::news::Story;
    let topics = DESK_QUERIES.map(|(name, query)| {
        let news = state.news.clone();
        async move {
            let result = tokio::time::timeout(NEWS_WAIT, news.google_query(query))
                .await
                .unwrap_or_else(|_| {
                    Err(gm_integrations::ProviderError::Unavailable(
                        "no answer in time".into(),
                    ))
                });
            (name, result)
        }
    });
    let (feeds, topics) = tokio::join!(state.news.feeds(), futures_util::future::join_all(topics));
    let mut sources = Vec::new();
    let mut stories: Vec<Story> = Vec::new();
    let mut desk = state.desk.lock().expect("desk lock");
    for (name, result) in feeds.into_iter().chain(topics) {
        let (source, found) = merge_source(&mut desk.last_good, name, result);
        sources.push(source);
        stories.extend(found);
    }
    drop(desk);
    (sources, earliest_copies(stories))
}

/// One source's stories for the desk, each tagged with the source (so each takes its own turn in
/// the fair mix). A source that fails keeps its last good stories (0.22): dropping them made the
/// desk's times jump back and forth as feeds came and went.
fn merge_source(
    last_good: &mut std::collections::HashMap<String, Vec<gm_integrations::news::Story>>,
    name: &str,
    result: Result<
        std::sync::Arc<Vec<gm_integrations::news::Story>>,
        gm_integrations::ProviderError,
    >,
) -> (serde_json::Value, Vec<gm_integrations::news::Story>) {
    match result {
        Ok(found) => {
            let found: Vec<_> = found
                .iter()
                .cloned()
                .map(|mut st| {
                    st.source = name.to_string();
                    st
                })
                .collect();
            last_good.insert(name.to_string(), found.clone());
            (
                serde_json::json!({ "name": name, "ok": true, "count": found.len(), "error": null }),
                found,
            )
        }
        Err(e) => {
            let kept = last_good.get(name).cloned().unwrap_or_default();
            (
                serde_json::json!({
                    "name": name, "ok": false, "count": kept.len(), "kept": !kept.is_empty(),
                    "error": e.to_string(),
                }),
                kept,
            )
        }
    }
}

/// One copy of each story, newest first, each at its earliest time: a later copy (a syndicated
/// repost) can't move a story's time.
fn earliest_copies(
    mut stories: Vec<gm_integrations::news::Story>,
) -> Vec<gm_integrations::news::Story> {
    stories.sort_by_key(|s| s.seen_at);
    let mut seen = std::collections::HashSet::new();
    stories.retain(|s| seen.insert(gm_integrations::news::dedupe_key(&s.title)));
    stories.sort_by_key(|s| std::cmp::Reverse(s.seen_at));
    stories
}

/// The desk is rebuilt this often around the clock (0.22): feeds are cached for about a minute,
/// so a faster loop finds nothing new.
const DESK_EVERY: std::time::Duration = std::time::Duration::from_secs(60);
/// A request fetches the feeds itself only when the last build is older than this (tests, or a
/// stalled loop).
const DESK_FRESH: std::time::Duration = std::time::Duration::from_secs(3 * 60);
/// Lags kept per source for its median (about the last hour or two of new stories).
const LAG_KEEP: usize = 50;
/// A story first seen more than this after its publisher's time is an old one resurfacing, not
/// a measure of how fast the feed is.
const LAG_MAX_MINUTES: f64 = 360.0;

#[derive(Default)]
struct DeskCache {
    /// The last build: when, the sources' states and every story.
    built: Option<(
        chrono::DateTime<chrono::Utc>,
        Vec<serde_json::Value>,
        Vec<gm_integrations::news::Story>,
    )>,
    /// Each source's last good stories, served while it fails.
    last_good: std::collections::HashMap<String, Vec<gm_integrations::news::Story>>,
    /// Per source, minutes from the publisher's time to this server first seeing the story.
    lags: std::collections::HashMap<String, std::collections::VecDeque<f64>>,
}

/// The middle value, for a source's lag.
fn median(v: &std::collections::VecDeque<f64>) -> Option<f64> {
    let mut s: Vec<f64> = v.iter().copied().collect();
    s.sort_by(f64::total_cmp);
    s.get(s.len() / 2).copied()
}

/// Fetches every feed once, measures each source's lag on the stories new since the last build,
/// and keeps the result for every request until the next build.
async fn desk_build(
    state: &AppState,
) -> (
    chrono::DateTime<chrono::Utc>,
    Vec<serde_json::Value>,
    Vec<gm_integrations::news::Story>,
) {
    let (mut sources, stories) = desk_stories(state).await;
    let now = chrono::Utc::now();
    let mut desk = state.desk.lock().expect("desk lock");
    if let Some((_, _, before)) = &desk.built {
        let new = fresh_lags(before, &stories, now);
        for (source, minutes) in new {
            let q = desk.lags.entry(source).or_default();
            q.push_back(minutes);
            if q.len() > LAG_KEEP {
                q.pop_front();
            }
        }
    }
    for src in &mut sources {
        let lag = src["name"]
            .as_str()
            .and_then(|n| desk.lags.get(n))
            .and_then(median);
        src["lag_minutes"] = serde_json::json!(lag.map(|m| (m * 10.0).round() / 10.0));
    }
    desk.built = Some((now, sources.clone(), stories.clone()));
    (now, sources, stories)
}

/// Minutes from publication to first sight here, for stories that are new since the last build.
/// Only stories published after the source's newest one last time count: a search that
/// re-ranks an hours-old story is not a feed being slow, and a source with nothing last time
/// (it failed, or the server just started) only sets its baseline.
fn fresh_lags(
    before: &[gm_integrations::news::Story],
    stories: &[gm_integrations::news::Story],
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<(String, f64)> {
    use gm_integrations::news::dedupe_key;
    let known: std::collections::HashSet<String> =
        before.iter().map(|s| dedupe_key(&s.title)).collect();
    let mut newest: std::collections::HashMap<&str, chrono::DateTime<chrono::Utc>> =
        std::collections::HashMap::new();
    for s in before {
        let n = newest.entry(s.source.as_str()).or_insert(s.seen_at);
        *n = (*n).max(s.seen_at);
    }
    stories
        .iter()
        .filter(|s| !known.contains(&dedupe_key(&s.title)))
        .filter(|s| {
            newest
                .get(s.source.as_str())
                .is_some_and(|n| s.seen_at > *n)
        })
        .map(|s| {
            (
                s.source.clone(),
                (now - s.seen_at).num_seconds() as f64 / 60.0,
            )
        })
        .filter(|(_, m)| (0.0..=LAG_MAX_MINUTES).contains(m))
        .collect()
}

/// The latest desk build, or a fresh one when there is none recent.
async fn desk_snapshot(
    state: &AppState,
) -> (
    Vec<serde_json::Value>,
    Vec<gm_integrations::news::Story>,
    chrono::DateTime<chrono::Utc>,
) {
    let built = state.desk.lock().expect("desk lock").built.clone();
    match built {
        Some((at, sources, stories))
            if (chrono::Utc::now() - at).to_std().unwrap_or_default() < DESK_FRESH =>
        {
            (sources, stories, at)
        }
        _ => {
            let (at, sources, stories) = desk_build(state).await;
            (sources, stories, at)
        }
    }
}

/// Once a trading day, after 16:00 IST: the day's 1-minute bars for every NIFTY 50 stock and
/// NIFTY, so day-trading rules can be tested on more than the 60 days Yahoo keeps.
async fn keep_intraday(state: &AppState, rec: &recorder::Recorder) {
    let ist = chrono::Utc::now() + chrono::Duration::minutes(330);
    let today = ist.date_naive();
    let weekend = matches!(
        chrono::Datelike::weekday(&today),
        chrono::Weekday::Sat | chrono::Weekday::Sun
    );
    if weekend
        || ist.time() < chrono::NaiveTime::from_hms_opt(16, 0, 0).expect("valid time")
        || rec.intraday_path(today).exists()
    {
        return;
    }
    let mut lines = Vec::new();
    let symbols = gm_integrations::universe::NIFTY50
        .iter()
        .map(|(s, _)| *s)
        .chain(std::iter::once("^NSEI"));
    for symbol in symbols {
        let Ok(data) = state.yahoo.intraday(symbol, "1d").await else {
            continue;
        };
        // Only a session that happened today (holidays repeat the previous one).
        let session_day = data
            .points
            .first()
            .and_then(|p| chrono::DateTime::from_timestamp(p.t + 330 * 60, 0))
            .map(|d| d.date_naive());
        if session_day == Some(today) {
            lines.push(serde_json::json!({ "symbol": symbol, "points": data.points }).to_string());
        }
    }
    let rec_lines = lines.len();
    match rec.write_intraday(today, &lines) {
        Ok(true) => tracing::info!(instruments = rec_lines, "kept today's 1-minute bars"),
        Ok(false) => {}
        Err(error) => tracing::warn!(%error, "could not keep today's 1-minute bars"),
    }
}

#[derive(Debug, Deserialize)]
struct ImportQuery {
    /// "backfill" (recorded headlines) or "model" (model readings).
    file: String,
}

/// Bring the workstation backfill onto the server's volume, in chunks under the 2 MB body limit
/// (`scripts/upload_backfill.sh`). Only records not already there are appended.
async fn import_calibration(
    State(state): State<AppState>,
    Query(query): Query<ImportQuery>,
    body: String,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (Some(live), Some(backfill)) = (state.recorder.clone(), state.backfill.clone()) else {
        return Err(ApiError::bad_request(
            "the recorder is off: set GM_DATA_DIR",
        ));
    };
    let file = query.file.clone();
    let added = tokio::task::spawn_blocking(move || match file.as_str() {
        "backfill" => backfill.import_records(&body).map_err(|e| e.to_string()),
        "model" => live.import_model_readings(&body).map_err(|e| e.to_string()),
        other => Err(format!("file must be backfill or model, not {other:?}")),
    })
    .await
    .map_err(|e| ApiError::bad_request(format!("import task failed: {e}")))?
    .map_err(ApiError::bad_request)?;
    Ok(Json(
        serde_json::json!({ "file": query.file, "added": added }),
    ))
}

/// The calibration run so far: what was recorded, and what prices did 1 and 5 sessions after
/// each kind of news (company news beyond NIFTY, market news raw), with how many events each
/// group has. A group with `enough` events can start replacing a judgement weight.
#[derive(Debug, Deserialize)]
struct CalibrationQuery {
    /// "best" (default: the model's stored reading where there is one, else the built-in
    /// reader, as the live vote reads), "built-in", or "model" (only headlines it has read).
    reader: Option<String>,
}

/// Which readings the calibration uses.
#[derive(Clone, Copy, PartialEq)]
enum ReaderChoice {
    Best,
    BuiltIn,
    Model,
}

/// The calibration study: events from the recording (live and backfill), what prices did 1 and
/// 5 sessions after (company news beyond NIFTY 50, market news raw), and the weights fitted on
/// the 5-session company moves.
async fn calibrate(
    state: &AppState,
    rec: Arc<recorder::Recorder>,
    choice: ReaderChoice,
) -> Result<
    (
        serde_json::Value,
        gm_domain::analysis::news_reader::FittedWeights,
    ),
    ApiError,
> {
    use futures_util::StreamExt;
    use gm_domain::analysis::{
        macro_news::ASSETS,
        news::{EventOutcome, MIN_EVENTS, event_study},
        news_reader::{NON_VOTING, fit_weights},
    };
    use recorder::{event_date, window_after, window_return};
    let (records, model, flips) = tokio::task::spawn_blocking(move || {
        rec.read_all()
            .map(|records| (records, rec.model_readings(), rec.flips()))
    })
    .await
    .map_err(|e| ApiError::bad_request(format!("calibration task failed: {e}")))?
    .map_err(|e| ApiError::bad_request(format!("cannot read the recording: {e}")))?;

    // One event per (instrument, kind or theme, day): many outlets, one event.
    let mut seen = std::collections::HashSet::new();
    let mut company = Vec::new(); // (symbol, kind, direction, materiality, day)
    let mut market = Vec::new(); // (symbol, asset, direction, day)
    let mut by_model = 0;
    for r in &records {
        let day = event_date(r.seen_at);
        let reading = match (choice, model.get(&r.title)) {
            (ReaderChoice::BuiltIn, _) | (ReaderChoice::Best, None) => Some(&r.reading),
            (_, Some(m)) => Some(m),
            (ReaderChoice::Model, None) => None,
        };
        if let Some(reading) = reading
            && reading.direction != 0
            && !NON_VOTING.contains(&reading.kind.as_str())
        {
            for symbol in &r.symbols {
                if seen.insert((symbol.clone(), reading.kind.clone(), day)) {
                    by_model += usize::from(reading.reader != "built-in");
                    company.push((
                        symbol.clone(),
                        reading.kind.clone(),
                        reading.direction,
                        reading.materiality,
                        day,
                    ));
                }
            }
        }
        for (asset, direction) in &r.impacts {
            if let Some((_, _, symbol)) = ASSETS.iter().find(|(key, _, _)| key == asset)
                && seen.insert((symbol.to_string(), format!("theme:{}", r.theme), day))
            {
                market.push((symbol.to_string(), asset.clone(), *direction, day));
            }
        }
    }
    let mut symbols: std::collections::BTreeSet<String> =
        company.iter().map(|e| e.0.clone()).collect();
    symbols.extend(market.iter().map(|e| e.0.clone()));
    symbols.extend(flips.iter().map(|f| f.symbol.clone()));
    symbols.insert("^NSEI".to_string());
    // Five years of prices: the backfill reaches three years back.
    let bars: std::collections::HashMap<String, Vec<(chrono::NaiveDate, f64)>> =
        futures_util::stream::iter(symbols)
            .map(|symbol| {
                let yahoo = state.yahoo.clone();
                async move {
                    let chart = yahoo.chart(&symbol, "5y").await.ok()?;
                    let closes = chart
                        .bars
                        .iter()
                        .map(|b| (b.date, b.adjusted_close()))
                        .collect();
                    Some((symbol, closes))
                }
            })
            .buffer_unordered(4)
            .filter_map(|x| async move { x })
            .collect()
            .await;
    let nifty = bars.get("^NSEI");
    let company_at = |h: usize| -> Vec<(String, EventOutcome)> {
        company
            .iter()
            .filter_map(|(symbol, kind, direction, materiality, day)| {
                let own = window_return(bars.get(symbol)?, *day, h)?;
                let index = window_return(nifty?, *day, h)?;
                Some((
                    symbol.clone(),
                    EventOutcome {
                        group: kind.clone(),
                        direction: *direction,
                        materiality: *materiality,
                        abnormal: own - index,
                    },
                ))
            })
            .collect()
    };
    let market_at = |h: usize| -> Vec<EventOutcome> {
        market
            .iter()
            .filter_map(|(symbol, asset, direction, day)| {
                Some(EventOutcome {
                    group: asset.clone(),
                    direction: *direction,
                    materiality: 2,
                    abnormal: window_return(bars.get(symbol)?, *day, h)?,
                })
            })
            .collect()
    };
    let study = |h: usize| {
        let c: Vec<EventOutcome> = company_at(h).into_iter().map(|(_, e)| e).collect();
        serde_json::json!({ "company": event_study(&c), "market": event_study(&market_at(h)) })
    };
    // Weights are fitted on what was still to be earned after the news was out (from the event
    // day's close), not on the same-day reaction nobody reading the headline could catch.
    let five: Vec<(String, i8, f64)> = company
        .iter()
        .filter_map(|(symbol, kind, direction, _, day)| {
            let own = window_after(bars.get(symbol)?, *day, 5)?;
            let index = window_after(nifty?, *day, 5)?;
            Some((kind.clone(), *direction, own - index))
        })
        .collect();
    let days: Vec<chrono::NaiveDate> = company.iter().map(|e| e.4).collect();
    let weights = fit_weights(
        &five,
        days.iter().min().copied(),
        days.iter().max().copied(),
    );
    // News-driven leans (0.21): the move after the day the news changed the lean, signed by
    // which way the news pointed, against a round trip's cost.
    let flip_score = |h: usize| {
        let moves: Vec<f64> = flips
            .iter()
            .filter_map(|f| {
                let r = window_after(bars.get(&f.symbol)?, event_date(f.at), h)?;
                Some(f64::from(f.stance) * r)
            })
            .collect();
        let n = moves.len();
        serde_json::json!({
            "n": n,
            "mean": (n > 0).then(|| moves.iter().sum::<f64>() / n as f64),
            "beat_costs": (n > 0).then(|| moves.iter().filter(|m| **m > gm_domain::analysis::signals::ROUND_TRIP_COST).count() as f64 / n as f64),
        })
    };
    let json = serde_json::json!({
        "news_flips": {
            "recorded": flips.len(),
            "after_1_session": flip_score(1),
            "after_5_sessions": flip_score(5),
            "note": "Leans that today's news changed, scored once their days have passed: the move after the day, signed by which way the news pointed. 'beat_costs' is the share that earned more than a round trip's cost.",
        },
        "recording": true,
        "reader": match choice { ReaderChoice::Best => "best", ReaderChoice::BuiltIn => "built-in", ReaderChoice::Model => "model" },
        "n_records": records.len(),
        "model_readings": model.len(),
        "first_seen": records.iter().map(|r| r.seen_at).min(),
        "last_recorded": records.iter().map(|r| r.recorded_at).max(),
        "company_events": company.len(),
        "company_events_read_by_model": by_model,
        "market_events": market.len(),
        "min_events": MIN_EVENTS,
        "after_1_session": study(1),
        "after_5_sessions": study(5),
        "fitted_weights": &weights,
        "note": "after_* studies include the day the news came out (the reaction). Fitted weights use only the move still to come after that day's close, beyond NIFTY 50 over 5 sessions: a kind of company news votes only with 30+ events and a significant move in the direction it was read.",
    });
    Ok((json, weights))
}

/// The calibration run so far: what was recorded, what prices did after each kind of news, and
/// the fitted weights the news vote uses.
async fn calibration(
    State(state): State<AppState>,
    Query(query): Query<CalibrationQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let Some(rec) = state.recorder.clone() else {
        return Ok(Json(serde_json::json!({
            "recording": false,
            "note": "The news recorder is off: set GM_DATA_DIR to a persistent directory.",
        })));
    };
    let choice = match query.reader.as_deref().unwrap_or("best") {
        "best" => ReaderChoice::Best,
        "built-in" => ReaderChoice::BuiltIn,
        "model" | "llm" => ReaderChoice::Model,
        other => {
            return Err(ApiError::bad_request(format!(
                "reader must be best, built-in or model, not {other:?}"
            )));
        }
    };
    Ok(Json(calibrate(&state, rec, choice).await?.0))
}

/// The desk's headlines, each read (by the model where it has read it), and the leans per asset.
struct DeskRead {
    sources: Vec<serde_json::Value>,
    stories: Vec<gm_integrations::news::Story>,
    readings: Vec<(gm_domain::analysis::macro_news::MacroReading, f64)>,
    leans: Vec<gm_domain::analysis::macro_news::AssetLean>,
    /// When the desk was built: the time it is "as of".
    built: chrono::DateTime<chrono::Utc>,
    n_model: usize,
}

async fn desk_read(state: &AppState) -> DeskRead {
    use gm_domain::analysis::macro_news::{asset_leans, read_macro};
    use gm_integrations::news::Story;
    let (sources, mut stories, built) = desk_snapshot(state).await;
    // Ages run from the newest story (never later than now): in a session that is minutes ago;
    // over a weekend the desk reads "as of" Friday's news instead of decaying it to nothing.
    let now = stories
        .iter()
        .map(|s| s.seen_at)
        .max()
        .unwrap_or_else(chrono::Utc::now)
        .min(chrono::Utc::now());
    let hours = |s: &Story| (now - s.seen_at).num_seconds() as f64 / 3600.0;
    stories.retain(|s| hours(s) <= DESK_HOURS);
    // Each source in turn, so Google News's hundreds can't crowd out the publishers and NSE.
    let stories = gm_integrations::news::fair_mix(stories, DESK_MAX);
    // The model's market readings where it has read the headline (queued otherwise); the
    // keyword reader for the rest.
    let titles: Vec<String> = stories.iter().map(|s| s.title.clone()).collect();
    let model: Vec<Option<_>> = match &state.llm {
        Some(llm) => {
            llm.read_in_background(&titles, true);
            llm.cached_market(&titles)
        }
        None => vec![None; titles.len()],
    };
    let n_model = model.iter().filter(|m| m.is_some()).count();
    let readings: Vec<_> = stories
        .iter()
        .zip(model)
        .map(|(s, m)| {
            let reading = match m {
                Some((theme, impacts)) => {
                    gm_domain::analysis::macro_news::reading_from(&theme, &impacts)
                }
                None => read_macro(&s.title),
            };
            (reading, hours(s))
        })
        .collect();
    let leans = asset_leans(&readings);
    DeskRead {
        sources,
        stories,
        readings,
        leans,
        built,
        n_model,
    }
}

/// How much a headline matters, for the News screen's "Important" filter (0.23): high for news
/// the reader rates material to a company (3 of 3) or that moves three or more markets at once
/// (a rate decision, a war, a budget); medium for any company reading of 2 or any market move;
/// low otherwise. Uncalibrated, like the readings it sorts.
fn importance(materiality: Option<u8>, n_markets: usize) -> &'static str {
    match (materiality.unwrap_or(0), n_markets) {
        (3.., _) | (_, 3..) => "high",
        (2, _) | (_, 1..) => "medium",
        _ => "low",
    }
}

async fn desk(State(state): State<AppState>) -> Json<serde_json::Value> {
    let DeskRead {
        sources,
        stories,
        readings,
        leans,
        built,
        n_model,
    } = desk_read(&state).await;
    // Which NIFTY 50 companies each headline names, and how it reads for each (0.23), with the
    // company's lean today from the Today list. The company reader never waits on the model.
    let named: Vec<Vec<&str>> = stories
        .iter()
        .map(|s| gm_integrations::universe::companies_named(&s.title))
        .collect();
    let about: Vec<gm_integrations::news::Story> = stories
        .iter()
        .zip(&named)
        .filter(|(_, n)| !n.is_empty())
        .map(|(s, _)| s.clone())
        .collect();
    let mut company_reads = read_stories(&state, &about).await.into_iter();
    let today_lean = |symbol: &str| {
        state
            .today
            .lock()
            .expect("today lock")
            .get(symbol)
            .map(|(_, v)| {
                serde_json::json!({
                    "action": v["lean"]["action"],
                    "proven": v["lean"]["proven"],
                    "exit": v["lean"]["exit"],
                })
            })
    };
    let items: Vec<_> = stories
        .iter()
        .zip(&readings)
        .zip(&named)
        .map(|((story, (reading, _)), symbols)| {
            let read = (!symbols.is_empty()).then(|| company_reads.next()).flatten();
            let companies: Vec<_> = symbols
                .iter()
                .map(|symbol| {
                    let name = gm_integrations::universe::NIFTY50
                        .iter()
                        .find(|(s, _)| s == symbol)
                        .and_then(|(_, n)| n.split('|').next());
                    serde_json::json!({
                        "symbol": symbol,
                        "name": name,
                        "direction": read.as_ref().map(|r| r.direction),
                        "materiality": read.as_ref().map(|r| r.materiality),
                        "kind": read.as_ref().map(|r| r.kind.as_str()),
                        "reason": read.as_ref().map(|r| r.reason.as_str()),
                        "reader": read.as_ref().map(|r| r.reader.as_str()),
                        "lean": today_lean(symbol),
                    })
                })
                .collect();
            serde_json::json!({
                "title": story.title,
                "url": story.url,
                "publisher": story.publisher,
                "source": story.source,
                "seen_at": story.seen_at,
                "theme": reading.theme,
                "impacts": reading.impacts,
                "companies": companies,
                "importance": importance(read.as_ref().map(|r| r.materiality), reading.impacts.len()),
            })
        })
        .collect();
    Json(serde_json::json!({
        "sources": sources,
        "stories": items,
        "leans": leans,
        "reader": match &state.llm {
            Some(llm) if n_model == stories.len() => llm.model().to_string(),
            Some(llm) if n_model > 0 => format!(
                "{} ({n_model} of {} headlines so far; the rest by the built-in reader)",
                llm.model(),
                stories.len()
            ),
            Some(llm) => match llm.trouble() {
                Some(why) => format!("built-in ({} {why})", llm.model()),
                None => "built-in".to_string(),
            },
            None => "built-in".to_string(),
        },
        // The build's own time, which only moves forward (it was the newest story's, which
        // jumped back whenever a feed dropped out).
        "as_of": built,
    }))
}

async fn news(
    State(state): State<AppState>,
    Query(query): Query<QuoteQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    use gm_domain::analysis::news::{ImpactInput, impact};
    let chart = state
        .yahoo
        .chart(&query.symbol, "1y")
        .await
        .map_err(ApiError::provider)?;
    let meta = &chart.meta;
    let name = meta.name.clone().unwrap_or_else(|| meta.symbol.clone());
    let (phrase, stories, sources) = gather_news(&state, &name).await?;
    let readings = read_stories(&state, &stories).await;

    // Reaction: 5-minute bars of the instrument and its home index over the last 5 sessions.
    let bench_symbol = markets::default_benchmark(
        &meta.symbol,
        meta.instrument_type.as_deref(),
        meta.currency.as_deref(),
    )
    .map(|(s, _)| s.to_string())
    .filter(|s| *s != meta.symbol);
    let intraday = state.yahoo.intraday(&meta.symbol, "5d").await.ok();
    let (bench_daily, bench_intraday) = match &bench_symbol {
        Some(b) => (
            state.yahoo.chart(b, "1y").await.ok(),
            state.yahoo.intraday(b, "5d").await.ok(),
        ),
        None => (None, None),
    };
    let daily: Vec<_> = chart
        .bars
        .iter()
        .map(|b| (b.date, b.adjusted_close()))
        .collect();
    let ppy = match (daily.first(), daily.last()) {
        (Some(a), Some(b)) if b.0 > a.0 => {
            (daily.len() - 1) as f64 / ((b.0 - a.0).num_days() as f64 / 365.25)
        }
        _ => 252.0,
    };
    let exposure = bench_symbol
        .as_deref()
        .zip(bench_daily.as_ref())
        .and_then(|(symbol, bd)| {
            let bench: Vec<_> = bd
                .bars
                .iter()
                .map(|b| (b.date, b.adjusted_close()))
                .collect();
            gm_domain::analysis::risk::exposure(symbol, &daily, &bench, ppy)
        });
    let returns: Vec<f64> = daily.windows(2).map(|w| (w[1].1 / w[0].1).ln()).collect();
    let sigma_daily = match &exposure {
        Some(e) => e.idiosyncratic_vol_annual / ppy.sqrt(),
        None => gm_domain::analysis::numeric::variance(&returns).sqrt(),
    };
    let points = |d: &gm_integrations::yahoo::IntradayData| -> Vec<(i64, f64)> {
        d.points.iter().map(|p| (p.t, p.close)).collect()
    };
    let instrument_points = intraday.as_deref().map(points).unwrap_or_default();
    let market_points = bench_intraday.as_deref().map(points);
    let session_seconds = intraday
        .as_deref()
        .and_then(|d| Some((d.session_end? - d.session_start?) as f64))
        .filter(|s| *s > 0.0)
        .unwrap_or(86_400.0);
    let input = ImpactInput {
        instrument: &instrument_points,
        market: market_points.as_deref().filter(|_| exposure.is_some()),
        beta: exposure.as_ref().map_or(0.0, |e| e.beta),
        sigma_daily,
        bar_seconds: if intraday.as_deref().is_some_and(|d| d.interval == "1m") {
            60
        } else {
            300
        },
        session_seconds,
    };
    let (vote, _) = vote_on(&state, &stories, &readings);
    let articles: Vec<_> = stories
        .into_iter()
        .zip(readings)
        .map(|(story, reading)| {
            let reaction = impact(&input, story.seen_at.timestamp());
            serde_json::json!({ "article": story, "reading": reading, "impact": reaction })
        })
        .collect();
    Ok(Json(serde_json::json!({
        "symbol": meta.symbol,
        "query": phrase,
        "articles": articles,
        "sources": sources,
        "vote": vote,
        "reader": state.llm.as_ref().map_or("built-in", |l| l.model()),
        "benchmark": exposure.as_ref().map(|e| e.symbol.clone()),
        "beta": exposure.as_ref().map(|e| e.beta),
        "fetched_at": chrono::Utc::now(),
    })))
}

/// Literature trading rules tested walk-forward on this history, and the advice they support.
/// Also returns whether the history trades every day (crypto), for review dates.
fn trading_signals(chart: &ChartData) -> Option<(gm_domain::analysis::signals::Signals, bool)> {
    use gm_domain::analysis::signals::{SignalInput, evaluate};
    let dates: Vec<_> = chart.bars.iter().map(|b| b.date).collect();
    let closes: Vec<f64> = chart.bars.iter().map(|b| b.adjusted_close()).collect();
    let volume: Vec<f64> = chart.bars.iter().map(|b| b.volume as f64).collect();
    // Indices and FX report no (or patchy) volume; volume rules need it on nearly every day.
    let has_volume = volume.iter().filter(|v| **v > 0.0).count() * 10 >= volume.len() * 9;
    // Crypto trades every day; the review date then counts calendar days.
    let every_day = dates.iter().any(|d| {
        matches!(
            chrono::Datelike::weekday(d),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        )
    });
    let signals = evaluate(&SignalInput {
        dates: &dates,
        close: &closes,
        volume: has_volume.then_some(volume.as_slice()),
        cost: asset_of(&chart.meta).1.rate,
    })?;
    Some((signals, every_day))
}

/// Intraday bars for the live chart: `1d` (1-minute) or `5d` (5-minute). Display-only.
async fn intraday(
    State(state): State<AppState>,
    Query(query): Query<BarsQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let chart = state
        .yahoo
        .intraday(&query.symbol, query.range.as_deref().unwrap_or("1d"))
        .await
        .map_err(ApiError::provider)?;
    Ok(Json(serde_json::json!({ "chart": &*chart })))
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        service: SERVICE_NAME,
    })
}

/// Is it working? When each source last delivered, in plain words, for the app's Settings.
async fn health_detail(State(state): State<AppState>) -> Json<serde_json::Value> {
    let when = |t: std::time::SystemTime| chrono::DateTime::<chrono::Utc>::from(t);
    let mut rows = Vec::new();
    let mut row = |name: &str, last_ok: Option<chrono::DateTime<chrono::Utc>>, detail: String| {
        rows.push(serde_json::json!({ "name": name, "last_ok": last_ok, "detail": detail }));
    };
    row(
        "Live prices (Yahoo's stream)",
        state.stream.newest(),
        "The newest trade received for any instrument someone is watching.".into(),
    );
    let (newest, oldest, n) = {
        let cache = state.today.lock().expect("today lock");
        let times = cache.values().map(|(t, _)| *t).collect::<Vec<_>>();
        (
            times.iter().max().copied(),
            times.iter().min().copied(),
            times.len(),
        )
    };
    row(
        "Daily prices and analysis (Today list)",
        newest.map(when),
        match oldest {
            Some(o) => format!(
                "{n} instruments analysed; the oldest analysis is from {} UTC. They are redone every 30 minutes.",
                when(o).format("%d %b %H:%M")
            ),
            None => "Not analysed yet since the server started.".into(),
        },
    );
    let brief = state.brief.lock().expect("brief lock").clone();
    row(
        "Brief",
        brief.as_ref().map(|(t, _)| when(*t)),
        match brief.as_ref().map(|(_, b)| b) {
            Some(b) if b["writer"] == "template" => format!(
                "Rebuilt every 2 minutes; lead in the app's own words ({}).",
                b["note"]
                    .as_str()
                    .unwrap_or("the model hasn't worded one since it last failed")
            ),
            Some(b) => format!(
                "Rebuilt every 2 minutes; lead worded by {}.",
                b["writer"].as_str().unwrap_or("the model")
            ),
            None => "Not written yet.".into(),
        },
    );
    let (last_day, listings) = {
        let x = state.exchange.read().expect("exchange lock");
        (x.0.days.last().copied(), x.0.series.len())
    };
    row(
        "NSE daily files",
        last_day
            .and_then(|d| d.and_hms_opt(12, 0, 0))
            .map(|d| d.and_utc()),
        format!("{listings} listings; the last day read is the date shown."),
    );
    let recorded = state
        .data_dir
        .as_ref()
        .and_then(|d| std::fs::metadata(d.join("news.jsonl")).ok());
    row(
        "News recorder",
        recorded.as_ref().and_then(|m| m.modified().ok()).map(when),
        match &recorded {
            Some(m) => format!("{:.1} MB of headlines kept.", m.len() as f64 / 1e6),
            None => "Not recording (no data volume).".into(),
        },
    );
    row(
        "News reader (Gemini)",
        state.llm.as_ref().and_then(|l| l.last_ok()),
        match &state.llm {
            Some(l) => {
                let (i, n) = l.key_in_use();
                let trouble = l
                    .trouble()
                    .map_or("reading normally".into(), |t| format!("last problem: {t}"));
                format!("{}, key {i} of {n} in use; {trouble}.", l.model())
            }
            None => "No model configured; the built-in reader is used.".into(),
        },
    );
    Json(serde_json::json!({ "checked_at": chrono::Utc::now(), "sources": rows }))
}

async fn version() -> Json<VersionResponse> {
    Json(VersionResponse {
        service: SERVICE_NAME,
        version: env!("CARGO_PKG_VERSION"),
        model_version: DECISION_MODEL_VERSION,
    })
}

async fn ready(State(state): State<AppState>) -> (StatusCode, Json<ReadyResponse>) {
    match state.store.as_ref() {
        Some(store) => match store.ping().await {
            Ok(()) => (
                StatusCode::OK,
                Json(ReadyResponse {
                    status: "ready",
                    service: SERVICE_NAME,
                    version: env!("CARGO_PKG_VERSION"),
                    persistence: PersistenceStatus {
                        configured: true,
                        connected: true,
                        migrations: "applied",
                    },
                }),
            ),
            Err(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ReadyResponse {
                    status: "not_ready",
                    service: SERVICE_NAME,
                    version: env!("CARGO_PKG_VERSION"),
                    persistence: PersistenceStatus {
                        configured: true,
                        connected: false,
                        migrations: "unknown",
                    },
                }),
            ),
        },
        None => (
            StatusCode::OK,
            Json(ReadyResponse {
                status: "ready",
                service: SERVICE_NAME,
                version: env!("CARGO_PKG_VERSION"),
                persistence: PersistenceStatus {
                    configured: false,
                    connected: false,
                    migrations: "not_configured",
                },
            }),
        ),
    }
}

async fn events() -> Json<Vec<EventReviewSummary>> {
    Json(
        event_review_fixtures()
            .into_iter()
            .map(|review| review.summary)
            .collect(),
    )
}

async fn event_detail(Path(event_id): Path<String>) -> Result<Json<EventReviewDetail>, ApiError> {
    event_review_fixtures()
        .into_iter()
        .find(|review| review.summary.event_id == event_id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("event not found: {event_id}")))
}

async fn rules(State(state): State<AppState>) -> Json<Vec<gm_domain::RuleDefinition>> {
    Json(state.registry.rules().to_vec())
}

async fn score(
    State(state): State<AppState>,
    Json(event): Json<NormalizedEvent>,
) -> Json<gm_domain::scoring::ScoreOutput> {
    Json(score_event(&event, &state.registry))
}

/// Retired 2026-11-26 (#65): about 40 hand-picked, uncalibrated constants turned events into
/// BUY/SELL calls. Advice now comes only from rules that pass walk-forward validation
/// (`/api/v1/analyze` → `advice`).
async fn decide_retired() -> ApiError {
    ApiError {
        status: StatusCode::GONE,
        message: "/decide was retired: its calls came from uncalibrated constants. Use /api/v1/analyze?symbol=… and read `advice`, which comes only from rules validated on that instrument.".to_string(),
    }
}

async fn features(Json(request): Json<FeatureRequest>) -> Json<gm_domain::FeatureVector> {
    Json(compute_features(
        &request.symbol,
        request.as_of,
        &request.bars,
    ))
}

async fn predict_gbm(Json(request): Json<PredictionRequest>) -> Json<gm_domain::PredictionRecord> {
    Json(gbm_flow_prediction(
        &request.symbol,
        request.as_of,
        &request.bars,
        request.horizon,
        request.fii_flow_norm,
    ))
}

async fn macro_context(Json(request): Json<MacroContextRequest>) -> Json<MacroContext> {
    Json(build_macro_context(&request.sector, request.inputs))
}

async fn payment_state(
    State(state): State<AppState>,
) -> Result<Json<PaymentStateResponse>, ApiError> {
    let recent_events = match state.store.as_ref() {
        Some(store) => store
            .recent_payment_events(10)
            .await
            .map_err(ApiError::persistence)?
            .into_iter()
            .map(payment_event_response)
            .collect(),
        None => Vec::new(),
    };

    Ok(Json(PaymentStateResponse {
        provider: state.payment_provider.status().await,
        mode: "TEST_MODE",
        live_billing_enabled: false,
        checkout_verification: "HMAC_SHA256_ORDER_ID_PAYMENT_ID",
        webhook_verification: "HMAC_SHA256_RAW_BODY",
        recent_events,
    }))
}

async fn create_payment_order(
    State(state): State<AppState>,
    Json(request): Json<PaymentOrderRequest>,
) -> Result<Json<CheckoutSession>, ApiError> {
    let checkout = state
        .payment_provider
        .create_checkout(CheckoutRequest {
            account_id: request.account_id,
            amount_paise: request.amount_paise,
            currency: request.currency,
            description: request.description,
            success_url: request.success_url,
            receipt: None,
            notes: std::collections::BTreeMap::from([(
                "release".to_string(),
                "v0.1.0-mv".to_string(),
            )]),
        })
        .await
        .map_err(ApiError::provider)?;

    if let Some(store) = state.store.as_ref() {
        let amount_paise = i64::try_from(checkout.amount_paise)
            .map_err(|_| ApiError::bad_request("amount is too large"))?;
        store
            .save_payment_order(&PaymentOrderRecord {
                provider_order_id: checkout.order_id.clone(),
                provider: checkout.provider.clone(),
                account_id: checkout.account_id.clone(),
                receipt: checkout.receipt.clone(),
                amount_paise,
                currency: checkout.currency.clone(),
                status: checkout.status.clone(),
                test_mode: true,
            })
            .await
            .map_err(ApiError::persistence)?;
    }

    Ok(Json(checkout))
}

async fn verify_payment(
    State(state): State<AppState>,
    Json(request): Json<PaymentVerifyRequest>,
) -> Result<Json<CheckoutVerification>, ApiError> {
    let verification = state
        .payment_provider
        .verify_checkout(CheckoutVerificationRequest {
            order_id: request.order_id,
            payment_id: request.payment_id,
            signature: request.signature,
        })
        .await
        .map_err(ApiError::provider)?;

    let payload_json = serde_json::json!({
        "source": "checkout_return",
        "order_id": verification.order_id,
        "payment_id": verification.payment_id,
        "verified": verification.verified,
    });
    let event = payment_event_record(
        &verification.provider,
        "checkout.verified",
        Some(verification.order_id.clone()),
        Some(verification.payment_id.clone()),
        verification.verified,
        payload_json,
    );
    if let Some(store) = state.store.as_ref() {
        store
            .save_payment_event(&event)
            .await
            .map_err(ApiError::persistence)?;
    }

    Ok(Json(verification))
}

async fn razorpay_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<Json<PaymentWebhookResponse>, ApiError> {
    let signature = headers
        .get(RAZORPAY_SIGNATURE_HEADER)
        .ok_or_else(|| ApiError::bad_request("missing x-razorpay-signature header"))?
        .to_str()
        .map_err(|_| ApiError::bad_request("invalid x-razorpay-signature header"))?
        .to_string();
    let raw_body = String::from_utf8(body.to_vec())
        .map_err(|_| ApiError::bad_request("webhook body must be utf-8 json"))?;
    let payload_json: serde_json::Value = serde_json::from_str(&raw_body)
        .map_err(|error| ApiError::bad_request(format!("invalid webhook json: {error}")))?;
    let verification = state
        .payment_provider
        .verify_webhook(WebhookPayload {
            raw_body,
            signature,
        })
        .await
        .map_err(ApiError::provider)?;
    let event = payment_event_record(
        &verification.provider,
        &verification.event,
        verification.order_id.clone(),
        verification.payment_id.clone(),
        verification.verified,
        payload_json,
    );

    if let Some(store) = state.store.as_ref() {
        store
            .save_payment_event(&event)
            .await
            .map_err(ApiError::persistence)?;
    }

    Ok(Json(PaymentWebhookResponse {
        verification,
        event: payment_event_response(event),
    }))
}

fn payment_event_record(
    provider: &str,
    event_type: &str,
    provider_order_id: Option<String>,
    provider_payment_id: Option<String>,
    verified: bool,
    payload_json: serde_json::Value,
) -> PaymentEventRecord {
    let seed = format!(
        "{provider}:{event_type}:{}:{}",
        provider_order_id.as_deref().unwrap_or("no-order"),
        provider_payment_id.as_deref().unwrap_or("no-payment")
    );
    PaymentEventRecord {
        event_id: Uuid::new_v5(&Uuid::NAMESPACE_URL, seed.as_bytes()).to_string(),
        provider: provider.to_string(),
        event_type: event_type.to_string(),
        provider_order_id,
        provider_payment_id,
        verified,
        payload_json,
        received_at: chrono::Utc::now(),
    }
}

fn payment_event_response(event: PaymentEventRecord) -> PaymentEventResponse {
    PaymentEventResponse {
        event_id: event.event_id,
        provider: event.provider,
        event_type: event.event_type,
        provider_order_id: event.provider_order_id,
        provider_payment_id: event.provider_payment_id,
        verified: event.verified,
        received_at: event.received_at,
    }
}

fn event_review_fixtures() -> Vec<EventReviewDetail> {
    vec![
        build_event_review(EventReviewSeed {
            event_id: "norm-smoke-earnings",
            version: 1,
            causal_parent_id: Some("raw-smoke-earnings"),
            event_type: Some("EARNINGS"),
            headline: "Quarterly earnings beat estimates",
            body: "Profit rose and revenue grew higher than expected.",
            occurred_at: "2026-07-06T09:15:00Z",
            symbol: Some("RELIANCE"),
            sector: Some("Oil & Gas"),
            source: Some("NSE"),
            region: Some("IN"),
            impact_level: Some("HIGH"),
            impact_category: Some("EARNINGS"),
            provider: "NSE",
            source_id: "raw-smoke-earnings",
            url: Some("https://www.nseindia.com/"),
            severity: "High",
            confidence: 0.91,
            reliability_tier: "primary",
            reliability_score: 0.90,
            reliability_rationale: "Exchange filing fixture with direct company symbol mapping.",
            mappings: vec![
                entity_mapping(
                    "company:reliance",
                    EntityType::Company,
                    "Reliance Industries",
                    0.95,
                ),
                entity_mapping(
                    "instrument:reliance-nse",
                    EntityType::Instrument,
                    "Reliance NSE equity",
                    0.93,
                ),
                entity_mapping("sector:energy", EntityType::Sector, "Energy", 0.86),
            ],
        }),
        build_event_review(EventReviewSeed {
            event_id: "norm-policy-liquidity",
            version: 1,
            causal_parent_id: Some("raw-rbi-liquidity"),
            event_type: Some("POLICY_CHANGE"),
            headline: "Central bank policy statement updates liquidity stance",
            body: "Rate decision commentary changes liquidity stance and bank funding expectations.",
            occurred_at: "2026-07-06T10:00:00Z",
            symbol: Some("BANKNIFTY"),
            sector: Some("Banking"),
            source: Some("RBI"),
            region: Some("IN"),
            impact_level: Some("REVIEW"),
            impact_category: Some("MACRO_POLICY"),
            provider: "RBI",
            source_id: "raw-rbi-liquidity",
            url: Some("https://www.rbi.org.in/"),
            severity: "Review",
            confidence: 0.82,
            reliability_tier: "primary",
            reliability_score: 0.88,
            reliability_rationale: "Policy-body fixture with direct macro-policy source.",
            mappings: vec![
                entity_mapping(
                    "policy:rbi",
                    EntityType::PolicyBody,
                    "Reserve Bank of India",
                    0.92,
                ),
                entity_mapping("country:in", EntityType::Country, "India", 0.88),
                entity_mapping("index:nifty50", EntityType::Index, "NIFTY 50", 0.65),
            ],
        }),
        build_event_review(EventReviewSeed {
            event_id: "norm-medical-classification",
            version: 1,
            causal_parent_id: Some("raw-who-icd11"),
            event_type: Some("MEDICAL_CLASSIFICATION"),
            headline: "Therapy classification update affects reimbursement basket",
            body: "ICD-11 medical classification and reimbursement code update affects healthcare exposure.",
            occurred_at: "2026-07-06T11:30:00Z",
            symbol: Some("PHARMA"),
            sector: Some("Healthcare"),
            source: Some("WHO"),
            region: Some("GLOBAL"),
            impact_level: Some("WATCH"),
            impact_category: Some("HEALTH_CLASSIFICATION"),
            provider: "WHO",
            source_id: "raw-who-icd11",
            url: Some("https://icd.who.int/"),
            severity: "Watch",
            confidence: 0.78,
            reliability_tier: "reference",
            reliability_score: 0.80,
            reliability_rationale: "Reference taxonomy fixture used for market categorization only.",
            mappings: vec![
                entity_mapping(
                    "classification:icd11-respiratory",
                    EntityType::DiseaseClassification,
                    "ICD-11 respiratory classification",
                    0.84,
                ),
                entity_mapping("sector:healthcare", EntityType::Sector, "Healthcare", 0.76),
            ],
        }),
        build_event_review(EventReviewSeed {
            event_id: "norm-company-structure",
            version: 1,
            causal_parent_id: Some("raw-company-restructure"),
            event_type: Some("COMPANY_STRUCTURE"),
            headline: "Company board approves structure and reporting change",
            body: "Subsidiary restructuring updates ownership structure and segment reporting.",
            occurred_at: "2026-07-06T12:45:00Z",
            symbol: Some("RELIANCE"),
            sector: Some("Oil & Gas"),
            source: Some("BSE"),
            region: Some("IN"),
            impact_level: Some("REVIEW"),
            impact_category: Some("COMPANY_STRUCTURE"),
            provider: "BSE",
            source_id: "raw-company-restructure",
            url: Some("https://www.bseindia.com/"),
            severity: "Review",
            confidence: 0.74,
            reliability_tier: "primary",
            reliability_score: 0.84,
            reliability_rationale: "Company disclosure fixture with known issuer and sector path.",
            mappings: vec![
                entity_mapping(
                    "company:reliance",
                    EntityType::Company,
                    "Reliance Industries",
                    0.91,
                ),
                entity_mapping("sector:energy", EntityType::Sector, "Energy", 0.80),
            ],
        }),
        build_event_review(EventReviewSeed {
            event_id: "norm-conflict-shipping",
            version: 1,
            causal_parent_id: Some("raw-acled-shipping"),
            event_type: Some("CONFLICT"),
            headline: "Shipping lane conflict raises crude supply risk",
            body: "Geopolitical tension and shipping lane risk affect Brent crude movement.",
            occurred_at: "2026-07-06T13:20:00Z",
            symbol: Some("BRENT"),
            sector: Some("Energy"),
            source: Some("ACLED"),
            region: Some("GLOBAL"),
            impact_level: Some("HIGH"),
            impact_category: Some("CONFLICT_MARKET"),
            provider: "ACLED",
            source_id: "raw-acled-shipping",
            url: Some("https://acleddata.com/"),
            severity: "High",
            confidence: 0.72,
            reliability_tier: "corroborated",
            reliability_score: 0.72,
            reliability_rationale: "Conflict fixture linked to commodity and sector exposure.",
            mappings: vec![
                entity_mapping(
                    "actor:red-sea-shipping-risk",
                    EntityType::ConflictActor,
                    "Red Sea shipping risk",
                    0.78,
                ),
                entity_mapping(
                    "commodity:brent",
                    EntityType::Commodity,
                    "Brent crude oil",
                    0.86,
                ),
                entity_mapping("sector:energy", EntityType::Sector, "Energy", 0.74),
            ],
        }),
    ]
}

struct EventReviewSeed {
    event_id: &'static str,
    version: i32,
    causal_parent_id: Option<&'static str>,
    event_type: Option<&'static str>,
    headline: &'static str,
    body: &'static str,
    occurred_at: &'static str,
    symbol: Option<&'static str>,
    sector: Option<&'static str>,
    source: Option<&'static str>,
    region: Option<&'static str>,
    impact_level: Option<&'static str>,
    impact_category: Option<&'static str>,
    provider: &'static str,
    source_id: &'static str,
    url: Option<&'static str>,
    severity: &'static str,
    confidence: f64,
    reliability_tier: &'static str,
    reliability_score: f64,
    reliability_rationale: &'static str,
    mappings: Vec<EntityMapping>,
}

fn build_event_review(seed: EventReviewSeed) -> EventReviewDetail {
    let event = NormalizedEvent {
        event_id: seed.event_id.to_string(),
        version: seed.version,
        causal_parent_id: seed.causal_parent_id.map(str::to_string),
        event_type: seed.event_type.map(str::to_string),
        headline: seed.headline.to_string(),
        body: seed.body.to_string(),
        occurred_at: parse_timestamp(seed.occurred_at),
        symbol: seed.symbol.map(str::to_string),
        sector: seed.sector.map(str::to_string),
        source: seed.source.map(str::to_string),
        region: seed.region.map(str::to_string),
        impact_level: seed.impact_level.map(str::to_string),
        impact_category: seed.impact_category.map(str::to_string),
    };
    let source_reliability = SourceReliability {
        tier: seed.reliability_tier.to_string(),
        score: seed.reliability_score,
        rationale: seed.reliability_rationale.to_string(),
    };
    let entity_mapping_status = if seed
        .mappings
        .iter()
        .all(|mapping| mapping.confidence >= 0.75)
    {
        "resolved"
    } else {
        "review"
    };
    let summary = EventReviewSummary {
        event_id: event.event_id.clone(),
        version: event.version,
        headline: event.headline.clone(),
        occurred_at: event.occurred_at,
        source: event.source.clone(),
        region: event.region.clone(),
        sector: event.sector.clone(),
        symbol: event.symbol.clone(),
        event_class: classify(&event),
        confidence: seed.confidence,
        severity: seed.severity.to_string(),
        entity_mapping_status: entity_mapping_status.to_string(),
        source_reliability: source_reliability.clone(),
    };
    let normalized_facts = NormalizedFacts {
        event_type: event.event_type.clone(),
        symbol: event.symbol.clone(),
        sector: event.sector.clone(),
        region: event.region.clone(),
        impact_level: event.impact_level.clone(),
        impact_category: event.impact_category.clone(),
    };
    let raw_source = RawSourceMetadata {
        provider: seed.provider.to_string(),
        source_id: seed.source_id.to_string(),
        url: seed.url.map(str::to_string),
        received_at: event.occurred_at,
        language: "en".to_string(),
        raw_headline: seed.headline.to_string(),
    };

    EventReviewDetail {
        summary,
        event,
        raw_source,
        normalized_facts,
        entity_mappings: seed.mappings,
        source_reliability,
    }
}

fn entity_mapping(
    entity_id: &str,
    entity_type: EntityType,
    label: &str,
    confidence: f64,
) -> EntityMapping {
    EntityMapping {
        entity_id: entity_id.to_string(),
        entity_type,
        label: label.to_string(),
        confidence,
    }
}

fn parse_timestamp(value: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(value)
        .expect("valid fixture timestamp")
        .with_timezone(&chrono::Utc)
}

async fn openapi() -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Market Intelligence Core API",
            "version": env!("CARGO_PKG_VERSION"),
            "summary": "Deterministic market event scoring and decision service"
        },
        "paths": {
            "/health": {
                "get": {
                    "summary": "Liveness probe",
                    "responses": {
                        "200": { "description": "API process is alive" }
                    }
                }
            },
            "/ready": {
                "get": {
                    "summary": "Readiness probe including optional persistence",
                    "responses": {
                        "200": { "description": "API is ready" },
                        "503": { "description": "Configured persistence is unavailable" }
                    }
                }
            },
            "/version": {
                "get": {
                    "summary": "Service and model version",
                    "responses": {
                        "200": { "description": "Version metadata" }
                    }
                }
            },
            "/api/v1/instruments/search": {
                "get": {
                    "summary": "Search listings on any exchange, India first, with BSE twins and typed tickers resolved",
                    "parameters": [
                        { "name": "q", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "country", "in": "query", "required": false, "description": "India, USA, UK, Japan, Global (crypto/FX), … or all", "schema": { "type": "string" } },
                        { "name": "exchange", "in": "query", "required": false, "description": "NSE, BSE, NASDAQ, NYSE, London, … or all", "schema": { "type": "string" } }
                    ],
                    "responses": {
                        "200": { "description": "`results` (filtered, India first) and `markets` (country, exchange, count before filtering)" },
                        "400": { "description": "Query empty or longer than 64 characters" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/bars": {
                "get": {
                    "summary": "Adjusted daily bars, corporate actions and a data-quality report",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "range", "in": "query", "required": false, "schema": { "type": "string", "enum": ["5d", "1mo", "3mo", "6mo", "1y", "2y", "5y", "10y", "max"], "default": "1y" } }
                    ],
                    "responses": {
                        "200": { "description": "Chart data with provenance and quality report" },
                        "400": { "description": "Invalid symbol or range" },
                        "404": { "description": "Unknown symbol" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/quote": {
                "get": {
                    "summary": "Delayed last price and instrument metadata",
                    "parameters": [{ "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "Delayed quote" },
                        "400": { "description": "Invalid symbol" },
                        "404": { "description": "Unknown symbol" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/fundamentals": {
                "get": {
                    "summary": "Annual and quarterly statements (revenue, profit, assets, debt, cash flow) with source and fetch time",
                    "parameters": [{ "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "Statements by period, oldest first; empty for instruments without them" },
                        "400": { "description": "Invalid symbol" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/intraday": {
                "get": {
                    "summary": "Intraday bars for the live chart (1d = 1-minute, 5d = 5-minute); display only",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "range", "in": "query", "required": false, "schema": { "type": "string", "enum": ["1d", "5d"], "default": "1d" } }
                    ],
                    "responses": {
                        "200": { "description": "Intraday points, previous close and session window, with provenance" },
                        "400": { "description": "Invalid symbol or range" },
                        "404": { "description": "Unknown symbol" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/desk": {
                "get": {
                    "summary": "Market news desk: publisher feeds (ET, Mint, Business Standard, BusinessLine, CNBC, Bloomberg) and Google News topic searches, each headline read for its usual effect on gold, the rupee, banks, IT, oil marketers and US shares, with an uncalibrated lean per asset",
                    "responses": {
                        "200": { "description": "Sources with status, stories (newest first, last 36 h) with theme and impacts, leans per asset" }
                    }
                }
            },
            "/api/v1/daytrade": {
                "get": {
                    "summary": "Day trade today (0.24): shares that opened 2% or more lower, bought at 09:20 with a 1% stop and sold by 15:20; their live results, the study behind the rule and the record kept since",
                    "responses": { "200": { "description": "status, picks (order and progress), rule, study.at_0920, record" } }
                }
            },
            "/api/v1/plan": {
                "get": {
                    "summary": "Time-bound planner: how to hold an amount for a number of days within a loss limit, simulated with real costs",
                    "parameters": [
                        { "name": "amount", "in": "query", "required": true, "schema": { "type": "number", "minimum": 1000 } },
                        { "name": "days", "in": "query", "required": true, "schema": { "type": "integer", "minimum": 1, "maximum": 750 } },
                        { "name": "max_loss", "in": "query", "required": false, "description": "₹; default 5% of the amount", "schema": { "type": "number" } },
                        { "name": "picks", "in": "query", "required": false, "description": "Your NSE symbols, comma-separated", "schema": { "type": "string" } },
                        { "name": "pools", "in": "query", "required": false, "description": "Kinds of choice (0.23): cash, etfs, momentum, five_star, buy_now, picks", "schema": { "type": "string" } },
                        { "name": "weights", "in": "query", "required": false, "description": "Your weights for your picks (0.23), e.g. RELIANCE:40,ITC:60", "schema": { "type": "string" } },
                        { "name": "intraday", "in": "query", "required": false, "description": "A day trade (0.23): open to close on past sessions", "schema": { "type": "boolean" } },
                        { "name": "goal", "in": "query", "required": false, "description": "₹ profit wanted after costs: the pick is then the choice most likely to reach it", "schema": { "type": "number" } }
                    ],
                    "responses": { "200": { "description": "plan {amount, days, max_loss, options [{name, bought, cash_left, costs, median, low, high, worst_5_avg, profit_chance, percentiles, within_limit, goal_chance}], pick, why}, history_days, method" } }
                }
            },
            "/api/v1/goal": {
                "get": {
                    "summary": "Profit goal odds per holding period from the instrument's own past stretches: ends at or above, touched on the way, goal before the loss limit, realistic goals",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "amount", "in": "query", "required": false, "schema": { "type": "number", "default": 10000 } },
                        { "name": "goal", "in": "query", "required": false, "description": "₹ after costs; 0 for the realistic goals only", "schema": { "type": "number", "default": 0 } },
                        { "name": "max_loss", "in": "query", "required": false, "description": "₹; default 5% of the amount", "schema": { "type": "number" } }
                    ],
                    "responses": { "200": { "description": "symbol, amount, goal, max_loss, model, rows [{horizon_days, n_stretches, ends_at_goal, touches_goal, goal_first, limit_first, neither, median_days_to_goal, realistic_touch_half, realistic_touch_two_in_three, realistic_end_half}]" } }
                }
            },
            "/api/v1/funds": {
                "get": {
                    "summary": "Mutual funds (AMFI), direct-growth, by use: parking (overnight, liquid), index (by index followed), active",
                    "parameters": [
                        { "name": "use", "in": "query", "required": false, "schema": { "type": "string", "enum": ["parking", "index", "active"], "default": "parking" } },
                        { "name": "q", "in": "query", "required": false, "schema": { "type": "string" } },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 200 } }
                    ],
                    "responses": { "200": { "description": "as_of, use, note, n, items [{code, name, category, nav, date, return_1m, return_3m, return_1y, use_for, index}]" } }
                }
            },
            "/api/v1/universe": {
                "get": {
                    "summary": "An exchange screened: NSE whole, BSE as the BSE listings of NSE's shares, elsewhere the main index's members. What to consider and what to avoid, each with its reason",
                    "parameters": [
                        { "name": "market", "in": "query", "required": false, "schema": { "type": "string", "enum": ["nse", "bse", "us", "uk", "de", "eu", "jp", "hk", "cn", "sg", "fx", "cmd"], "default": "nse" } },
                        { "name": "view", "in": "query", "required": false, "schema": { "type": "string", "enum": ["consider", "avoid", "buy_now", "momentum", "five_star", "all"], "default": "consider" } },
                        { "name": "kind", "in": "query", "required": false, "schema": { "type": "string", "enum": ["stock", "etf", "all"], "default": "all" } },
                        { "name": "q", "in": "query", "required": false, "schema": { "type": "string" }, "description": "Part of a symbol or company name." },
                        { "name": "sort", "in": "query", "required": false, "schema": { "type": "string", "enum": ["1d", "3d", "1w", "1m", "1y", "vol"] }, "description": "Highest first over the whole list, before the limit." },
                        { "name": "limit", "in": "query", "required": false, "schema": { "type": "integer", "default": 200, "maximum": 2000 } }
                    ],
                    "responses": { "200": { "description": "market, markets [{code, name, index, as_of}], suffix (added to a symbol to open it), currency, note, names {symbol: name}, as_of, days_of_history, n_listings, n_consider, n_avoid, items [{symbol, etf, n_days, median_value (rupees), vol_annual, return_1y, worst_fall_1y, last_close, verdict, reasons}]" } }
                }
            },
            "/api/v1/brief": {
                "get": {
                    "summary": "The live brief, rebuilt every 2 minutes: sell or trim, buy now, watch, what is moving now (with links), invest in, and the 1-day / 3-day / day-trading picture; a model-written lead at most every 15 minutes",
                    "description": "Facts from the Today scan and the news desk; written by a template, or worded by the configured model when every number it uses is in the facts. Cached 30 minutes.",
                    "responses": { "200": { "description": "as_of, writer (\"template\" or the model), note, sections [{title, bullets}], facts" } }
                }
            },
            "/api/v1/today": {
                "get": {
                    "summary": "Today's list: NIFTY 50, gold, silver, the rupee, US and AI names and the given watchlist, each with its call, chances and evidence (research signals, not registered advice)",
                    "parameters": [{ "name": "extra", "in": "query", "schema": { "type": "string" }, "description": "Comma-separated watchlist symbols (at most 20)" }],
                    "responses": {
                        "200": { "description": "items (one per instrument, or an error entry, each with its lean and sparkline) and a notice" },
                        "400": { "description": "An invalid symbol or more than 20 extras" }
                    }
                }
            },
            "/api/v1/calibration": {
                "get": {
                    "summary": "The news calibration run: recorded headlines and the average move 1 and 5 sessions after each kind of news",
                    "parameters": [{ "name": "reader", "in": "query", "schema": { "type": "string", "enum": ["built-in", "llm"], "default": "built-in" } }],
                    "responses": {
                        "200": { "description": "recording flag, counts, and event-study groups for company and market news" },
                        "400": { "description": "reader=llm without a configured model" }
                    }
                }
            },
            "/api/v1/calibration/import": {
                "post": {
                    "summary": "Append backfilled headlines (file=backfill) or model readings (file=model), JSONL under 2 MB per request; records already present are skipped",
                    "parameters": [{ "name": "file", "in": "query", "required": true, "schema": { "type": "string", "enum": ["backfill", "model"] } }],
                    "responses": {
                        "200": { "description": "{file, added}" },
                        "400": { "description": "Recorder off (no GM_DATA_DIR) or an unknown file" }
                    }
                }
            },
            "/api/v1/projection": {
                "get": {
                    "summary": "Forecast fans recomputed from a live price (10-year daily fit, cached until the next close)",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "price", "in": "query", "required": true, "schema": { "type": "number" } },
                        { "name": "seed", "in": "query", "description": "A number, \"random\", or omitted: a seed from the data (symbol, last close date, price)", "schema": { "type": "string" } },
                        { "name": "days", "in": "query", "description": "One fan this many trading days long (1-1250), thinned to at most 250 points; omitted: 5, 21 and 63 days", "schema": { "type": "integer", "minimum": 1, "maximum": 1250 } }
                    ],
                    "responses": {
                        "200": { "description": "symbol, price, last_close, last_date, computed_at, history_days, drift_from (a single stock's growth is its home index's) and projections as in /analyze (each with highlights: bad, typical and good futures, and chance_error)" },
                        "400": { "description": "Invalid symbol, a price far from the last close, or too little history" },
                        "404": { "description": "Unknown symbol" }
                    }
                }
            },
            "/api/v1/news": {
                "get": {
                    "summary": "Recent news naming the instrument (Google News, publisher feeds, GDELT), each headline read, and the price reaction after each story",
                    "parameters": [{ "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "Articles (newest first) with measured reaction, tone summary, provenance" },
                        "400": { "description": "Invalid symbol, or a name too short to search" },
                        "404": { "description": "Unknown symbol" },
                        "503": { "description": "Every news source unavailable" }
                    }
                }
            },
            "/api/v1/setup": {
                "get": {
                    "summary": "The partner's 5-Star Setup checklist on one instrument today, the size its stop allows, the no-edge odds and the setup's tested NSE record; never a call",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "capital", "in": "query", "required": true, "schema": { "type": "number" } },
                        { "name": "risk", "in": "query", "schema": { "type": "number", "description": "share of capital, e.g. 0.006; the book's rule when absent" } },
                        { "name": "target", "in": "query", "schema": { "type": "number", "description": "target as a multiple of the risk (default 3)" } },
                        { "name": "stop", "in": "query", "schema": { "type": "number" } }
                    ],
                    "responses": { "200": { "description": "check, market, stop, position, no_edge_win, breakeven_win, record, kelly, chance_of_10pct_fall, verdict" }, "400": { "description": "Bad capital, risk or target" } }
                }
            },
            "/api/v1/explain": {
                "post": {
                    "summary": "Plain words for one part of a screen, worded by the configured model from the facts given; every number must come from the facts, else text is null and the app keeps its own wording",
                    "responses": { "200": { "description": "{text (or null), writer, note}" }, "400": { "description": "Facts over 8,000 bytes" } }
                }
            },
            "/api/v1/health/detail": {
                "get": {
                    "summary": "Is it working? When each source last delivered (live stream, Today analysis, brief, NSE files, news recorder, Gemini), in plain words",
                    "responses": { "200": { "description": "{checked_at, sources [{name, last_ok, detail}]}" } }
                }
            },
            "/api/v1/stream": {
                "get": {
                    "summary": "Live price ticks as Server-Sent Events (Yahoo streamer)",
                    "parameters": [{ "name": "symbols", "in": "query", "required": true, "description": "Comma-separated, 1-20 symbols", "schema": { "type": "string" } }],
                    "responses": {
                        "200": { "description": "text/event-stream of `tick` events" },
                        "400": { "description": "Empty, invalid, or more than 20 symbols" }
                    }
                }
            },
            "/api/v1/analyze": {
                "get": {
                    "summary": "Full single-instrument analysis for any symbol on any exchange",
                    "parameters": [
                        { "name": "symbol", "in": "query", "required": true, "schema": { "type": "string" } },
                        { "name": "range", "in": "query", "required": false, "schema": { "type": "string", "default": "5y" } },
                        { "name": "benchmark", "in": "query", "required": false, "description": "auto (home-market index, S&P 500 for US, MSCI ACWI otherwise), none, or a symbol", "schema": { "type": "string", "default": "auto" } },
                        { "name": "seed", "in": "query", "required": false, "description": "A number, \"random\", or omitted: a seed from the data (symbol, last close date, last close)", "schema": { "type": "string" } },
                        { "name": "paths", "in": "query", "required": false, "schema": { "type": "integer", "minimum": 100, "maximum": 20000, "default": 2000 } },
                        { "name": "fd", "in": "query", "required": false, "description": "Fixed-deposit rate a year that plain.answers compares with", "schema": { "type": "number", "minimum": 0, "maximum": 0.5, "default": 0.07 } }
                    ],
                    "responses": {
                        "200": { "description": "report (distribution, predictability, volatility, projections, risk, benchmark exposure, findings), data provenance and quality, benchmark choice; lean (Buy now / Wait / Avoid with its record and what to do; news_driven and driver when today's news changed it) and spark (the last 30 closes); news_move (today's news and market moves for this instrument: stance, driver, parts, and ties to copper, crude, banks and the other news assets)" },
                        "400": { "description": "Invalid input or too little history" },
                        "404": { "description": "Unknown symbol or requested benchmark" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/api/v1/compare": {
                "get": {
                    "summary": "Compare 2-10 instruments: correlation, shrinkage covariance, PCA, cointegration, relative performance",
                    "parameters": [
                        { "name": "symbols", "in": "query", "required": true, "description": "Comma-separated, 2-10 distinct symbols on any exchange", "schema": { "type": "string" } },
                        { "name": "range", "in": "query", "required": false, "schema": { "type": "string", "default": "5y" } }
                    ],
                    "responses": {
                        "200": { "description": "comparison, instruments (provenance), notes (currency / time-zone caveats)" },
                        "400": { "description": "Wrong number of symbols, invalid input, or too few common trading days" },
                        "404": { "description": "A symbol is unknown (the message names it)" },
                        "503": { "description": "Upstream data provider unavailable" }
                    }
                }
            },
            "/rules": {
                "get": {
                    "summary": "Built-in scoring rules",
                    "responses": {
                        "200": { "description": "Rule definitions" }
                    }
                }
            },
            "/events": {
                "get": {
                    "summary": "Fixture-backed normalized event review list",
                    "responses": {
                        "200": {
                            "description": "Event review summaries",
                            "content": {
                                "application/json": {
                                    "schema": {
                                        "type": "array",
                                        "items": { "$ref": "#/components/schemas/EventReviewSummary" }
                                    }
                                }
                            }
                        }
                    }
                }
            },
            "/events/{event_id}": {
                "get": {
                    "summary": "Fixture-backed normalized event review detail",
                    "parameters": [
                        {
                            "name": "event_id",
                            "in": "path",
                            "required": true,
                            "schema": { "type": "string" }
                        }
                    ],
                    "responses": {
                        "200": { "description": "Event review detail" },
                        "404": { "description": "Event not found" }
                    }
                }
            },
            "/score": {
                "post": {
                    "summary": "Score a normalized event",
                    "requestBody": {
                        "required": true,
                        "content": {
                            "application/json": {
                                "schema": { "$ref": "#/components/schemas/NormalizedEvent" }
                            }
                        }
                    },
                    "responses": {
                        "200": { "description": "Score output" }
                    }
                }
            },
            "/decide": {
                "post": {
                    "summary": "Retired (410). Use /api/v1/analyze and its validated `advice`",
                    "deprecated": true,
                    "responses": { "410": { "description": "Gone" } }
                }
            },
            "/quant/features": {
                "post": {
                    "summary": "Compute technical features from supplied price bars",
                    "responses": {
                        "200": { "description": "Feature vector" }
                    }
                }
            },
            "/predict/gbm": {
                "post": {
                    "summary": "Compute deterministic GBM flow-adjusted prediction",
                    "responses": {
                        "200": { "description": "Prediction record" }
                    }
                }
            },
            "/macro/context": {
                "post": {
                    "summary": "Build sector-weighted macro context",
                    "responses": {
                        "200": { "description": "Macro context" }
                    }
                }
            },
            "/payments/state": {
                "get": {
                    "summary": "Return Razorpay test-mode payment state and recent verified events",
                    "responses": {
                        "200": { "description": "Payment state" }
                    }
                }
            },
            "/payments/orders": {
                "post": {
                    "summary": "Create a deterministic Razorpay-compatible test-mode order",
                    "responses": {
                        "200": { "description": "Test-mode checkout session" },
                        "400": { "description": "Invalid payment order request" }
                    }
                }
            },
            "/payments/verify": {
                "post": {
                    "summary": "Verify Razorpay checkout signature in test mode",
                    "responses": {
                        "200": { "description": "Checkout signature verified" },
                        "400": { "description": "Checkout signature mismatch" }
                    }
                }
            },
            "/payments/webhooks/razorpay": {
                "post": {
                    "summary": "Verify Razorpay webhook signature from the raw request body",
                    "responses": {
                        "200": { "description": "Webhook signature verified and event accepted" },
                        "400": { "description": "Webhook signature mismatch or invalid payload" }
                    }
                }
            }
        },
        "components": {
            "schemas": {
                "NormalizedEvent": {
                    "type": "object",
                    "required": ["event_id", "version", "headline", "body", "occurred_at"],
                    "properties": {
                        "event_id": { "type": "string" },
                        "version": { "type": "integer" },
                        "causal_parent_id": { "type": ["string", "null"] },
                        "event_type": { "type": ["string", "null"] },
                        "headline": { "type": "string" },
                        "body": { "type": "string" },
                        "occurred_at": { "type": "string", "format": "date-time" },
                        "symbol": { "type": ["string", "null"] },
                        "sector": { "type": ["string", "null"] },
                        "source": { "type": ["string", "null"] },
                        "region": { "type": ["string", "null"] },
                        "impact_level": { "type": ["string", "null"] },
                        "impact_category": { "type": ["string", "null"] }
                    }
                },
                "Decision": {
                    "type": "object",
                    "required": [
                        "decision_id",
                        "model_version",
                        "input_hash",
                        "action",
                        "total_score",
                        "confidence",
                        "expected_return",
                        "downside",
                        "explanation",
                        "execution_ready"
                    ],
                    "properties": {
                        "decision_id": { "type": "string" },
                        "model_version": { "type": "string" },
                        "input_hash": { "type": "string" },
                        "action": { "type": "string", "enum": ["BUY", "SELL", "HOLD"] },
                        "total_score": { "type": "number" },
                        "confidence": { "type": "number" },
                        "expected_return": { "type": ["number", "null"] },
                        "downside": { "type": ["number", "null"] },
                        "explanation": { "type": "object" },
                        "execution_ready": { "type": "boolean" }
                    }
                },
                "EventReviewSummary": {
                    "type": "object",
                    "required": [
                        "event_id",
                        "version",
                        "headline",
                        "occurred_at",
                        "event_class",
                        "confidence",
                        "severity",
                        "entity_mapping_status",
                        "source_reliability"
                    ],
                    "properties": {
                        "event_id": { "type": "string" },
                        "version": { "type": "integer" },
                        "headline": { "type": "string" },
                        "occurred_at": { "type": "string", "format": "date-time" },
                        "source": { "type": ["string", "null"] },
                        "region": { "type": ["string", "null"] },
                        "sector": { "type": ["string", "null"] },
                        "symbol": { "type": ["string", "null"] },
                        "event_class": { "type": "string" },
                        "confidence": { "type": "number" },
                        "severity": { "type": "string" },
                        "entity_mapping_status": { "type": "string" },
                        "source_reliability": { "type": "object" }
                    }
                },
                "EventReviewDetail": {
                    "type": "object",
                    "required": [
                        "summary",
                        "event",
                        "raw_source",
                        "normalized_facts",
                        "entity_mappings",
                        "source_reliability"
                    ],
                    "properties": {
                        "summary": { "$ref": "#/components/schemas/EventReviewSummary" },
                        "event": { "$ref": "#/components/schemas/NormalizedEvent" },
                        "raw_source": { "type": "object" },
                        "normalized_facts": { "type": "object" },
                        "entity_mappings": {
                            "type": "array",
                            "items": { "type": "object" }
                        },
                        "source_reliability": { "type": "object" }
                    }
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode},
    };
    use gm_integrations::razorpay_webhook_signature;
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;

    async fn app() -> Router {
        build_app(ApiConfig::default()).await.unwrap()
    }

    async fn json_request(
        app: Router,
        method: &str,
        uri: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload = serde_json::from_slice(&bytes).unwrap();
        (status, payload)
    }

    async fn get_json(app: Router, uri: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .method("GET")
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload = serde_json::from_slice(&bytes).unwrap();
        (status, payload)
    }

    async fn raw_request(
        app: Router,
        method: &str,
        uri: &str,
        body: String,
        signature: &str,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header(RAZORPAY_SIGNATURE_HEADER, signature)
            .body(Body::from(body))
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let payload = serde_json::from_slice(&bytes).unwrap();
        (status, payload)
    }

    fn decision_request() -> Value {
        json!({
          "event": {
            "event_id": "norm-smoke-earnings",
            "version": 1,
            "causal_parent_id": "raw-smoke-earnings",
            "event_type": "EARNINGS",
            "headline": "Quarterly earnings beat estimates",
            "body": "Profit rose and revenue grew higher than expected.",
            "occurred_at": "2026-07-06T09:15:00Z",
            "symbol": "RELIANCE",
            "sector": "Oil & Gas",
            "source": "NSE",
            "region": "IN",
            "impact_level": null,
            "impact_category": null
          },
          "facts": {
            "macro_context": {
              "sp500_futures_change": 0,
              "nasdaq_futures_change": 0,
              "brent_crude_change": 0,
              "usd_inr_change": 0,
              "fii_net_flow": 0,
              "gold_change": 0,
              "total_macro_score": 0
            },
            "entry_price": 1000,
            "exchange": "NSE",
            "features": null,
            "prediction": null,
            "kg_modifier": 0
          }
        })
    }

    #[tokio::test]
    async fn readiness_reports_optional_persistence() {
        let (status, payload) = get_json(app().await, "/ready").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["status"], "ready");
        assert_eq!(payload["persistence"]["configured"], false);
        assert_eq!(payload["persistence"]["migrations"], "not_configured");
    }

    #[tokio::test]
    async fn version_reports_service_and_model() {
        let (status, payload) = get_json(app().await, "/version").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["service"], SERVICE_NAME);
        assert_eq!(payload["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(payload["model_version"], DECISION_MODEL_VERSION);
    }

    #[tokio::test]
    async fn openapi_lists_release_paths() {
        let (status, payload) = get_json(app().await, "/openapi.json").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["openapi"], "3.1.0");
        assert!(payload["paths"].get("/ready").is_some());
        assert!(payload["paths"].get("/version").is_some());
        assert!(payload["paths"].get("/decide").is_some());
        assert!(payload["paths"].get("/events").is_some());
        assert!(payload["paths"].get("/events/{event_id}").is_some());
        assert!(payload["paths"].get("/payments/state").is_some());
        assert!(payload["paths"].get("/payments/orders").is_some());
        assert!(payload["paths"].get("/payments/verify").is_some());
        assert!(
            payload["paths"]
                .get("/payments/webhooks/razorpay")
                .is_some()
        );
    }

    #[tokio::test]
    async fn events_contract_returns_fixture_summaries() {
        let (status, payload) = get_json(app().await, "/events").await;

        assert_eq!(status, StatusCode::OK);
        assert!(payload.as_array().unwrap().len() >= 5);
        assert_eq!(payload[0]["event_id"], "norm-smoke-earnings");
        assert_eq!(payload[0]["event_class"], "EARNINGS");
        assert_eq!(payload[0]["entity_mapping_status"], "resolved");
        assert!(payload[0]["source_reliability"]["score"].as_f64().unwrap() > 0.0);
    }

    #[tokio::test]
    async fn event_detail_contract_returns_review_context() {
        let (status, payload) = get_json(app().await, "/events/norm-medical-classification").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["summary"]["event_class"], "MEDICAL_CLASSIFICATION");
        assert_eq!(payload["raw_source"]["provider"], "WHO");
        assert_eq!(
            payload["normalized_facts"]["impact_category"],
            "HEALTH_CLASSIFICATION"
        );
        assert!(payload["entity_mappings"].as_array().unwrap().len() >= 2);
        assert_eq!(
            payload["entity_mappings"][0]["entity_type"],
            "DISEASE_CLASSIFICATION"
        );
    }

    #[tokio::test]
    async fn missing_event_returns_not_found() {
        let (status, payload) = get_json(app().await, "/events/does-not-exist").await;

        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(payload["error"], "event not found: does-not-exist");
    }

    #[tokio::test]
    async fn decide_is_retired_with_a_pointer_to_validated_advice() {
        let (status, payload) =
            json_request(app().await, "POST", "/decide", decision_request()).await;
        assert_eq!(status, StatusCode::GONE);
        assert!(
            payload["error"]
                .as_str()
                .unwrap()
                .contains("/api/v1/analyze")
        );
    }

    #[tokio::test]
    async fn payment_state_reports_test_mode() {
        let (status, payload) = get_json(app().await, "/payments/state").await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["mode"], "TEST_MODE");
        assert_eq!(payload["live_billing_enabled"], false);
        assert_eq!(payload["provider"]["name"], "razorpay-test");
        assert_eq!(payload["provider"]["mode"], "TEST_MODE");
        assert_eq!(
            payload["checkout_verification"],
            "HMAC_SHA256_ORDER_ID_PAYMENT_ID"
        );
        assert_eq!(payload["webhook_verification"], "HMAC_SHA256_RAW_BODY");
    }

    #[tokio::test]
    async fn payment_order_and_checkout_signature_verify() {
        let (order_status, order) = json_request(
            app().await,
            "POST",
            "/payments/orders",
            json!({
                "account_id": "acct_release",
                "amount_paise": 49900,
                "currency": "INR",
                "description": "MV access",
                "success_url": "https://example.test/payments/success"
            }),
        )
        .await;

        assert_eq!(order_status, StatusCode::OK);
        assert_eq!(order["provider"], "razorpay-test");
        assert_eq!(order["key_id"], "rzp_test_local");
        assert!(
            order["order_id"]
                .as_str()
                .unwrap()
                .starts_with("order_test_")
        );
        assert!(
            order["test_payment_id"]
                .as_str()
                .unwrap()
                .starts_with("pay_test_")
        );

        let (verify_status, verification) = json_request(
            app().await,
            "POST",
            "/payments/verify",
            json!({
                "order_id": order["order_id"],
                "payment_id": order["test_payment_id"],
                "signature": order["test_signature"]
            }),
        )
        .await;

        assert_eq!(verify_status, StatusCode::OK);
        assert_eq!(verification["verified"], true);
        assert_eq!(verification["order_id"], order["order_id"]);
        assert_eq!(verification["payment_id"], order["test_payment_id"]);
    }

    #[tokio::test]
    async fn payment_checkout_rejects_bad_signature() {
        let (status, payload) = json_request(
            app().await,
            "POST",
            "/payments/verify",
            json!({
                "order_id": "order_test_bad",
                "payment_id": "pay_test_bad",
                "signature": "bad-signature"
            }),
        )
        .await;

        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            payload["error"]
                .as_str()
                .unwrap()
                .contains("signature mismatch")
        );
    }

    #[tokio::test]
    async fn razorpay_webhook_verifies_raw_body_signature() {
        let body = serde_json::json!({
            "event": "payment.captured",
            "payload": {
                "payment": {
                    "entity": {
                        "id": "pay_test_webhook",
                        "order_id": "order_test_webhook",
                        "amount": 49900,
                        "currency": "INR",
                        "captured": true
                    }
                }
            }
        })
        .to_string();
        let signature = razorpay_webhook_signature(&body, "local_webhook_signing_key");
        let (status, payload) = raw_request(
            app().await,
            "POST",
            "/payments/webhooks/razorpay",
            body,
            &signature,
        )
        .await;

        assert_eq!(status, StatusCode::OK);
        assert_eq!(payload["verification"]["verified"], true);
        assert_eq!(payload["verification"]["event"], "payment.captured");
        assert_eq!(payload["event"]["provider_payment_id"], "pay_test_webhook");
        assert_eq!(payload["event"]["provider_order_id"], "order_test_webhook");
    }

    async fn gated_app() -> Router {
        build_app(ApiConfig {
            access_token: Some("beta-secret".to_string()),
            ..ApiConfig::default()
        })
        .await
        .unwrap()
    }

    async fn status_of(app: Router, request: Request<Body>) -> (StatusCode, HeaderMap) {
        let response = app.oneshot(request).await.unwrap();
        (response.status(), response.headers().clone())
    }

    fn get_req(uri: &str) -> axum::http::request::Builder {
        Request::builder().method("GET").uri(uri)
    }

    #[tokio::test]
    async fn old_app_links_land_on_the_one_app() {
        for uri in ["/app", "/app/", "/app/gm_desktop.js"] {
            let response = market_app(false, None)
                .await
                .oneshot(get_req(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::PERMANENT_REDIRECT, "{uri}");
            assert_eq!(response.headers()[header::LOCATION], "/", "{uri}");
        }
    }

    #[tokio::test]
    async fn access_gate_blocks_without_token_and_admits_bearer_or_cookie() {
        let (status, _) = status_of(
            gated_app().await,
            get_req("/version").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let (status, _) = status_of(
            gated_app().await,
            get_req("/health").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "platform health probe stays open");

        // Programs get JSON, people get the form (#250).
        for (auth, said) in [(None, "required"), (Some("Bearer nope"), "refused")] {
            let mut req = get_req("/api/v1/quote?symbol=RELIANCE.NS");
            if let Some(auth) = auth {
                req = req.header("authorization", auth);
            }
            let response = gated_app()
                .await
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
            let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&body).expect("JSON, not the form");
            assert!(v["error"].as_str().unwrap().contains(said), "{v}");
        }
        let page = gated_app()
            .await
            .oneshot(get_req("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let body = axum::body::to_bytes(page.into_body(), usize::MAX)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&body).contains("Private beta"));

        let wrong = get_req("/version")
            .header("authorization", "Bearer nope")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            status_of(gated_app().await, wrong).await.0,
            StatusCode::UNAUTHORIZED
        );

        let bearer = get_req("/version")
            .header("authorization", "Bearer beta-secret")
            .body(Body::empty())
            .unwrap();
        assert_eq!(status_of(gated_app().await, bearer).await.0, StatusCode::OK);

        let cookie = get_req("/version")
            .header("cookie", "a=b; gm_access=beta-secret")
            .body(Body::empty())
            .unwrap();
        assert_eq!(status_of(gated_app().await, cookie).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn access_form_sets_cookie_only_for_the_right_token() {
        let form = |token: &str| {
            Request::builder()
                .method("POST")
                .uri("/access")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(format!("token={token}")))
                .unwrap()
        };
        let (status, headers) = status_of(gated_app().await, form("nope")).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(headers.get("set-cookie").is_none());

        let (status, headers) = status_of(gated_app().await, form("beta-secret")).await;
        assert!(status.is_redirection());
        let cookie = headers.get("set-cookie").unwrap().to_str().unwrap();
        assert!(cookie.starts_with("gm_access=beta-secret;") && cookie.contains("HttpOnly"));
    }

    #[tokio::test]
    async fn market_data_routes_reject_bad_input_before_the_network() {
        for uri in [
            "/api/v1/bars?symbol=RELIANCE.NS&range=1h",
            "/api/v1/bars?symbol=..%2Fetc",
            "/api/v1/quote?symbol=",
            "/api/v1/instruments/search?q=",
        ] {
            let (status, payload) = get_json(app().await, uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {payload}");
        }
    }

    #[tokio::test]
    async fn openapi_lists_market_data_paths() {
        let (_, payload) = get_json(app().await, "/openapi.json").await;
        for path in [
            "/api/v1/instruments/search",
            "/api/v1/bars",
            "/api/v1/quote",
            "/api/v1/fundamentals",
            "/api/v1/intraday",
            "/api/v1/news",
            "/api/v1/desk",
            "/api/v1/projection",
            "/api/v1/calibration",
            "/api/v1/today",
            "/api/v1/health/detail",
            "/api/v1/explain",
            "/api/v1/setup",
        ] {
            assert!(payload["paths"].get(path).is_some(), "{path}");
        }
    }

    // ---- market data against in-process Yahoo stubs (no network) -------------------------

    const CHART: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_chart_reliance_1y.json");
    const NOT_FOUND: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_chart_not_found.json");
    const SEARCH: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_search_nifty.json");
    const CHART_10Y: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_chart_reliance_10y.json");
    const INTRADAY: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_chart_reliance_1d_1m.json");
    const FUNDAMENTALS: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_fundamentals_reliance.json");
    const SEARCH_RELIANCE: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_search_reliance_in.json");
    const FRAMES: &str =
        include_str!("../../gm-integrations/tests/fixtures/yahoo_stream_frames.txt");

    /// Recorded chart/search responses on an ephemeral port. `fail` answers 500 to everything.
    async fn yahoo_stub(fail: bool) -> String {
        let chart =
            move |Path(symbol): Path<String>,
                  Query(params): Query<std::collections::HashMap<String, String>>| async move {
                let intraday = params.get("interval").is_some_and(|i| i != "1d");
                let ten_years = params.get("range").is_some_and(|r| r == "10y");
                match (fail, symbol.as_str()) {
                    (true, _) => (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
                    (false, "RELIANCE.NS" | "^NSEI") if intraday => {
                        (StatusCode::OK, INTRADAY.to_string())
                    }
                    (false, "RELIANCE.NS") if ten_years => (StatusCode::OK, CHART_10Y.to_string()),
                    // The index's ten years: the same fixture under its own symbol.
                    (false, "^NSEI") if ten_years => (
                        StatusCode::OK,
                        CHART_10Y.replace("\"symbol\":\"RELIANCE.NS\"", "\"symbol\":\"^NSEI\""),
                    ),
                    // ETH-USD: the symbol the recorded stream frames carry, on the same fixture,
                    // with its last trade far in the past so a live tick is newer.
                    (false, "ETH-USD") => (
                        StatusCode::OK,
                        if ten_years { CHART_10Y } else { CHART }
                            .replace("\"symbol\":\"RELIANCE.NS\"", "\"symbol\":\"ETH-USD\"")
                            .replace("\"currency\":\"INR\"", "\"currency\":\"USD\""),
                    ),
                    // The dollar in rupees, for the rupee view of USD instruments: the same
                    // fixture's days, as a rate (its own moves are what is checked).
                    (false, "USDINR=X") => (
                        StatusCode::OK,
                        if ten_years { CHART_10Y } else { CHART }
                            .replace("\"symbol\":\"RELIANCE.NS\"", "\"symbol\":\"USDINR=X\""),
                    ),
                    // RELIANCE.BO: the BSE twin of the NSE fixture.
                    (false, "RELIANCE.BO") => (
                        StatusCode::OK,
                        CHART.replace("\"symbol\":\"RELIANCE.NS\"", "\"symbol\":\"RELIANCE.BO\""),
                    ),
                    // ^NSEI doubles as the trading calendar; the RELIANCE fixture has the same days.
                    (false, "RELIANCE.NS" | "^NSEI") => (StatusCode::OK, CHART.to_string()),
                    (false, _) => (StatusCode::NOT_FOUND, NOT_FOUND.to_string()),
                }
            };
        let search = move |Query(params): Query<std::collections::HashMap<String, String>>| async move {
            match (fail, params.get("q").map(String::as_str)) {
                (true, _) => (StatusCode::INTERNAL_SERVER_ERROR, String::new()),
                (false, Some("reliance")) => (StatusCode::OK, SEARCH_RELIANCE.to_string()),
                // What Yahoo sometimes answers a cloud server: a valid, empty list.
                (false, Some("reliance industries")) => {
                    (StatusCode::OK, r#"{"quotes":[]}"#.to_string())
                }
                _ => (StatusCode::OK, SEARCH.to_string()),
            }
        };
        let stub = Router::new()
            .route("/v8/finance/chart/{symbol}", get(chart))
            .route("/v1/finance/search", get(search))
            .route(
                "/ws/fundamentals-timeseries/v1/finance/timeseries/{symbol}",
                get(|| async { FUNDAMENTALS }),
            )
            // Yahoo's cookie, crumb and quoteSummary (0.26), with Cupid's real answer.
            .route(
                "/fc",
                get(|| async {
                    (
                        [(axum::http::header::SET_COOKIE, "A3=test; Domain=.yahoo.com")],
                        "",
                    )
                }),
            )
            .route("/v1/test/getcrumb", get(|| async { "abcDEF123" }))
            .route(
                "/v10/finance/quoteSummary/{symbol}",
                get(|| async {
                    include_str!("../../gm-integrations/tests/fixtures/yahoo_company_cupid.json")
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
        format!("http://{addr}")
    }

    /// WebSocket stub: per connection, wait for a subscribe message, replay the recorded frames,
    /// then hang up, so the client must reconnect to see them again.
    async fn stream_stub() -> String {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                    while let Some(Ok(msg)) = ws.next().await {
                        if msg.to_text().unwrap_or_default().contains("subscribe") {
                            break;
                        }
                    }
                    for frame in FRAMES.lines() {
                        ws.send(Message::text(frame)).await.unwrap();
                    }
                    let _ = ws.close(None).await;
                });
            }
        });
        format!("ws://{addr}")
    }

    /// GDELT stub: articles and tone from fixtures, or the recorded rate-limit notice.
    async fn gdelt_stub(rate_limited: bool) -> String {
        let doc = move |Query(params): Query<std::collections::HashMap<String, String>>| async move {
            if rate_limited {
                return GDELT_LIMITED.to_string();
            }
            match params.get("mode").map(String::as_str) {
                Some("artlist") => GDELT_ARTICLES.to_string(),
                _ => "unknown mode".to_string(),
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/api/v2/doc/doc", get(doc)))
                .await
                .unwrap()
        });
        format!("http://{addr}")
    }

    const GDELT_ARTICLES: &str =
        include_str!("../../gm-integrations/tests/fixtures/gdelt_articles_reliance.json");
    const GDELT_LIMITED: &str =
        include_str!("../../gm-integrations/tests/fixtures/gdelt_rate_limited.txt");

    const GOOGLE_RSS: &str =
        include_str!("../../gm-integrations/tests/fixtures/googlenews_reliance.xml");
    const ET_RSS: &str = include_str!("../../gm-integrations/tests/fixtures/et_markets.xml");
    const EMPTY_RSS: &str = "<rss version=\"2.0\"><channel><title>empty</title></channel></rss>";
    const MINT_RSS: &str = include_str!("../../gm-integrations/tests/fixtures/mint_markets.xml");
    const BS_RSS: &str = include_str!("../../gm-integrations/tests/fixtures/bs_markets.xml");
    const BUSINESSLINE_RSS: &str =
        include_str!("../../gm-integrations/tests/fixtures/businessline_markets.xml");
    const CNBC_RSS: &str = include_str!("../../gm-integrations/tests/fixtures/cnbc_top.xml");
    const BLOOMBERG_RSS: &str =
        include_str!("../../gm-integrations/tests/fixtures/bloomberg_markets.xml");
    const NSE_RSS: &str =
        include_str!("../../gm-integrations/tests/fixtures/nse_corporate_action.xml");

    /// Google News and the publisher feeds from recordings; `google_down` answers an HTML page.
    async fn news_stub(google_down: bool) -> String {
        let google = move || async move {
            if google_down {
                "<html>unusual traffic</html>"
            } else {
                GOOGLE_RSS
            }
        };
        let stub = Router::new()
            .route("/rss/search", get(google))
            .route("/et.xml", get(|| async { ET_RSS }))
            .route("/mint.xml", get(|| async { MINT_RSS }))
            .route("/bs.xml", get(|| async { BS_RSS }))
            .route("/businessline.xml", get(|| async { BUSINESSLINE_RSS }))
            .route("/cnbc.xml", get(|| async { CNBC_RSS }))
            .route("/bloomberg.xml", get(|| async { BLOOMBERG_RSS }))
            // Recordings from the same days as the others (the 30 Nov NDTV and CNBC-TV18
            // recordings are parsed in gm-integrations), so the 36-hour window keeps them all.
            .route("/ndtvprofit.xml", get(|| async { CNBC_RSS }))
            .route("/cnbctv18.xml", get(|| async { BLOOMBERG_RSS }))
            .route("/et_stocks.xml", get(|| async { ET_RSS }))
            .route("/mint_companies.xml", get(|| async { MINT_RSS }))
            .route("/bs_companies.xml", get(|| async { BS_RSS }))
            .route(
                "/businessline_companies.xml",
                get(|| async { BUSINESSLINE_RSS }),
            )
            .route("/nse_announcements.xml", get(|| async { NSE_RSS }))
            .route("/nse_board_meetings.xml", get(|| async { NSE_RSS }))
            .route("/nse_corporate_action.xml", get(|| async { NSE_RSS }))
            // The newer feeds answer with no items here: their recorded stories (5 Dec 2026) are
            // days newer than the rest and would push them out of the desk's 36 hours.
            .route("/rbi_press.xml", get(|| async { EMPTY_RSS }))
            .route("/sebi.xml", get(|| async { EMPTY_RSS }))
            .route("/thehindu_markets.xml", get(|| async { EMPTY_RSS }))
            .route("/indianexpress_markets.xml", get(|| async { EMPTY_RSS }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
        format!("http://{addr}")
    }

    async fn news_app(google_down: bool, gdelt_limited: bool) -> Router {
        build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            yahoo_stream_url: Some(stream_stub().await),
            gdelt_base_url: Some(gdelt_stub(gdelt_limited).await),
            news_base_url: Some(news_stub(google_down).await),
            ..ApiConfig::default()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn backfill_chunks_import_once_and_need_a_data_dir() {
        let line = serde_json::json!({
            "recorded_at": "2026-11-27T10:00:00Z", "seen_at": "2024-01-15T05:00:00Z",
            "title": "HDFC Bank beats Q3 profit forecast", "url": "https://example.com", "publisher": "Reuters",
            "source": "Google News", "symbols": ["HDFCBANK.NS"],
            "reading": { "kind": "results", "direction": 1, "materiality": 3, "reason": "x", "reader": "built-in" },
            "theme": "Other", "impacts": []
        })
        .to_string();
        let (status, _) = raw_request(
            news_app(false, true).await,
            "POST",
            "/api/v1/calibration/import?file=backfill",
            line.clone(),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "no data dir");
        let dir = std::env::temp_dir().join(format!("gm-import-api-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = build_app(ApiConfig {
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = raw_request(
            app.clone(),
            "POST",
            "/api/v1/calibration/import?file=backfill",
            line.clone(),
            "",
        )
        .await;
        assert_eq!(
            (status, body["added"].as_u64()),
            (StatusCode::OK, Some(1)),
            "{body}"
        );
        let (_, again) = raw_request(
            app.clone(),
            "POST",
            "/api/v1/calibration/import?file=backfill",
            line,
            "",
        )
        .await;
        assert_eq!(again["added"], 0);
        let (status, _) = raw_request(
            app,
            "POST",
            "/api/v1/calibration/import?file=other",
            String::new(),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn the_recorder_keeps_headlines_and_calibration_reads_them() {
        // Off unless a data directory is set.
        let (_, off) = get_json(news_app(false, true).await, "/api/v1/calibration").await;
        assert_eq!(off["recording"], false);

        let dir = std::env::temp_dir().join(format!("gm-calibration-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let app = build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            yahoo_stream_url: Some(stream_stub().await),
            gdelt_base_url: Some(gdelt_stub(true).await),
            news_base_url: Some(news_stub(false).await),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        // The first recording pass runs at start-up.
        let mut body = serde_json::Value::Null;
        for _ in 0..50 {
            body = get_json(app.clone(), "/api/v1/calibration").await.1;
            if body["n_records"].as_u64().unwrap_or(0) > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(body["recording"], true, "{body}");
        let lines = std::fs::read_to_string(dir.join("news.jsonl")).unwrap();
        assert_eq!(
            body["n_records"].as_u64().unwrap() as usize,
            lines.lines().count()
        );
        assert!(lines.lines().count() > 100, "{}", lines.lines().count());
        // Headlines naming NIFTY 50 companies become company events.
        assert!(body["company_events"].as_u64().unwrap() > 0, "{body}");
        assert!(body["after_5_sessions"]["company"].is_array());
        assert_eq!(body["reader"], "best");
        // Too little recorded to fit anything yet: no kind votes on fitted weights.
        assert!(
            body["fitted_weights"]["per_kind"]
                .as_object()
                .unwrap()
                .is_empty(),
            "{body}"
        );
        let (status, _) = get_json(app.clone(), "/api/v1/calibration?reader=nonsense").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, model) = get_json(app.clone(), "/api/v1/calibration?reader=model").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(model["company_events"], 0, "no stored model readings yet");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_desk_polls_every_minute_only_while_nse_trades() {
        let at = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        // Monday 30 Nov 2026 in IST: 08:59, 09:00, 15:59, 16:00; then Sunday at noon.
        assert!(!nse_hours(at("2026-11-30T03:29:00Z")));
        assert!(nse_hours(at("2026-11-30T03:30:00Z")));
        assert!(nse_hours(at("2026-11-30T10:29:00Z")));
        assert!(!nse_hours(at("2026-11-30T10:30:00Z")));
        assert!(!nse_hours(at("2026-11-29T06:30:00Z")));
    }

    #[test]
    fn a_tick_without_its_day_range_gets_it_from_the_day_so_far() {
        let mut tick = gm_integrations::yahoo_stream::Tick {
            symbol: "RELIANCE.NS".into(),
            price: 1350.0,
            change: 5.0,
            change_pct: 0.4,
            day_high: None,
            day_low: None,
            day_volume: None,
            currency: None,
            exchange: None,
            tick_time: "2026-12-07T05:00:00Z".parse().unwrap(),
            source: "yahoo-streamer".into(),
        };
        let mut day = std::collections::HashMap::from([(
            "RELIANCE.NS".to_string(),
            (1345.0, 1330.0, Some("INR".to_string())),
        )]);
        fill_day(&mut tick, &mut day);
        // A new high widens the day's range.
        assert_eq!(
            (tick.day_high, tick.day_low, tick.currency.as_deref()),
            (Some(1350.0), Some(1330.0), Some("INR"))
        );
    }

    #[test]
    fn lag_counts_only_stories_newer_than_the_sources_last_newest() {
        use gm_integrations::news::Story;
        let story = |title: &str, source: &str, at: &str| Story {
            title: title.into(),
            url: String::new(),
            publisher: "P".into(),
            source: source.into(),
            seen_at: at.parse().unwrap(),
            summary: None,
        };
        let now: chrono::DateTime<chrono::Utc> = "2026-12-06T06:00:00Z".parse().unwrap();
        let before = vec![story("Old Mint story", "Mint", "2026-12-06T05:50:00Z")];
        let stories = vec![
            story("Old Mint story", "Mint", "2026-12-06T05:50:00Z"),
            // New and published after Mint's newest: 3 minutes late.
            story("Fresh Mint story", "Mint", "2026-12-06T05:57:00Z"),
            // New to the desk but older than Mint's newest: re-ranked, not slow.
            story("Back-dated Mint story", "Mint", "2026-12-06T02:30:00Z"),
            // ET had nothing last build (it failed, or the server just started): baseline only.
            story("ET backlog", "Economic Times", "2026-12-06T05:00:00Z"),
        ];
        assert_eq!(
            fresh_lags(&before, &stories, now),
            vec![("Mint".to_string(), 3.0)]
        );
    }

    #[test]
    fn a_failing_feed_keeps_its_last_stories_and_a_repost_keeps_the_first_time() {
        use gm_integrations::news::Story;
        let story = |title: &str, at: &str| Story {
            title: title.into(),
            url: String::new(),
            publisher: "P".into(),
            source: String::new(),
            seen_at: at.parse().unwrap(),
            summary: None,
        };
        let mut last = std::collections::HashMap::new();
        let first = Arc::new(vec![story("RBI holds rates", "2026-12-06T03:00:00Z")]);
        let (src, got) = merge_source(&mut last, "Mint", Ok(first));
        assert_eq!((src["ok"].clone(), got.len()), (serde_json::json!(true), 1));
        assert_eq!(got[0].source, "Mint");
        // The next fetch fails: the last stories stay on the desk, marked as kept.
        let down = Err(gm_integrations::ProviderError::Unavailable(
            "timeout".into(),
        ));
        let (src, got) = merge_source(&mut last, "Mint", down);
        assert_eq!(src["ok"], false);
        assert_eq!(src["kept"], true);
        assert_eq!(got[0].title, "RBI holds rates");
        // A later repost of the same story doesn't move its time.
        let both = earliest_copies(vec![
            story("RBI holds rates", "2026-12-06T03:20:00Z"),
            story("RBI holds rates", "2026-12-06T03:00:00Z"),
            story("Gold rises", "2026-12-06T03:10:00Z"),
        ]);
        let times: Vec<String> = both
            .iter()
            .map(|s| s.seen_at.format("%H:%M").to_string())
            .collect();
        assert_eq!(
            times,
            ["03:10", "03:00"],
            "newest first, each at its first time"
        );
    }

    #[tokio::test]
    async fn desk_reads_market_news_into_asset_leans() {
        let (status, body) = get_json(news_app(false, true).await, "/api/v1/desk").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let sources = body["sources"].as_array().unwrap();
        // Nineteen publisher, regulator and NSE feeds and four topic searches (Moneycontrol
        // among them), each reported.
        assert_eq!(sources.len(), 23, "{sources:?}");
        assert!(sources.iter().any(|s| s["name"] == "RBI press releases"));
        assert!(
            sources
                .iter()
                .any(|s| s["name"] == "Google News: Moneycontrol")
        );
        assert!(sources.iter().all(|s| s["ok"] == true), "{sources:?}");
        // "As of" is when the desk was built, not the newest story's time, so it never runs
        // backwards (0.22); each source reports its measured lag once it has new stories.
        let as_of: chrono::DateTime<chrono::Utc> = body["as_of"].as_str().unwrap().parse().unwrap();
        assert!(
            (chrono::Utc::now() - as_of).num_seconds().abs() < 60,
            "{as_of}"
        );
        assert!(sources.iter().all(|s| s.get("lag_minutes").is_some()));
        let stories = body["stories"].as_array().unwrap();
        assert!(
            stories.len() > 50 && stories.len() <= 150,
            "{}",
            stories.len()
        );
        // Newest first, all within 36 hours of the newest.
        let times: Vec<&str> = stories
            .iter()
            .map(|s| s["seen_at"].as_str().unwrap())
            .collect();
        assert!(times.windows(2).all(|w| w[0] >= w[1]));
        assert!(
            stories
                .iter()
                .any(|s| s["theme"] == "Currency" && !s["impacts"].as_array().unwrap().is_empty())
        );
        let leans = body["leans"].as_array().unwrap();
        assert_eq!(leans.len(), 14);
        assert!(
            leans
                .iter()
                .all(|l| l["symbol"].is_string() && l["score"].is_number())
        );
        assert_eq!(body["reader"], "built-in");
        // Every headline says how much it matters, and any NIFTY 50 company it names is read
        // for that company: good or bad, how material, and why (0.23).
        assert!(
            stories
                .iter()
                .all(|s| s["importance"].is_string() && s["companies"].is_array())
        );
        let named: Vec<_> = stories
            .iter()
            .flat_map(|s| s["companies"].as_array().unwrap())
            .collect();
        assert!(!named.is_empty(), "the fixture names companies");
        for c in &named {
            assert!(c["symbol"].as_str().unwrap().ends_with(".NS"), "{c}");
            assert!(c["direction"].is_number() && c["reason"].is_string(), "{c}");
        }
    }

    #[test]
    fn importance_ranks_material_and_broad_news_first() {
        assert_eq!(importance(Some(3), 0), "high");
        assert_eq!(importance(None, 4), "high");
        assert_eq!(importance(Some(2), 0), "medium");
        assert_eq!(importance(None, 1), "medium");
        assert_eq!(importance(Some(1), 0), "low");
    }

    #[tokio::test]
    async fn news_merges_every_source_and_reports_each() {
        let (status, body) = get_json(
            news_app(false, false).await,
            "/api/v1/news?symbol=RELIANCE.NS",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["query"], "Reliance Industries");
        let sources = body["sources"].as_array().unwrap();
        let count = |name: &str| {
            let s = sources.iter().find(|s| s["name"] == name).unwrap();
            assert_eq!(s["ok"], true, "{s}");
            s["count"].as_u64().unwrap()
        };
        assert_eq!(count("Google News"), 27);
        assert_eq!(count("GDELT"), 3);
        // The recorded ET and Mint feeds don't name Reliance Industries: kept out.
        assert_eq!(count("Economic Times"), 0);
        assert_eq!(count("Mint"), 0);
        let articles = body["articles"].as_array().unwrap();
        // 27 + 3, less one headline Google News carried twice (two outlets, same title).
        assert_eq!(articles.len(), 29);
        let times: Vec<_> = articles
            .iter()
            .map(|a| a["article"]["seen_at"].as_str().unwrap())
            .collect();
        assert!(times.windows(2).all(|w| w[0] >= w[1]), "newest first");
        // GDELT's 05:30 UTC story falls inside the recorded intraday session: its reaction is
        // measured. The stub's NIFTY is the same series, so the move beyond the market is zero.
        let gdelt = articles
            .iter()
            .find(|a| a["article"]["source"] == "GDELT" && !a["impact"].is_null())
            .unwrap();
        assert!(
            gdelt["impact"]["abnormal_move"].as_f64().unwrap().abs() < 1e-9,
            "{gdelt}"
        );
        assert_eq!(body["benchmark"], "^NSEI");
    }

    #[test]
    fn single_stocks_exclude_funds_yahoo_calls_equity() {
        assert!(is_single_stock(
            Some("EQUITY"),
            Some("Reliance Industries Limited")
        ));
        for etf in [
            "Nippon India ETF Gold BeES",
            "Motilal Oswal NASDAQ 100 ETF",
            "Mirae Asset NYSE FANG+ETF",
        ] {
            assert!(!is_single_stock(Some("EQUITY"), Some(etf)), "{etf}");
        }
        for other in [
            "INDEX",
            "ETF",
            "MUTUALFUND",
            "CRYPTOCURRENCY",
            "CURRENCY",
            "FUTURE",
        ] {
            assert!(!is_single_stock(Some(other), None), "{other}");
        }
        assert!(!is_single_stock(None, None));
    }

    #[tokio::test]
    async fn news_is_read_and_votes_in_the_analysis() {
        let app = news_app(false, false).await;
        let (status, body) = get_json(app.clone(), "/api/v1/news?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["reader"], "built-in");
        // The Supreme Court ruling in the recorded feed reads as relief: a good legal outcome.
        let sc = body["articles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| {
                a["article"]["title"]
                    .as_str()
                    .unwrap()
                    .starts_with("SC Dismisses")
            })
            .unwrap();
        assert_eq!(sc["reading"]["kind"], "legal");
        assert_eq!(sc["reading"]["direction"], 1);
        assert!(body["vote"]["n_stories"].as_u64().unwrap() > 20);

        let (status, analysis) = get_json(app, "/api/v1/analyze?symbol=RELIANCE.NS&range=1y").await;
        assert_eq!(status, StatusCode::OK, "{analysis}");
        // The vote reached the advice (its stance depends on how old the recorded stories are).
        assert!(
            analysis["news_vote"]["n_stories"].as_u64().unwrap() > 20,
            "{}",
            analysis["news_vote"]
        );
        let basis = analysis["advice"]["basis"].as_str().unwrap();
        assert!(
            [
                "proven",
                "conflict",
                "proven_but_quiet",
                "no_evidence",
                "news_driven",
                "news_conflict"
            ]
            .contains(&basis)
        );
    }

    /// An OpenAI-compatible chat stub: reads every headline as bad legal news, or fails.
    async fn llm_stub(fail: bool) -> String {
        let chat = move |Json(request): Json<serde_json::Value>| async move {
            if fail {
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({})),
                );
            }
            let lines = request["messages"][1]["content"]
                .as_str()
                .unwrap_or("")
                .lines()
                .count();
            let readings: Vec<_> = (0..lines)
                .map(|_| serde_json::json!({ "kind": "legal", "direction": -1, "materiality": 3, "reason": "stub" }))
                .collect();
            let content = serde_json::to_string(&readings).unwrap();
            (
                StatusCode::OK,
                Json(serde_json::json!({ "choices": [{ "message": { "content": content } }] })),
            )
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(chat)),
            )
            .await
            .unwrap()
        });
        format!("http://{addr}/v1")
    }

    /// A reply with the wrong number of readings (Gemini did this every minute of the 30 Nov
    /// session) is retried in halves until it fits, so every headline still gets the model's
    /// reading instead of the whole batch falling back.
    #[tokio::test]
    async fn a_miscounted_reply_is_read_again_in_halves() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let chat = move |Json(request): Json<serde_json::Value>| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let lines = request["messages"][1]["content"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .count();
                // Batches of more than two headlines come back one reading short.
                let n = if lines > 2 { lines - 1 } else { lines };
                let readings: Vec<_> = (0..n)
                    .map(|_| serde_json::json!({ "kind": "results", "direction": 1, "materiality": 2, "reason": "stub" }))
                    .collect();
                Json(
                    serde_json::json!({ "choices": [{ "message": { "content": serde_json::to_string(&readings).unwrap() } }] }),
                )
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(chat)),
            )
            .await
            .unwrap()
        });
        let reader = gm_integrations::llm::LlmReader::new(gm_integrations::llm::LlmConfig {
            base_url: format!("http://{addr}/v1"),
            model: "stub".into(),
            api_key: None,
            pace: std::time::Duration::from_millis(1),
        });
        // Seven headlines, one with a line break in it.
        let titles: Vec<String> = (0..7)
            .map(|i| {
                if i == 3 {
                    "Results\nbeat estimates".to_string()
                } else {
                    format!("Headline {i}")
                }
            })
            .collect();
        // The stub drops a reading from any batch over two, so halves of 3 and 4 still miss:
        // the read reports it (the built-in reader covers those), having spent 3 calls.
        assert!(reader.read(&titles).await.is_err());
        // 7 → miss → 3 + 4 (no smaller than MIN_SPLIT): 3 calls; the halves that still miss
        // fall back to the built-in reader rather than spending a call per headline.
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        // Two headlines at a time fit, so a short batch is read in full, in one call.
        let readings = reader.read(&titles[..2]).await.unwrap();
        assert!(readings.iter().all(|r| r.kind == "results"));
        assert_eq!(calls.load(Ordering::SeqCst), 4);
    }

    /// Many small background requests share full batches: a daily request quota is spent per
    /// call, not per headline (Gemini's free tier: 500 a day).
    #[tokio::test]
    async fn background_reading_merges_small_requests_into_full_batches() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let chat = move |Json(request): Json<serde_json::Value>| {
            let counter = Arc::clone(&counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                let n = request["messages"][1]["content"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .count();
                let readings: Vec<_> = (0..n)
                    .map(|_| serde_json::json!({ "kind": "legal", "direction": -1, "materiality": 3, "reason": "stub" }))
                    .collect();
                let content = serde_json::to_string(&readings).unwrap();
                Json(serde_json::json!({ "choices": [{ "message": { "content": content } }] }))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(chat)),
            )
            .await
            .unwrap()
        });
        let reader = gm_integrations::llm::LlmReader::new(gm_integrations::llm::LlmConfig {
            base_url: format!("http://{addr}/v1"),
            model: "stub-model".into(),
            api_key: Some("k".into()),
            pace: std::time::Duration::ZERO,
        });
        let titles: Vec<String> = (0..30)
            .map(|i| format!("Company {i} wins an order"))
            .collect();
        for chunk in titles.chunks(3) {
            reader.read_in_background(chunk, false);
        }
        for _ in 0..100 {
            if reader.cached(&titles).iter().all(Option::is_some) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(reader.cached(&titles).iter().all(Option::is_some));
        // 30 headlines from 10 callers: one batch of 25 and one of 5 (the first caller's 3 may
        // start alone before the others arrive), never 10 requests.
        let n = calls.load(Ordering::SeqCst);
        assert!((2..=3).contains(&n), "{n} requests");
    }

    /// Market and company batches take turns: the desk's market headlines never wait behind a
    /// long run of company headlines (30 Nov 2026: after a restart the desk stayed unread while
    /// company batches went out one every 3 minutes).
    #[tokio::test]
    async fn market_and_company_batches_take_turns() {
        let kinds = Arc::new(std::sync::Mutex::new(Vec::<bool>::new()));
        let seen = Arc::clone(&kinds);
        let chat = move |Json(request): Json<serde_json::Value>| {
            let seen = Arc::clone(&seen);
            async move {
                let system = request["messages"][0]["content"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                let market = system.contains("market headlines");
                seen.lock().unwrap().push(market);
                let n = request["messages"][1]["content"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .count();
                let one = if market {
                    serde_json::json!({ "theme": "Other", "impacts": [] })
                } else {
                    serde_json::json!({ "kind": "general", "direction": 0, "materiality": 1, "reason": "stub" })
                };
                let content = serde_json::to_string(&vec![one; n]).unwrap();
                Json(serde_json::json!({ "choices": [{ "message": { "content": content } }] }))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(chat)),
            )
            .await
            .unwrap()
        });
        let reader = gm_integrations::llm::LlmReader::new(gm_integrations::llm::LlmConfig {
            base_url: format!("http://{addr}/v1"),
            model: "stub-model".into(),
            api_key: Some("k".into()),
            pace: std::time::Duration::from_millis(30),
        });
        // 100 company headlines queued first (four batches), then 10 market headlines.
        let company: Vec<String> = (0..100)
            .map(|i| format!("Company {i} wins an order"))
            .collect();
        let market: Vec<String> = (0..10).map(|i| format!("RBI holds rates {i}")).collect();
        reader.read_in_background(&company, false);
        reader.read_in_background(&market, true);
        for _ in 0..200 {
            if reader.cached_market(&market).iter().all(Option::is_some) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(reader.cached_market(&market).iter().all(Option::is_some));
        let order = kinds.lock().unwrap().clone();
        // The market batch went within the first two requests, not after four company ones.
        assert!(
            order.iter().position(|m| *m).is_some_and(|i| i <= 1),
            "{order:?}"
        );
    }

    /// Two keys: when the first is refused for its daily limit, the reader moves to the second
    /// and stays there.
    #[tokio::test]
    async fn a_spent_key_hands_over_to_the_next() {
        use axum::http::HeaderMap;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let seen_a = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&seen_a);
        let chat = move |headers: HeaderMap| {
            let counter = Arc::clone(&counter);
            async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if auth.ends_with("key-a") {
                    counter.fetch_add(1, Ordering::SeqCst);
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        Json(
                            serde_json::json!([{ "error": { "message": "Quota exceeded: requests per day limit" } }]),
                        ),
                    );
                }
                (
                    StatusCode::OK,
                    Json(serde_json::json!({ "choices": [{ "message": { "content": "fine" } }] })),
                )
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/v1/chat/completions", post(chat)),
            )
            .await
            .unwrap()
        });
        let reader = gm_integrations::llm::LlmReader::new(gm_integrations::llm::LlmConfig {
            base_url: format!("http://{addr}/v1"),
            model: "stub-model".into(),
            api_key: Some("key-a, key-b".into()),
            pace: std::time::Duration::ZERO,
        });
        assert_eq!(reader.complete("s", "u").await.unwrap(), "fine");
        assert_eq!(reader.complete("s", "u").await.unwrap(), "fine");
        assert_eq!(
            seen_a.load(Ordering::SeqCst),
            1,
            "the spent key is asked once, then skipped"
        );
    }

    #[tokio::test]
    async fn goal_odds_come_from_the_instruments_own_stretches() {
        let app = market_app(false, None).await;
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/goal?symbol=RELIANCE.NS&amount=10000&goal=500&max_loss=500",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let rows = body["rows"].as_array().unwrap();
        let days: Vec<u64> = rows
            .iter()
            .map(|r| r["horizon_days"].as_u64().unwrap())
            .collect();
        assert_eq!(days, [1, 3, 5, 21, 63]);
        for r in rows {
            let f = |k: &str| r[k].as_f64().unwrap();
            assert!(f("touches_goal") >= f("ends_at_goal"), "{r}");
            assert!((f("goal_first") + f("limit_first") + f("neither") - 1.0).abs() < 1e-9);
        }
        // A month gives a ₹500 goal more chances than a day does.
        let touch = |i: usize| rows[i]["touches_goal"].as_f64().unwrap();
        assert!(touch(3) > touch(0), "{body}");
        // No goal: the realistic goals still come back.
        let (_, plain) = get_json(app.clone(), "/api/v1/goal?symbol=RELIANCE.NS").await;
        assert!(plain["rows"][3]["realistic_touch_half"].is_number());
        let (status, _) = get_json(app, "/api/v1/goal?symbol=RELIANCE.NS&amount=5").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn the_home_page_lists_todays_movers_among_listings_fit_to_consider() {
        let dir = std::env::temp_dir().join(format!("gm-market-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let day0 = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let days: Vec<chrono::NaiveDate> = (0..520).map(|i| day0 + chrono::Days::new(i)).collect();
        // Liquid listings with a calm history, each with a different last day; one illiquid
        // listing whose huge jump must not appear.
        let series = |last: f64, value: f64| -> Vec<serde_json::Value> {
            (0..520)
                .map(|i| {
                    let r = if i == 519 {
                        last
                    } else if i % 2 == 0 {
                        0.005
                    } else {
                        -0.005
                    };
                    serde_json::json!([i, 100.0, r, value])
                })
                .collect()
        };
        let store = serde_json::json!({
            "days": days, "holidays": [],
            "series": {
                "UP": series(0.04, 5e8), "DOWN": series(-0.03, 6e8), "BIG": series(0.001, 9e9),
                "TINY": series(0.18, 1e5),
            },
            "names": { "UP": "Up Limited" },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app, "/api/v1/market").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let first = |list: &str| body[list][0]["symbol"].as_str().unwrap().to_string();
        assert_eq!(first("gainers"), "UP.NS");
        assert_eq!(body["gainers"][0]["name"], "Up Limited");
        assert_eq!(first("losers"), "DOWN.NS");
        assert_eq!(first("most_traded"), "BIG.NS");
        let all = body.to_string();
        assert!(
            !all.contains("TINY"),
            "an illiquid listing slipped in: {all}"
        );
        assert!((body["gainers"][0]["change"].as_f64().unwrap() - 0.04f64.exp_m1()).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn warnings_flag_todays_unusual_listings_with_their_facts() {
        let dir = std::env::temp_dir().join(format!("gm-warn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let day0 = chrono::NaiveDate::from_ymd_opt(2026, 6, 1).unwrap();
        let n = 120;
        let days: Vec<chrono::NaiveDate> = (0..n).map(|i| day0 + chrono::Days::new(i)).collect();
        // Calm listings; on the last day PUMP (thin) jumps 10% at its high on heavy volume with
        // little delivery, and BIG (liquid) trades as usual.
        // Each listing its own pattern (`shift`), so moves against the market vary.
        let calm = |value: f64, shift: u64, last: (f64, f64)| -> Vec<serde_json::Value> {
            (0..n)
                .map(|i| {
                    let (r, v) = if i == n - 1 {
                        last
                    } else {
                        (
                            [0.004, -0.003, 0.002, -0.005, 0.001][((i + shift) % 5) as usize],
                            value * (1.0 + (i % 5) as f64 / 10.0),
                        )
                    };
                    serde_json::json!([i, 100.0, r, v])
                })
                .collect()
        };
        // Open, high, low and delivery; the series' closes are all 100, so a high of 100 means
        // the close was the day's high.
        let extra = |last_delivery: f64, last_at: i8| -> Vec<serde_json::Value> {
            (0..n)
                .map(|i| {
                    if i == n - 1 {
                        let high = if last_at > 0 { 100.0 } else { 101.0 };
                        serde_json::json!([i, 99.0, high, 98.0, last_delivery])
                    } else {
                        serde_json::json!([i, 100.0, 101.0, 99.0, 50.0 + (i % 7) as f64])
                    }
                })
                .collect()
        };
        let store = serde_json::json!({
            "days": days, "holidays": [],
            "series": {
                "PUMP": calm(2e5, 0, (1.10f64.ln(), 5e7)),
                "BIG": calm(5e9, 2, (0.003, 5.5e9)),
                // More calm listings, so the market's median move stays the market's.
                "MID": calm(5e8, 1, (0.001, 5e8)),
                "LOW": calm(5e8, 3, (-0.002, 5e8)),
            },
            "names": { "PUMP": "Pump Industries Ltd" },
            "extra": { "PUMP": extra(6.0, 1), "BIG": extra(55.0, 0), "MID": extra(55.0, 0), "LOW": extra(55.0, 0) },
            "full_days": days,
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app.clone(), "/api/v1/warnings").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["n_flagged"], 1, "{body}");
        let pump = &body["listings"][0];
        assert_eq!(pump["symbol"], "PUMP");
        assert_eq!(pump["name"], "Pump Industries Ltd");
        assert_eq!(pump["risk"], "manipulation");
        let kinds: Vec<&str> = pump["flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["detector"].as_str().unwrap())
            .collect();
        for k in [
            "volume_spike",
            "jump",
            "low_delivery",
            "band_hit",
            "thin_spike",
        ] {
            assert!(kinds.contains(&k), "{k} missing: {kinds:?}");
        }
        assert_eq!(body["study"].as_array().unwrap().len(), 6);
        assert_eq!(body["days_with_delivery"], n);
        // One symbol, as the Instrument screen asks for it.
        let (_, one) = get_json(app.clone(), "/api/v1/warnings?symbol=PUMP.NS").await;
        assert_eq!(one["listings"].as_array().unwrap().len(), 1);
        let (_, none) = get_json(app, "/api/v1/warnings?symbol=BIG.BO").await;
        assert!(none["listings"].as_array().unwrap().is_empty(), "{none}");
    }

    #[tokio::test]
    async fn explore_offers_every_exchange_with_its_own_list() {
        let dir = std::env::temp_dir().join(format!("gm-boards-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = serde_json::json!({
            "days": ["2026-11-27"], "holidays": [],
            "series": { "RELIANCE": [[0, 1382.6, 0.001, 1e9]] },
            "names": { "RELIANCE": "RELIANCE INDUSTRIES LTD" },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let listing = |sym: &str, verdict: &str| {
            serde_json::json!({"symbol": sym, "etf": false, "n_days": 1230, "median_value": 5e9,
                "vol_annual": 0.25, "return_1y": 0.1, "worst_fall_1y": -0.2, "last_close": 3000.0,
                "momentum_12_1": null, "verdict": verdict, "reasons": []})
        };
        let boards = serde_json::json!({ "jp": {
            "as_of": "2026-11-28", "refreshed": "2026-11-28T20:00:00Z", "currency": "JPY",
            "inr_rate": 0.56, "names": { "7203.T": "Toyota Motor Corp", "9999.T": "Thin Co" },
            "failed": ["1111.T"],
            "items": [listing("7203.T", "consider"), listing("9999.T", "avoid")],
            "sparks": { "7203.T": [2900.0, 2950.0, 3000.0] },
        }});
        std::fs::write(dir.join("markets.json"), boards.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, jp) = get_json(app.clone(), "/api/v1/universe?market=jp").await;
        assert_eq!(status, StatusCode::OK, "{jp}");
        assert_eq!(jp["markets"].as_array().unwrap().len(), 12, "{jp}");
        assert_eq!(jp["suffix"], "", "members carry their own suffix");
        assert_eq!(jp["currency"], "JPY");
        assert_eq!(
            jp["items"].as_array().unwrap().len(),
            1,
            "only the one fit to consider"
        );
        assert_eq!(jp["items"][0]["symbol"], "7203.T");
        assert_eq!(jp["names"]["7203.T"], "Toyota Motor Corp");
        // World boards carry sparklines too (0.22), from the bars they were screened on.
        assert_eq!(
            jp["leans"]["7203.T"]["spark"].as_array().unwrap().len(),
            3,
            "{jp}"
        );
        assert!(
            jp["note"].as_str().unwrap().contains("1 not answered"),
            "{jp}"
        );
        // Searching by name works on other markets too.
        let (_, toyota) =
            get_json(app.clone(), "/api/v1/universe?market=jp&view=all&q=toyota").await;
        assert_eq!(toyota["items"].as_array().unwrap().len(), 1, "{toyota}");
        // A market not yet fetched says so instead of looking empty.
        let (_, sg) = get_json(app.clone(), "/api/v1/universe?market=sg").await;
        assert!(
            sg["note"].as_str().unwrap().contains("being fetched"),
            "{sg}"
        );
        // BSE: NSE's screen, opened on BSE; NSE stays the default.
        let (_, bse) = get_json(app.clone(), "/api/v1/universe?market=bse&view=all").await;
        assert_eq!(bse["suffix"], ".BO");
        assert_eq!(bse["items"][0]["symbol"], "RELIANCE");
        let app_for_views = app.clone();
        let (_, nse) = get_json(app, "/api/v1/universe?view=all").await;
        assert_eq!(
            (nse["market"].as_str(), nse["suffix"].as_str()),
            (Some("nse"), Some(".NS"))
        );
        assert_eq!(nse["names"]["RELIANCE"], "RELIANCE INDUSTRIES LTD");
        // Each listed row has its sparkline (0.20); a lean needs a year of days, so none here.
        let row = &nse["leans"]["RELIANCE"];
        assert!(row["spark"].is_array() && row["action"].is_null(), "{row}");
        // So do the 5-Star watch and the top movers (0.22): every view answers `leans`.
        for view in ["five_star", "momentum"] {
            let (_, v) = get_json(
                app_for_views.clone(),
                &format!("/api/v1/universe?view={view}"),
            )
            .await;
            assert!(v["leans"].is_object(), "{view}: {v}");
        }
        // 5-Star explains itself in plain words, with its record and the near misses (0.23).
        let (_, five) = get_json(app_for_views.clone(), "/api/v1/universe?view=five_star").await;
        let note = five["note"].as_str().unwrap();
        assert!(
            note.contains("What 5-Star means, simply") && note.contains("one item short"),
            "{note}"
        );
        // Avoid says why, by reason.
        let (_, avoid) = get_json(app_for_views, "/api/v1/universe?view=avoid").await;
        let why = &avoid["avoid_reasons"];
        assert!(
            why["thin"].is_number() && why["new"].is_number() && why["jumpy"].is_number(),
            "{why}"
        );
    }

    #[tokio::test]
    async fn an_empty_yahoo_search_falls_back_to_nse_listings_and_openfigi() {
        let dir = std::env::temp_dir().join(format!("gm-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = serde_json::json!({
            "days": ["2026-11-27"], "holidays": [],
            "series": { "RELIANCE": [[0, 1382.6, 0.001, 1e9]], "TCS": [[0, 3100.0, 0.0, 1e9]] },
            "names": { "RELIANCE": "RELIANCE INDUSTRIES LTD", "TCS": "TATA CONSULTANCY SERVICES LTD" },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        // OpenFIGI stub: Reliance again (dropped as a duplicate) and a US listing.
        let figi = Router::new().route(
            "/v3/search",
            axum::routing::post(|| async {
                r#"{"data":[
                    {"ticker":"RELIANCE","name":"RELIANCE INDUSTRIES LIMITED","exchCode":"IS","securityType":"Common Stock"},
                    {"ticker":"RIGL","name":"RELIANCE INDUSTRIES (US LISTING)","exchCode":"US","securityType":"Common Stock"}
                ]}"#
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let figi_url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, figi).await.unwrap() });
        let app = build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            data_dir: Some(dir.clone()),
            openfigi_url: Some(figi_url),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/instruments/search?q=reliance%20industries",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let symbols: Vec<&str> = body["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["symbol"].as_str().unwrap())
            .collect();
        assert!(symbols.contains(&"RELIANCE.NS"), "{symbols:?}");
        assert!(symbols.contains(&"RIGL"), "{symbols:?}");
        assert!(!symbols.contains(&"TCS.NS"), "{symbols:?}");
        assert_eq!(symbols.iter().filter(|s| **s == "RELIANCE.NS").count(), 1);
        assert_eq!(
            body["sources"],
            serde_json::json!(["NSE daily file", "OpenFIGI (Bloomberg)"])
        );
        // When Yahoo answers, it alone answers.
        let (_, body) = get_json(app, "/api/v1/instruments/search?q=reliance").await;
        assert_eq!(body["sources"], serde_json::json!(["Yahoo"]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// After a restart the last brief is served from the data volume at once, without a rescan.
    /// The company side (0.26): Yahoo's numbers and the kept NSE announcements, read into reasons.
    #[tokio::test]
    async fn the_company_route_reads_numbers_and_announcements_into_reasons() {
        let app_state_dir = std::env::temp_dir().join(format!("gm-company-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&app_state_dir);
        std::fs::create_dir_all(&app_state_dir).unwrap();
        let order = gm_domain::analysis::company_view::from_nse(
            "Reliance Industries Limited",
            "https://nsearchives.nseindia.com/corporate/RELIANCE_08122026101010_Order.pdf",
            "Reliance Industries Limited has informed the Exchange about an order |SUBJECT: Bagging/Receiving of orders/contracts",
            "2026-12-08T04:40:10Z",
        )
        .unwrap();
        std::fs::write(
            app_state_dir.join("company_events.jsonl"),
            serde_json::to_string(&order).unwrap() + "\n",
        )
        .unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            data_dir: Some(app_state_dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app, "/api/v1/company?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["profile"]["industry"], "Household & Personal Products",
            "the stub serves Cupid's profile"
        );
        assert_eq!(body["events"][0]["kind"], "order");
        let reasons: Vec<&str> = body["view"]["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["text"].as_str().unwrap())
            .collect();
        assert!(reasons.contains(&"profit +130% on a year"), "{reasons:?}");
        assert!(
            reasons
                .iter()
                .any(|r| r.starts_with("Bagging/Receiving of orders")),
            "{reasons:?}"
        );
        let _ = std::fs::remove_dir_all(&app_state_dir);
    }

    /// The penny view (0.25): tradeable shares under ₹20 only, the safer list first, each with
    /// why it is or isn't on it, the small-cap cycle from the stored index closes, the study.
    #[tokio::test]
    async fn the_penny_view_lists_the_safer_list_first_with_the_cycle() {
        let dir = std::env::temp_dir().join(format!("gm-penny-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let day0 = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let days: Vec<chrono::NaiveDate> = (0..300).map(|i| day0 + chrono::Days::new(i)).collect();
        let moves = [-0.01, 0.0, 0.01];
        let series = |price: f64, value: f64| -> Vec<serde_json::Value> {
            (0..300)
                .map(|i| serde_json::json!([i, price, moves[i % 3], value]))
                .collect()
        };
        // Small caps fell from 100 to 60 over the last 100 days: the window is open.
        let indices: serde_json::Map<String, serde_json::Value> = days
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let sc = if i < 200 {
                    100.0
                } else {
                    100.0 - 0.4 * (i - 199) as f64
                };
                (d.to_string(), serde_json::json!([20000.0, sc]))
            })
            .collect();
        let store = serde_json::json!({
            "days": days, "holidays": [], "indices": indices,
            "series": {
                "SAFE": series(12.0, 5e6),       // a penny share on the safer list
                "CHEAP": series(3.0, 5e7),       // under ₹5.20: not safer, but traded more
                "THIN": series(10.0, 1e5),       // under ₹10 lakh a day: not listed
                "BIG": series(500.0, 1e9),       // not a penny share
            },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app, "/api/v1/universe?market=nse&view=penny").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let syms: Vec<&str> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(
            syms,
            ["SAFE", "CHEAP"],
            "safer first, then by traded value: {body}"
        );
        let p = &body["penny"];
        assert_eq!(p["checks"]["SAFE"]["safer"], true);
        assert!(
            p["checks"]["CHEAP"]["why_not"]
                .as_str()
                .unwrap()
                .starts_with("under ₹5.20")
        );
        assert_eq!(p["safer"], 1);
        assert_eq!(p["cycle"]["window_open"], true, "{p}");
        assert!(
            p["study"]["baskets_of_20"]["2020_23_rule_after_fall"]["median"]
                .as_f64()
                .unwrap()
                > 1.0
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The day trade's route (0.24) says its rule and the study behind it, and before a scan
    /// (or with no record kept) has no picks.
    #[tokio::test]
    async fn the_day_trade_route_says_its_rule_and_its_record() {
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app, "/api/v1/daytrade").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "before");
        assert_eq!(body["picks"], serde_json::json!([]));
        assert_eq!(body["rule"]["gap"], 0.02);
        assert_eq!(body["rule"]["entry"], "09:20");
        // The study's own result at 09:20 with the 1% stop: the numbers the card quotes.
        let s = &body["study"]["at_0920"];
        assert_eq!(s["stop"], 0.01, "{body}");
        assert!(
            s["trades"].as_u64().unwrap() > 100 && s["t"].as_f64().unwrap() < 2.0,
            "{s}"
        );
        assert_eq!(body["record"]["picks"], 0);
        // With a kept record: the last session's picks and the counts.
        let dir = std::env::temp_dir().join(format!("gm-daytrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let line = |date: &str, sym: &str, result: f64| {
            serde_json::json!({
                "date": date, "symbol": sym, "name": sym,
                "order": {"prev_close": 100.0, "first_trade": 97.5, "gap": -0.025, "entry": 98.0,
                          "stop": 97.02, "shares": 10, "amount": 980.0, "loss_at_stop": 11.0},
                "progress": {"price": 99.0, "low_since": 97.5, "result": result, "state": "closed"},
            })
            .to_string()
        };
        std::fs::write(
            dir.join("day_trades.jsonl"),
            [
                line("2026-12-07", "AAA", 0.01),
                line("2026-12-08", "BBB", -0.011),
                line("2026-12-08", "CCC", 0.004),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (_, body) = get_json(app, "/api/v1/daytrade").await;
        assert_eq!(body["record"]["picks"], 3);
        assert_eq!(body["record"]["since"], "2026-12-07");
        let picks: Vec<&str> = body["picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(picks, ["BBB", "CCC"], "{body}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn the_planner_parks_short_money_and_buys_whole_units() {
        let dir = std::env::temp_dir().join(format!("gm-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let day0 = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let days: Vec<chrono::NaiveDate> = (0..300).map(|i| day0 + chrono::Days::new(i)).collect();
        // Two ETFs with a week of day moves from -1.2% to +1.2%, repeating: no trend, real
        // swings, and a spread of 3-day results (two alternating moves made the typical result
        // a coin flip that depended on the seed).
        let moves = [-0.012, -0.006, -0.002, 0.0, 0.002, 0.006, 0.012];
        let series = |price: f64| -> Vec<serde_json::Value> {
            (0..300)
                .map(|i| serde_json::json!([i, price, moves[i % 7], 1e8]))
                .collect()
        };
        let old = series(200.0)[..100].to_vec();
        // NSE's full file for the ETFs: each day opens 0.5% under its close, low 1% under the
        // open, so a day trade from the open makes 0.5% a day before costs.
        let full = |close: f64| -> Vec<serde_json::Value> {
            (0..300)
                .map(|i| {
                    let open = close / 1.005;
                    serde_json::json!([i, open, close, open * 0.99, null])
                })
                .collect()
        };
        let store = serde_json::json!({
            "days": days, "holidays": [],
            "extra": { "NIFTYBEES": full(280.0), "RELIANCE": full(1300.0) },
            "series": {
                "NIFTYBEES": series(280.0), "GOLDBEES": series(110.0), "RELIANCE": series(1300.0),
                "SILVERBEES": series(140.0), "ITC": series(450.0),
                // A listing that stopped trading on its 100th day (as ZOMATO became ETERNAL).
                "OLDNAME": old,
            },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let funds = serde_json::json!({ "as_of": "2026-11-27", "items": [{
            "code": 1, "name": "Test Overnight Fund - Direct Growth", "category": "Debt Scheme - Overnight Fund",
            "nav": 1300.0, "date": "2026-11-27", "return_1m": 0.005, "return_3m": 0.016, "return_1y": 0.065,
            "use_for": "parking", "index": null,
        }]});
        std::fs::write(dir.join("funds.json"), funds.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        // With a profit goal the overnight fund can't reach, the pick changes or says why not.
        let (status, with_goal) =
            get_json(app.clone(), "/api/v1/plan?amount=10000&days=3&goal=150").await;
        assert_eq!(status, StatusCode::OK, "{with_goal}");
        let p = &with_goal["plan"];
        let picked = &p["options"][p["pick"].as_u64().unwrap() as usize];
        assert!(picked["goal_chance"].is_number(), "{p}");
        let why = p["why"].as_str().unwrap();
        assert!(
            why.contains("most likely to make +₹150") || why.contains("isn't realistic"),
            "{why}"
        );
        let (status, body) = get_json(app.clone(), "/api/v1/plan?amount=10000&days=3").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let plan = &body["plan"];
        let pick = plan["pick"].as_u64().unwrap() as usize;
        assert!(
            plan["options"][pick]["name"]
                .as_str()
                .unwrap()
                .starts_with("Park it"),
            "{plan}"
        );
        let names: Vec<&str> = plan["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["name"].as_str().unwrap())
            .collect();
        assert!(
            names.contains(&"All in the NIFTY 50 ETF")
                && names.contains(&"NIFTY and gold ETFs, equal risk")
                && names.contains(&"All in the silver ETF")
                && names.contains(&"NIFTY, gold and silver ETFs, equal risk"),
            "{names:?}"
        );
        for o in plan["options"].as_array().unwrap() {
            for b in o["bought"].as_array().unwrap() {
                if !b["symbol"].as_str().unwrap().starts_with("AMFI:") {
                    assert_eq!(b["units"].as_f64().unwrap().fract(), 0.0, "{b}");
                }
            }
            assert!(o["cash_left"].as_f64().unwrap() >= 0.0);
        }
        // A pick that no longer trades, or was never listed, is named and left out; it doesn't
        // cut the shared history to its old days. The sell-by date counts weekdays.
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/plan?amount=100000&days=21&picks=reliance,OLDNAME,NOPE",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let skipped: Vec<&str> = body["skipped_picks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["symbol"].as_str().unwrap())
            .collect();
        assert_eq!(skipped, ["OLDNAME", "NOPE"], "{body}");
        assert!(
            body["skipped_picks"][0]["why"]
                .as_str()
                .unwrap()
                .contains("no longer trades")
        );
        assert!(body["history_days"].as_u64().unwrap() > 200, "{body}");
        let names: Vec<&str> = body["plan"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["name"].as_str().unwrap())
            .collect();
        assert!(
            names.contains(&"Your picks (RELIANCE), equal risk"),
            "{names:?}"
        );
        // Every share held shows today's lean (0.22), and any momentum share leans Buy now.
        let leans = body["leans"].as_object().unwrap();
        assert!(leans["RELIANCE"]["action"].is_string(), "{body}");
        assert!(leans["RELIANCE"]["spark"].as_array().unwrap().len() > 1);
        for o in body["plan"]["options"].as_array().unwrap() {
            if o["name"].as_str().unwrap().starts_with("Momentum") {
                for b in o["bought"].as_array().unwrap() {
                    let sym = b["symbol"].as_str().unwrap();
                    if !sym.starts_with("AMFI:") {
                        assert_eq!(leans[sym]["action"], "buy_now", "{sym}");
                    }
                }
            }
        }
        // The store's last day is 2024-10-26 (a Saturday in this fixture): 21 weekdays on.
        assert_eq!(body["sell_by"], "2024-11-25");
        // 0.23: the pick's fan ends at its outcome, and "how" says why, step by step.
        let pick = &body["plan"]["options"][body["plan"]["pick"].as_u64().unwrap() as usize];
        let fan = body["fan"].as_array().unwrap();
        assert_eq!(fan.len(), 21);
        assert_eq!(fan[20]["p"][2], pick["median"], "{body}");
        assert_eq!(body["how"].as_array().unwrap().len(), 5);
        // Only the pools asked for (cash is always there to fall back on).
        let (status, body) =
            get_json(app.clone(), "/api/v1/plan?amount=100000&days=21&pools=etfs").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for o in body["plan"]["options"].as_array().unwrap() {
            let n = o["name"].as_str().unwrap();
            assert!(n.starts_with("Park it") || n.contains("ETF"), "{n}");
        }
        assert_eq!(body["pools"], serde_json::json!(["cash", "etfs"]));
        // Your own weights for your picks are kept.
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/plan?amount=100000&days=21&pools=picks&picks=RELIANCE,ITC&weights=RELIANCE:75,ITC:25",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mine = body["plan"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| {
                o["name"]
                    .as_str()
                    .unwrap()
                    .starts_with("Your picks at your weights")
            })
            .unwrap_or_else(|| panic!("{body}"));
        let amt = |sym: &str| {
            mine["bought"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["symbol"] == sym)
                .unwrap()["amount"]
                .as_f64()
                .unwrap()
        };
        let share = amt("RELIANCE") / (amt("RELIANCE") + amt("ITC"));
        assert!((share - 0.75).abs() < 0.02, "{share}");
        // A day trade: open to close on the full file's days, no fan, the evidence beside it.
        // ETFs sit it out (their official open is biased) and say why; ETFs alone leave nothing.
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/plan?amount=100000&days=1&intraday=true&pools=etfs&max_loss=5000",
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body["error"].as_str().unwrap().contains("pre-open auction"),
            "{body}"
        );
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/plan?amount=100000&days=1&intraday=true&pools=picks&picks=RELIANCE,NIFTYBEES&max_loss=5000",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["intraday"], true);
        assert!(
            body["fan"].is_null() && body["evidence"].is_string(),
            "{body}"
        );
        let nifty = body["plan"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == "Your picks (RELIANCE), equal risk")
            .unwrap_or_else(|| panic!("{body}"));
        assert!(
            body["skipped_picks"].to_string().contains("NIFTYBEES"),
            "{body}"
        );
        // 0.5% a day on what was bought, less 0.126% costs.
        let spent = nifty["bought"][0]["amount"].as_f64().unwrap();
        let want = spent * 0.005 - spent * 0.00126;
        assert!(
            (nifty["median"].as_f64().unwrap() - want).abs() < 1.0,
            "{nifty}"
        );
        assert_eq!(body["history_days"], 300);
        // Bad input is refused plainly.
        let (status, _) = get_json(app, "/api/v1/plan?amount=10&days=3").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_saved_brief_is_served_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("gm-brief-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let saved = serde_json::json!({
            "as_of": chrono::Utc::now(),
            "writer": "template",
            "note": null,
            "lead": "Saved lead.",
            "sections": [{ "title": "Buy now", "bullets": ["Saved before the restart."] }],
            "facts_key": 1,
        });
        std::fs::write(dir.join("brief.json"), saved.to_string()).unwrap();
        let app = build_app(ApiConfig {
            // No Yahoo at all: answering must not need a scan.
            yahoo_base_url: Some("http://127.0.0.1:9".into()),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let started = std::time::Instant::now();
        let (status, body) = get_json(app, "/api/v1/brief").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            body["sections"][0]["bullets"][0],
            "Saved before the restart."
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    async fn llm_news_app(fail: bool) -> Router {
        build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            yahoo_stream_url: Some(stream_stub().await),
            gdelt_base_url: Some(gdelt_stub(true).await),
            news_base_url: Some(news_stub(false).await),
            llm: Some(gm_integrations::llm::LlmConfig {
                base_url: llm_stub(fail).await,
                model: "stub-model".into(),
                api_key: Some("k".into()),
                pace: std::time::Duration::ZERO,
            }),
            ..ApiConfig::default()
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn a_configured_model_reads_the_news_and_falls_back_when_it_fails() {
        // The first request is answered at once by the built-in reader while the model reads
        // in the background; later requests carry the model's readings.
        let app = llm_news_app(false).await;
        let mut body = serde_json::Value::Null;
        for _ in 0..50 {
            let (status, b) = get_json(app.clone(), "/api/v1/news?symbol=RELIANCE.NS").await;
            assert_eq!(status, StatusCode::OK, "{b}");
            body = b;
            if body["articles"][0]["reading"]["reader"] == "stub-model" {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert_eq!(body["reader"], "stub-model");
        let first = &body["articles"][0]["reading"];
        assert_eq!(
            (first["kind"].as_str(), first["reader"].as_str()),
            (Some("legal"), Some("stub-model"))
        );

        let (status, body) =
            get_json(llm_news_app(true).await, "/api/v1/news?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // The model failed: every headline was still read, by the built-in reader.
        assert!(
            body["articles"]
                .as_array()
                .unwrap()
                .iter()
                .all(|a| a["reading"]["reader"] == "built-in")
        );
    }

    #[tokio::test]
    async fn news_survives_a_failed_source_and_503s_only_when_all_fail() {
        let (status, body) = get_json(
            news_app(true, true).await,
            "/api/v1/news?symbol=RELIANCE.NS",
        )
        .await;
        // Google answered a block page and GDELT a rate limit; ET and Mint still worked.
        assert_eq!(status, StatusCode::OK, "{body}");
        let google = body["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "Google News")
            .unwrap()
            .clone();
        assert_eq!(google["ok"], false);
        assert!(
            google["error"]
                .as_str()
                .unwrap()
                .contains("unusual traffic"),
            "{google}"
        );

        // Every source down: a 503 that carries each reason.
        let app = build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(false).await),
            yahoo_stream_url: Some(stream_stub().await),
            gdelt_base_url: Some(gdelt_stub(true).await),
            news_base_url: Some("http://127.0.0.1:9".to_string()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let (status, body) = get_json(app.clone(), "/api/v1/news?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("one every 5 seconds"),
            "{body}"
        );
        // After a refusal GDELT is skipped for a while instead of being asked again (and
        // paced) on every request.
        let started = std::time::Instant::now();
        let (_, body) = get_json(app, "/api/v1/news?symbol=RELIANCE.NS").await;
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains("gdelt skipped for"),
            "{body}"
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }

    /// The Setup check: a checklist with its numbers, a size that keeps the stop's loss within
    /// the risk, the no-edge odds, the study's record, and never a call.
    #[tokio::test]
    async fn the_setup_check_sizes_from_the_stop_and_makes_no_call() {
        let app = market_app(false, None).await;
        let (status, body) = get_json(
            app.clone(),
            "/api/v1/setup?symbol=RELIANCE.NS&capital=1000000&target=3",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (price, stop) = (
            body["price"].as_f64().unwrap(),
            body["stop"].as_f64().unwrap(),
        );
        assert!(stop < price && stop >= price * 0.96 - 1e-9, "{body}");
        let risk = body["risk"].as_f64().unwrap();
        assert!([0.006, 0.0025].contains(&risk), "the book's rule: {risk}");
        let loss = body["position"]["loss_at_stop"].as_f64().unwrap();
        assert!(loss <= 1_000_000.0 * risk + 1e-6 && loss > 0.0, "{body}");
        assert!((body["no_edge_win"].as_f64().unwrap() - 0.25).abs() < 1e-12);
        assert_eq!(body["record"]["exit"], "1:3", "{body}");
        assert!(body["verdict"].as_str().unwrap().starts_with("No call"));
        let (status, _) = get_json(app, "/api/v1/setup?symbol=RELIANCE.NS&capital=0").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    async fn market_app(fail: bool, access_token: Option<&str>) -> Router {
        build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(fail).await),
            yahoo_stream_url: Some(stream_stub().await),
            // No network in tests: every news source fails fast, so advice ignores news.
            gdelt_base_url: Some(gdelt_stub(true).await),
            news_base_url: Some("http://127.0.0.1:9".to_string()),
            access_token: access_token.map(str::to_string),
            ..ApiConfig::default()
        })
        .await
        .unwrap()
    }

    /// NSE's daily files for RELIANCE in the data folder: the stub's last 25 closes, one of them
    /// ₹10 off; then /bars cross-checks against them, and serves them when Yahoo fails.
    #[tokio::test]
    async fn bars_cross_check_nse_closes_and_fall_back_to_them_when_yahoo_fails() {
        let (_, body) = get_json(
            market_app(false, None).await,
            "/api/v1/bars?symbol=RELIANCE.NS&range=1y",
        )
        .await;
        let bars = body["chart"]["bars"].as_array().unwrap();
        let last: Vec<&Value> = bars[bars.len() - 25..].iter().collect();
        let days: Vec<&str> = last.iter().map(|b| b["date"].as_str().unwrap()).collect();
        let off = 20;
        let series: Vec<Value> = last
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let close = b["close"].as_f64().unwrap() + if i == off { 10.0 } else { 0.0 };
                serde_json::json!([i, close, 0.0, close * 1e6])
            })
            .collect();
        let dir = std::env::temp_dir().join(format!("gm-nse-bars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("exchange.json"),
            serde_json::json!({ "days": days, "holidays": [], "series": { "RELIANCE": series }, "names": {} }).to_string(),
        )
        .unwrap();
        let app = |fail: bool| {
            let dir = dir.clone();
            async move {
                build_app(ApiConfig {
                    yahoo_base_url: Some(yahoo_stub(fail).await),
                    yahoo_stream_url: Some(stream_stub().await),
                    gdelt_base_url: Some(gdelt_stub(true).await),
                    news_base_url: Some("http://127.0.0.1:9".to_string()),
                    data_dir: Some(dir),
                    ..ApiConfig::default()
                })
                .await
                .unwrap()
            }
        };

        let (status, body) =
            get_json(app(false).await, "/api/v1/bars?symbol=RELIANCE.NS&range=1y").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let check = &body["nse_cross_check"];
        assert_eq!(
            check["compared"].as_u64().unwrap() + check["skipped"].as_u64().unwrap(),
            20,
            "{check}"
        );
        let mismatches = check["mismatches"].as_array().unwrap();
        assert_eq!(mismatches.len(), 1, "{check}");
        assert_eq!(mismatches[0]["date"], days[off]);
        assert!(
            body["quality"]["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w
                    .as_str()
                    .unwrap()
                    .contains("differ from NSE's own daily file")),
            "{}",
            body["quality"]
        );

        // Yahoo down: a month is served from NSE's files, marked as such; a year is not.
        let (status, body) =
            get_json(app(true).await, "/api/v1/bars?symbol=RELIANCE.NS&range=1mo").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["source"], "nse_bhavcopy");
        assert_eq!(body["chart"]["bars"].as_array().unwrap().len(), 21);
        assert_eq!(body["chart"]["bars"][20]["date"], days[24]);
        assert!(
            body["note"]
                .as_str()
                .unwrap()
                .contains("NSE's own daily closes")
        );
        let (status, _) =
            get_json(app(true).await, "/api/v1/bars?symbol=RELIANCE.NS&range=1y").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        let (status, _) = get_json(app(true).await, "/api/v1/bars?symbol=AAPL&range=1mo").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn pasted_holdings_get_portfolio_risk_and_nothing_is_stored() {
        let app = market_app(false, None).await;
        let (status, body) = json_request(
            app.clone(),
            "POST",
            "/api/v1/portfolio/analyze",
            serde_json::json!({ "holdings": [
                { "symbol": "reliance.ns", "quantity": 10 },
                { "symbol": "^NSEI", "quantity": 1 },
            ]}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["stored"], false);
        let holdings = body["holdings"].as_array().unwrap();
        assert_eq!(holdings[0]["symbol"], "RELIANCE.NS");
        let v0 = holdings[0]["price"].as_f64().unwrap() * 10.0;
        assert!((holdings[0]["value_inr"].as_f64().unwrap() - v0).abs() < 1e-9);
        let p = &body["portfolio"];
        let shares: f64 = p["contributions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["risk_share"].as_f64().unwrap())
            .sum();
        assert!((shares - 1.0).abs() < 1e-9, "{shares}");
        assert!(p["vol_annual"].as_f64().unwrap() > 0.0);
        // 0.23 (#251): the correlation grid and the hedge against NIFTY.
        assert_eq!(p["correlation"].as_array().unwrap().len(), 2);
        let h = &body["hedge"];
        let beta = h["beta"].as_f64().unwrap();
        let value = p["value"].as_f64().unwrap();
        assert!(
            (h["notional"].as_f64().unwrap() - beta * value).abs() < 1e-6 * value,
            "{h}"
        );
        assert!(
            (0.0..=1.0).contains(&h["r_squared"].as_f64().unwrap()),
            "{h}"
        );
        assert!(
            p["risk"]["var_es"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["method"] == "historical")
        );
        // Bad input says why.
        for (holdings, says) in [
            (serde_json::json!([]), "1 to 10 holdings"),
            (
                serde_json::json!([{ "symbol": "RELIANCE.NS", "quantity": 0 }]),
                "above 0",
            ),
            (
                serde_json::json!([{ "symbol": "NOPE", "quantity": 1 }]),
                "NOPE: no price history",
            ),
        ] {
            let (status, body) = json_request(
                app.clone(),
                "POST",
                "/api/v1/portfolio/analyze",
                serde_json::json!({ "holdings": holdings }),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
            assert!(body.to_string().contains(says), "{body}");
        }
    }

    #[tokio::test]
    async fn bars_return_adjusted_history_with_quality_report() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/bars?symbol=RELIANCE.NS&range=1y",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let bars = body["chart"]["bars"].as_array().unwrap();
        assert_eq!(bars.len(), 248);
        assert!(bars.iter().all(|b| b["adj_close"].as_f64().unwrap() > 0.0));
        assert_eq!(body["chart"]["source"], "yahoo-chart-v8");
        assert!(body["chart"]["fetched_at"].is_string());
        assert_eq!(body["chart"]["corporate_actions"][0]["kind"], "dividend");
        assert_eq!(body["quality"]["passed"], true);
        assert_eq!(body["quality"]["n_bars"], 248);
        assert_eq!(body["quality"]["missing_days"], serde_json::json!([]));
        assert_eq!(body["quality"]["is_stale"], false);
    }

    #[tokio::test]
    async fn fundamentals_come_by_period_with_their_source() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/fundamentals?symbol=RELIANCE.NS",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["currency"], "INR");
        assert_eq!(body["annual"].as_array().unwrap().len(), 4);
        assert_eq!(body["annual"][3]["end"], "2026-03-31");
        assert_eq!(body["annual"][3]["values"]["NetIncome"], 807_750_000_000.0);
        assert!(body["source"].as_str().unwrap().contains("Yahoo"));
        assert!(body["fetched_at"].is_string());
        let roe = body["quality"][3]["ratios"]["roe"].as_f64().unwrap();
        assert!((roe - 0.092_46).abs() < 1e-4, "{roe}");
    }

    #[tokio::test]
    async fn quote_returns_delayed_last_price_and_market_state() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/quote?symbol=reliance.ns",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["quote"]["symbol"], "RELIANCE.NS");
        assert_eq!(body["quote"]["currency"], "INR");
        assert!(body["quote"]["last_price"].as_f64().unwrap() > 0.0);
        assert_eq!(body["quote"]["market_open"], false);
        // A closed market is neither live nor behind.
        assert_eq!(body["delayed"], false);
        assert!(body["behind_secs"].is_null());
    }

    #[tokio::test]
    async fn intraday_returns_minute_points_and_rejects_bad_ranges() {
        let app = market_app(false, None).await;
        let (status, body) = get_json(app.clone(), "/api/v1/intraday?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let chart = &body["chart"];
        assert_eq!(chart["interval"], "1m");
        assert_eq!(chart["points"].as_array().unwrap().len(), 362);
        assert!((chart["previous_close"].as_f64().unwrap() - 1373.9).abs() < 1e-9);
        assert_eq!(chart["source"], "yahoo-chart-v8");
        assert!(chart["fetched_at"].is_string());

        let (status, body) =
            get_json(app.clone(), "/api/v1/intraday?symbol=RELIANCE.NS&range=1y").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
        let (status, body) = get_json(app, "/api/v1/intraday?symbol=NOPE.NS").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }

    #[tokio::test]
    async fn unknown_symbol_is_404_and_upstream_failure_is_503() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/quote?symbol=NOPE.NS",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

        let failing = market_app(true, None).await;
        let (status, body) = get_json(failing.clone(), "/api/v1/bars?symbol=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert!(body["error"].as_str().unwrap().contains("500"));
        let (status, _) = get_json(failing, "/api/v1/instruments/search?q=nifty").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    /// Typing answers from the lists kept here, even with Yahoo down (0.27).
    #[tokio::test]
    async fn quick_search_answers_from_local_lists_without_yahoo() {
        let dir = std::env::temp_dir().join(format!("gm-quick-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = serde_json::json!({
            "days": ["2026-11-27"], "holidays": [],
            "series": { "RELIANCE": [[0, 1382.6, 0.001, 1e9]], "RELINFRA": [[0, 300.0, 0.0, 1e8]] },
            "names": { "RELIANCE": "RELIANCE INDUSTRIES LTD", "RELINFRA": "RELIANCE INFRASTRUCTURE LTD" },
        });
        std::fs::write(dir.join("exchange.json"), store.to_string()).unwrap();
        let app = build_app(ApiConfig {
            yahoo_base_url: Some(yahoo_stub(true).await),
            data_dir: Some(dir.clone()),
            ..ApiConfig::default()
        })
        .await
        .unwrap();
        let symbols = |body: &serde_json::Value| -> Vec<String> {
            body["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["symbol"].as_str().unwrap().to_string())
                .collect()
        };
        let (status, body) =
            get_json(app.clone(), "/api/v1/instruments/search?q=reli&quick=true").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let found = symbols(&body);
        assert_eq!(found[..2], ["RELIANCE.NS", "RELINFRA.NS"], "{found:?}");
        let (_, body) = get_json(app.clone(), "/api/v1/instruments/search?q=AAPL&quick=true").await;
        assert_eq!(symbols(&body)[0], "AAPL");
        let (_, body) = get_json(app.clone(), "/api/v1/instruments/search?q=gold&quick=true").await;
        assert!(symbols(&body).contains(&"GC=F".to_string()), "{body}");
        let (_, body) = get_json(
            app,
            "/api/v1/instruments/search?q=apple&quick=true&country=India",
        )
        .await;
        assert!(symbols(&body).is_empty(), "{body}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn search_filters_by_country_and_exchange_and_finds_bse_twins() {
        let app = market_app(false, None).await;
        let (status, body) = get_json(app.clone(), "/api/v1/instruments/search?q=reliance").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let symbols: Vec<_> = body["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["symbol"].as_str().unwrap().to_string())
            .collect();
        // Yahoo returned NSE only; the BSE twin was checked against the quote endpoint and
        // added, while twins that don't exist (the stub 404s them) were dropped.
        assert!(symbols.contains(&"RELIANCE.BO".to_string()), "{symbols:?}");
        assert!(!symbols.contains(&"RPOWER.BO".to_string()), "{symbols:?}");
        let markets = body["markets"].as_array().unwrap();
        assert!(
            markets
                .iter()
                .any(|m| m["exchange"] == "BSE" && m["country"] == "India")
        );

        let (_, bse) = get_json(
            app.clone(),
            "/api/v1/instruments/search?q=reliance&country=india&exchange=BSE",
        )
        .await;
        let bse = bse["results"].as_array().unwrap();
        assert!(
            !bse.is_empty() && bse.iter().all(|r| r["exchange"] == "BSE"),
            "{bse:?}"
        );

        // A typed exact ticker is resolved even if name search would not find it.
        let (_, typed) = get_json(app.clone(), "/api/v1/instruments/search?q=RELIANCE.BO").await;
        assert!(
            typed["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["symbol"] == "RELIANCE.BO")
        );

        // Another country: India's listings are filtered out, US ones kept.
        let (_, us) = get_json(app, "/api/v1/instruments/search?q=nifty&country=USA").await;
        let us = us["results"].as_array().unwrap();
        assert!(
            !us.is_empty() && us.iter().all(|r| r["country"] == "USA"),
            "{us:?}"
        );
    }

    #[tokio::test]
    async fn search_covers_every_exchange() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/instruments/search?q=nifty",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let results = body["results"].as_array().unwrap();
        assert!(!results.is_empty());
        // Global search: a US-listed NIFTY ETF is a valid hit alongside NSE listings.
        assert!(results.iter().any(|r| r["symbol"] == "NFTY"));
    }

    #[tokio::test]
    async fn market_data_is_behind_the_access_gate() {
        let app = market_app(false, Some("beta-secret")).await;
        let (status, _) = status_of(
            app.clone(),
            get_req("/api/v1/quote?symbol=RELIANCE.NS")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = status_of(
            app,
            get_req("/api/v1/quote?symbol=RELIANCE.NS")
                .header("authorization", "Bearer beta-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn stream_rejects_bad_symbol_lists() {
        let too_many = (0..21)
            .map(|i| format!("S{i}.NS"))
            .collect::<Vec<_>>()
            .join(",");
        for uri in [
            "/api/v1/stream?symbols=".to_string(),
            "/api/v1/stream?symbols=..%2Fetc".to_string(),
            format!("/api/v1/stream?symbols={too_many}"),
        ] {
            let (status, payload) = get_json(app().await, &uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {payload}");
        }
    }

    #[tokio::test]
    async fn stream_relays_decoded_ticks_and_survives_upstream_reconnects() {
        use futures_util::StreamExt;
        let response = market_app(false, None)
            .await
            .oneshot(
                get_req("/api/v1/stream?symbols=ETH-USD")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let mut body = response.into_body().into_data_stream();
        let mut text = String::new();
        // The stub hangs up after each replay, so a second tick proves the reconnect (~1 s backoff).
        let read = async {
            while text.matches("event: tick").count() < 2 {
                let chunk = body.next().await.unwrap().unwrap();
                text.push_str(std::str::from_utf8(&chunk).unwrap());
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(10), read)
            .await
            .expect("two ticks within 10 s");
        let first = text.lines().find_map(|l| l.strip_prefix("data: ")).unwrap();
        let tick: Value = serde_json::from_str(first).unwrap();
        assert_eq!(tick["symbol"], "ETH-USD");
        assert!(tick["price"].as_f64().unwrap() > 1000.0);
        assert_eq!(tick["source"], "yahoo-streamer");
        assert!(
            !text.contains("EURUSD"),
            "unsubscribed symbols are filtered out"
        );
    }

    /// With no model the app keeps its own wording; a model that invents a number is ignored;
    /// oversized facts are refused.
    #[tokio::test]
    async fn explanations_fall_back_to_the_apps_own_words() {
        let ask = serde_json::json!({ "section": "the answer", "facts": { "low": "−₹272" } });
        let (status, body) =
            json_request(app().await, "POST", "/api/v1/explain", ask.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(
            body["text"].is_null() && body["writer"] == "template",
            "{body}"
        );
        // The stub model answers with numbers that aren't in the facts.
        let (_, body) =
            json_request(llm_news_app(false).await, "POST", "/api/v1/explain", ask).await;
        assert!(body["text"].is_null(), "{body}");
        assert_eq!(body["note"], "the model's wording didn't check out");
        let big = serde_json::json!({ "section": "x", "facts": "9".repeat(9_000) });
        let (status, _) = json_request(app().await, "POST", "/api/v1/explain", big).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// "Is it working?" names every source and, once a tick has come in, when the stream last
    /// delivered; it sits behind the access gate like the data it describes.
    #[tokio::test]
    async fn the_status_page_says_when_each_source_last_worked() {
        let app = market_app(false, None).await;
        let mut body = Value::Null;
        for _ in 0..100 {
            let _ = get_json(app.clone(), "/api/v1/live?symbols=ETH-USD").await;
            let (status, b) = get_json(app.clone(), "/api/v1/health/detail").await;
            assert_eq!(status, StatusCode::OK, "{b}");
            body = b;
            if body["sources"][0]["last_ok"].is_string() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let names: Vec<&str> = body["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), 6, "{names:?}");
        assert!(names[0].starts_with("Live prices"));
        assert!(body["sources"][0]["last_ok"].is_string(), "{body}");
        assert!(names.iter().any(|n| n.contains("Gemini")));
        let (status, _) = status_of(
            gated_app().await,
            get_req("/api/v1/health/detail")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    /// A page of symbols gets its latest ticks in one cheap request: the first ask subscribes,
    /// later asks carry the tick; too many symbols is a 400.
    #[tokio::test]
    async fn a_page_of_symbols_gets_its_latest_ticks() {
        let app = market_app(false, None).await;
        let mut tick = Value::Null;
        for _ in 0..100 {
            let (status, body) =
                get_json(app.clone(), "/api/v1/live?symbols=ETH-USD,RELIANCE.NS").await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert!(
                body["ticks"].get("RELIANCE.NS").is_some(),
                "every asked symbol is answered"
            );
            if !body["ticks"]["ETH-USD"].is_null() {
                tick = body["ticks"]["ETH-USD"].clone();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert!(tick["price"].as_f64().unwrap() > 1000.0, "{tick}");
        assert!(tick["at"].is_string());
        let many = (0..51)
            .map(|i| format!("S{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let (status, _) = get_json(app, &format!("/api/v1/live?symbols={many}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    /// A quote carries the live stream's latest tick, not the minute-old chart: the first
    /// request subscribes the symbol, and once a tick has arrived the next quote shows it.
    #[tokio::test]
    async fn a_quote_carries_the_latest_streamed_tick() {
        let app = market_app(false, None).await;
        let (status, first) = get_json(app.clone(), "/api/v1/quote?symbol=ETH-USD").await;
        assert_eq!(status, StatusCode::OK, "{first}");
        let chart_price = first["quote"]["last_price"].as_f64().unwrap();
        let mut live = Value::Null;
        for _ in 0..100 {
            let (_, q) = get_json(app.clone(), "/api/v1/quote?symbol=ETH-USD").await;
            if q["source"] == "yahoo stream" {
                live = q;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        assert_eq!(
            live["source"], "yahoo stream",
            "no streamed tick within 10 s"
        );
        assert_eq!(live["delayed"], false);
        let price = live["quote"]["last_price"].as_f64().unwrap();
        assert!(
            price > 1000.0 && price != chart_price,
            "{price} vs chart {chart_price}"
        );
    }

    /// Regression: gm-api links both rustls backends; without an explicit provider the first
    /// wss:// handshake to Yahoo panicked and killed the live stream.
    #[test]
    fn tls_client_config_builds_with_every_linked_backend() {
        gm_integrations::yahoo_stream::install_crypto_provider();
        let _ = rustls::ClientConfig::builder()
            .with_root_certificates(rustls::RootCertStore::empty())
            .with_no_client_auth();
    }

    // ---- /api/v1/analyze --------------------------------------------------------------------

    #[tokio::test]
    async fn analyze_reports_on_any_symbol_with_auto_benchmark_and_provenance() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/analyze?symbol=RELIANCE.NS&range=1y",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let report = &body["report"];
        assert_eq!(report["symbol"], "RELIANCE.NS");
        assert_eq!(report["n_returns"], 247);
        // Priced in rupees: no rupee view.
        assert!(body["rupees"].is_null(), "{}", body["rupees"]);
        // A share: NSE delivery costs, no "how to hold it" line.
        assert_eq!(body["asset"]["class"], "share", "{}", body["asset"]);
        assert_eq!(body["asset"]["costs"]["rate"], 0.0025);
        assert!(body["asset"]["route"].is_null());
        assert!(report["distribution"]["vol_annual"].as_f64().unwrap() > 0.0);
        assert!(report["predictability"]["ljung_box_returns"]["p_value"].is_number());
        assert!(!report["findings"].as_array().unwrap().is_empty());
        // Plain words: three answers and an action, never a bare "Hold".
        assert_eq!(
            body["plain"]["answers"].as_array().unwrap().len(),
            3,
            "{body}"
        );
        assert_ne!(body["plain"]["headline"], "Hold");
        // 247 returns is below GARCH's 250 minimum: EWMA and GBM only, said plainly.
        assert!(report["volatility"]["garch"].is_null());
        assert!(
            report["validation"].is_null(),
            "1y is too short to validate"
        );
        // No GARCH on 247 returns: GBM plus the bootstrap of the stock's own history.
        let models: Vec<_> = report["projections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["model"].as_str().unwrap())
            .collect();
        assert_eq!(models, ["gbm", "bootstrap"]);
        assert_eq!(
            report["projections"][0]["fan"].as_array().unwrap().len(),
            63
        );
        // Home-market benchmark chosen automatically; the stub serves identical data, so beta = 1.
        assert_eq!(body["benchmark"]["symbol"], "^NSEI");
        assert_eq!(body["benchmark"]["selection"], "auto");
        assert_eq!(body["benchmark"]["used"], true);
        assert!((report["benchmark"]["beta"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(body["data"]["tradingview_symbol"], "NSE:RELIANCE");
        assert_eq!(body["data"]["quality"]["passed"], true);
        assert_eq!(body["data"]["source"], "yahoo-chart-v8");

        // Trading rules run on 10 years of real RELIANCE closes; advice always comes with reasons.
        let signals = &body["signals"];
        assert!(signals["n_days"].as_u64().unwrap() > 2400, "{signals}");
        let ids: Vec<_> = signals["signals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        assert!(
            ids.contains(&"trend_200d") && ids.contains(&"pressure_obv"),
            "{ids:?}"
        );
        let advice = &body["advice"];
        assert!(["buy", "sell", "hold"].contains(&advice["stance"].as_str().unwrap()));
        assert_eq!(advice["reasons"].as_array().unwrap().len(), ids.len());
        assert!(body["signals_note"].is_null());
        // No news source answered: no vote, and the rules' advice stands on its own.
        assert!(body["news_vote"].is_null());
        assert!(advice["news_headlines"].as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn today_scans_the_universe_and_reports_each_instrument() {
        let app = market_app(false, None).await;
        let (status, body) = get_json(app.clone(), "/api/v1/today?extra=RELIANCE.NS").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let items = body["items"].as_array().unwrap();
        // NIFTY 50 and 22 other assets (0.18 adds currencies, metals and energy); RELIANCE.NS
        // is already in, so not added twice.
        assert_eq!(items.len(), 72);
        let reliance = items.iter().find(|i| i["symbol"] == "RELIANCE.NS").unwrap();
        assert_eq!(reliance["group"], "NIFTY 50");
        assert!(
            reliance["prob_gain_3m"].as_f64().unwrap() > 0.0,
            "{reliance}"
        );
        assert!(reliance["advice"]["stance"].is_string(), "{reliance}");
        // The lean (0.20): an action, its record, never passed off as proven by default.
        let lean = &reliance["lean"];
        assert!(lean["action"].is_string(), "{lean}");
        assert!(
            lean["proven"] == true
                || lean["headline"]
                    .as_str()
                    .unwrap()
                    .contains("Not a proven edge"),
            "{lean}"
        );
        // When to sell (0.23): a stop under the price, and a sell-by date 21 weekdays on.
        let exit = &lean["exit"];
        let price = lean["todo"]["buy_near"].as_f64().unwrap();
        let stop = exit["stop"].as_f64().unwrap();
        assert!(stop < price && stop >= price * 0.96 - 1e-9, "{exit}");
        let sell_by: chrono::NaiveDate =
            serde_json::from_value(exit["sell_by"].clone()).expect("sell_by");
        assert!(
            sell_by > chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap(),
            "{exit}"
        );
        assert_eq!(
            reliance["spark"].as_array().unwrap().len(),
            crate::lean::SPARK_DAYS
        );
        // Instruments the stub doesn't know are reported, not dropped.
        assert!(items.iter().any(|i| i["error"].is_string()));
        assert!(
            body["notice"]
                .as_str()
                .unwrap()
                .contains("Not SEBI-registered")
        );
        // Cached: the second scan is instant and identical.
        let (_, again) = get_json(app.clone(), "/api/v1/today?extra=RELIANCE.NS").await;
        assert_eq!(
            reliance,
            again["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["symbol"] == "RELIANCE.NS")
                .unwrap()
        );
        let (status, _) = get_json(app.clone(), "/api/v1/today?extra=bad%20symbol").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let many = (0..21)
            .map(|i| format!("X{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let (status, _) = get_json(app, &format!("/api/v1/today?extra={many}")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn live_projection_starts_at_the_live_price_and_rejects_nonsense() {
        let app = market_app(false, None).await;
        let (_, base) = get_json(app.clone(), "/api/v1/bars?symbol=RELIANCE.NS&range=10y").await;
        let bars = base["chart"]["bars"].as_array().unwrap();
        let last = bars.last().unwrap()["adj_close"].as_f64().unwrap();
        let live = last * 1.03;
        let (status, body) = get_json(
            app.clone(),
            &format!("/api/v1/projection?symbol=RELIANCE.NS&price={live}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["last_close"].as_f64().unwrap(), last);
        let projections = body["projections"].as_array().unwrap();
        let models: Vec<_> = projections
            .iter()
            .map(|p| p["model"].as_str().unwrap())
            .collect();
        assert_eq!(models, ["gbm", "garch_t", "bootstrap", "filtered"]);
        // Today's regime is named with its record; with no period asked for, nothing tested
        // applies, so the plain replay leads and nothing is tilted.
        assert!(
            ["uptrend", "downtrend"].contains(&body["regime"]["state"].as_str().unwrap()),
            "{}",
            body["regime"]
        );
        assert_eq!(body["chart_model"], "bootstrap");
        assert!(body["regime"]["check"].is_null());
        let band = projections[2]["likely_band"].as_array().unwrap();
        assert!(band[0].as_f64().unwrap() < band[1].as_f64().unwrap());
        // Day-1 median sits near the live price, not yesterday's close.
        let median = projections[2]["fan"][0]["price"][2].as_f64().unwrap();
        assert!((median / live - 1.0).abs() < 0.01, "{median} vs {live}");
        assert_eq!(projections[2]["typical_path"].as_array().unwrap().len(), 63);
        // Same price twice: identical (cached fit, seeded draws).
        let (_, again) = get_json(
            app.clone(),
            &format!("/api/v1/projection?symbol=RELIANCE.NS&price={live}"),
        )
        .await;
        assert_eq!(body["projections"], again["projections"]);
        for bad in ["0", "-5", "NaN", &format!("{}", last * 3.0)] {
            let (status, _) = get_json(
                app.clone(),
                &format!("/api/v1/projection?symbol=RELIANCE.NS&price={bad}"),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "price={bad}");
        }
    }

    #[tokio::test]
    async fn futures_chart_fans_reach_five_years_with_a_seed_from_the_data() {
        let app = market_app(false, None).await;
        let (_, base) = get_json(app.clone(), "/api/v1/bars?symbol=RELIANCE.NS&range=10y").await;
        let last = base["chart"]["bars"].as_array().unwrap().last().unwrap()["adj_close"]
            .as_f64()
            .unwrap();
        let url = |price: f64, extra: &str| {
            format!("/api/v1/projection?symbol=RELIANCE.NS&price={price}&days=1250{extra}")
        };
        let (status, body) = get_json(app.clone(), &url(last, "")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body["history_days"].as_u64().unwrap() > 0);
        // A single stock takes its home index's growth.
        assert_ne!(body["drift_from"], "own history", "{}", body["drift_from"]);
        // What the "how it's made" panel quotes: the span used and the growth as a yearly rate
        // (the fixture is the index's 10 years under its own name, so its own mean).
        let closes: Vec<f64> = base["chart"]["bars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["adj_close"].as_f64().unwrap())
            .collect();
        let mean = (closes[closes.len() - 1] / closes[0]).ln() / (closes.len() - 1) as f64;
        assert!(
            (body["drift_annual"].as_f64().unwrap() - 252.0 * mean).abs() < 1e-9,
            "{body}"
        );
        assert_eq!(body["first_date"], base["chart"]["bars"][0]["date"]);
        let boot = &body["projections"][2];
        let fan = boot["fan"].as_array().unwrap();
        // Thinned for drawing, but it still ends on day 1,250.
        assert!(fan.len() <= CHART_POINTS, "{}", fan.len());
        assert_eq!(fan.last().unwrap()["day"], 1250);
        let names: Vec<_> = boot["highlights"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["bad", "typical", "good"]);
        for h in boot["highlights"].as_array().unwrap() {
            assert_eq!(h["path"].as_array().unwrap().len(), fan.len());
        }
        assert!(boot["chance_error"].as_f64().unwrap() > 0.0);
        // The same data gives the same answer; a new price gives a fresh draw.
        let (_, again) = get_json(app.clone(), &url(last, "")).await;
        assert_eq!(
            body["projections"][2]["seed"],
            again["projections"][2]["seed"]
        );
        let (_, moved) = get_json(app.clone(), &url(last * 1.001, "")).await;
        assert_ne!(
            body["projections"][2]["seed"],
            moved["projections"][2]["seed"]
        );
        let (status, _) = get_json(app.clone(), &url(last, "&seed=random")).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = get_json(app.clone(), &url(last, "&seed=7")).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = get_json(app.clone(), &url(last, "&seed=abc")).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        for days in [0, 1251] {
            let (status, _) = get_json(
                app.clone(),
                &format!("/api/v1/projection?symbol=RELIANCE.NS&price={last}&days={days}"),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "days={days}");
        }
    }

    #[tokio::test]
    async fn a_dollar_instruments_rupee_figures_include_the_dollars_move() {
        let app = market_app(false, None).await;
        let (status, body) =
            get_json(app.clone(), "/api/v1/analyze?symbol=ETH-USD&range=10y").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let r = &body["rupees"];
        assert_eq!(r["pair"], "USDINR=X", "{r}");
        assert!(
            r["note"]
                .as_str()
                .unwrap()
                .contains("includes the USD's move against the rupee"),
            "{r}"
        );
        // In this fixture the "rate" moves exactly as the asset, so the rupee price is the
        // square of the dollar one: the 5-to-95 spread of every period is wider in rupees.
        let spread = |p: &serde_json::Value| p[95].as_f64().unwrap() - p[5].as_f64().unwrap();
        let dollar = &body["report"]["validation"]["chance_of_gain"][0]["percentiles"];
        let rupee = &body["plain"]["ranges"][0]["percentiles"];
        assert!(
            spread(rupee) > 1.5 * spread(dollar),
            "{} vs {}",
            spread(rupee),
            spread(dollar)
        );
    }

    #[tokio::test]
    async fn analyze_is_deterministic_per_seed_and_benchmark_is_optional() {
        let app = market_app(false, None).await;
        let uri = "/api/v1/analyze?symbol=RELIANCE.NS&range=1y&benchmark=none&seed=9&paths=500";
        let (_, a) = get_json(app.clone(), uri).await;
        let (_, b) = get_json(app.clone(), uri).await;
        assert_eq!(a["report"]["projections"], b["report"]["projections"]);
        assert!(a["benchmark"].is_null() && a["report"]["benchmark"].is_null());
        assert_eq!(a["report"]["projections"][0]["n_paths"], 500);
        let (_, c) = get_json(app.clone(), &uri.replace("seed=9", "seed=10")).await;
        assert_ne!(a["report"]["projections"], c["report"]["projections"]);
        // A repeat is answered from memory for a minute (#239), but "random" never is.
        assert_eq!(a, b);
        let random = uri.replace("seed=9", "seed=random");
        let (_, r1) = get_json(app.clone(), &random).await;
        let (_, r2) = get_json(app, &random).await;
        assert_ne!(r1["report"]["projections"], r2["report"]["projections"]);
    }

    #[tokio::test]
    async fn analyze_rejects_bad_input_and_maps_unknown_symbols() {
        let app = market_app(false, None).await;
        for uri in [
            "/api/v1/analyze?symbol=RELIANCE.NS&paths=5",
            "/api/v1/analyze?symbol=RELIANCE.NS&paths=50000",
            "/api/v1/analyze?symbol=RELIANCE.NS&range=1h",
            "/api/v1/analyze?symbol=..%2Fetc",
        ] {
            let (status, body) = get_json(app.clone(), uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        }
        let (status, _) = get_json(app.clone(), "/api/v1/analyze?symbol=NOPE.NS").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        // A benchmark the caller asked for must exist; an automatic one is best-effort.
        let (status, _) = get_json(
            app,
            "/api/v1/analyze?symbol=RELIANCE.NS&range=1y&benchmark=NOPE.NS",
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    // ---- /api/v1/compare --------------------------------------------------------------------

    #[tokio::test]
    async fn compare_returns_correlations_pairs_and_provenance() {
        let (status, body) = get_json(
            market_app(false, None).await,
            "/api/v1/compare?symbols=RELIANCE.NS,%5ENSEI,RELIANCE.NS&range=1y",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let c = &body["comparison"];
        // Duplicates are dropped; the stub serves identical data for both, so correlation is 1.
        assert_eq!(c["symbols"].as_array().unwrap().len(), 2);
        assert!((c["correlation_daily"][0][1].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert_eq!(c["n_common_days"], 248);
        assert_eq!(c["pairs"].as_array().unwrap().len(), 1);
        assert!(!c["findings"].as_array().unwrap().is_empty());
        assert_eq!(body["instruments"][0]["source"], "yahoo-chart-v8");
        assert_eq!(
            body["notes"],
            serde_json::json!([]),
            "same currency and time zone"
        );
    }

    #[tokio::test]
    async fn compare_validates_symbol_count_and_names_unknown_symbols() {
        let app = market_app(false, None).await;
        let eleven = (0..11)
            .map(|i| format!("S{i}.NS"))
            .collect::<Vec<_>>()
            .join(",");
        for uri in [
            "/api/v1/compare?symbols=RELIANCE.NS".to_string(),
            "/api/v1/compare?symbols=RELIANCE.NS,RELIANCE.NS".to_string(),
            format!("/api/v1/compare?symbols={eleven}"),
            "/api/v1/compare?symbols=RELIANCE.NS,..%2Fetc".to_string(),
        ] {
            let (status, body) = get_json(app.clone(), &uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        }
        // An unknown one is left out and named; with too few left, it says which (0.22).
        let (status, body) =
            get_json(app.clone(), "/api/v1/compare?symbols=RELIANCE.NS,NOPE.NS").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body["error"].as_str().unwrap().contains("NOPE.NS"),
            "{body}"
        );
        let (status, body) = get_json(
            app,
            "/api/v1/compare?symbols=RELIANCE.NS,%5ENSEI,NOPE.NS&range=1y",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["comparison"]["symbols"].as_array().unwrap().len(), 2);
        assert!(
            body["skipped"][0].as_str().unwrap().starts_with("NOPE.NS"),
            "{body}"
        );
    }
}
