//! The API client, shared by the desktop and web builds: one async path over GPUI's HTTP client
//! (the browser's fetch on the web, `ureq` on its own threads on the desktop).
use std::sync::{Arc, OnceLock};

use futures::AsyncReadExt as _;
use gm_domain::analysis::plain::{Action, Claim, Plain};
use gpui_kit::http_client::{AsyncBody, HttpClient, http};
use serde::Deserialize;
use serde_json::Value;

/// The desktop's default server. The web build talks to the server it was loaded from.
const DEFAULT_API: &str = "https://gm-api-production-911a7e90.up.railway.app";

static HTTP: OnceLock<Arc<dyn HttpClient>> = OnceLock::new();

/// Sets the HTTP client once, at start.
pub fn init(http: Arc<dyn HttpClient>) {
    let _ = HTTP.set(http);
}

fn base() -> String {
    if cfg!(target_family = "wasm") {
        return String::new();
    }
    std::env::var("GM_API_URL").unwrap_or_else(|_| DEFAULT_API.into())
}

pub async fn get(path: &str) -> Result<Value, String> {
    if OFFLINE.get() {
        return from_cache(path);
    }
    let mut req = http::Request::builder().uri(format!("{}{path}", base()));
    // The desktop sends the beta token from its environment (never from disk); the browser
    // sends the sign-in cookie by itself.
    if let Ok(token) = std::env::var("GM_ACCESS_TOKEN") {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let req = req.body(AsyncBody::default()).map_err(|e| e.to_string())?;
    let client = HTTP.get().ok_or("no HTTP client")?.clone();
    let resp = client.send(req).await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let mut bytes = Vec::new();
    resp.into_body()
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if status == http::StatusCode::UNAUTHORIZED {
        return Err("Not signed in: set GM_ACCESS_TOKEN (desktop) or sign in again (web).".into());
    }
    if !status.is_success() {
        return Err(format!("{status}: {}", String::from_utf8_lossy(&bytes)));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    // Kept on disk so the next launch shows it at once (market data only, no secrets).
    if let Some(file) = cache_file(path) {
        let _ = std::fs::create_dir_all(file.parent().expect("cache dir"));
        let _ = std::fs::write(&file, value.to_string());
    }
    Ok(value)
}

/// The desktop's HTTP client: each request on its own thread with `ureq`, answered through a
/// channel, so the UI never waits on the network.
#[cfg(not(target_family = "wasm"))]
pub struct Ureq;

#[cfg(not(target_family = "wasm"))]
impl HttpClient for Ureq {
    fn user_agent(&self) -> Option<&http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&gpui_kit::http_client::Url> {
        None
    }

    fn send(
        &self,
        req: http::Request<AsyncBody>,
    ) -> futures::future::BoxFuture<'static, anyhow::Result<http::Response<AsyncBody>>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let uri = req.uri().to_string();
        let headers = req.headers().clone();
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<(u16, Vec<u8>)> {
                let mut r = ureq::get(&uri).config().http_status_as_error(false).build();
                for (name, value) in &headers {
                    r = r.header(name.as_str(), value.to_str()?);
                }
                let mut resp = r.call()?;
                let status = resp.status().as_u16();
                Ok((status, resp.body_mut().read_to_vec()?))
            })();
            let _ = tx.send(result);
        });
        Box::pin(async move {
            let (status, bytes) = rx.await??;
            Ok(http::Response::builder()
                .status(status)
                .body(AsyncBody::from(bytes))?)
        })
    }
}

thread_local! {
    static OFFLINE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static OLDEST: std::cell::Cell<Option<std::time::SystemTime>> = const { std::cell::Cell::new(None) };
}

fn cache_file(path: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let home = std::env::var_os("HOME")?;
    let base = base();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (base, path).hash(&mut h);
    let dir = if cfg!(target_os = "macos") {
        "Library/Caches/gm-desktop"
    } else {
        ".cache/gm-desktop"
    };
    Some(
        std::path::Path::new(&home)
            .join(dir)
            .join(format!("{:016x}.json", h.finish())),
    )
}

fn from_cache(path: &str) -> Result<Value, String> {
    let file = cache_file(path).ok_or("no cache")?;
    let modified = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .map_err(|e| e.to_string())?;
    OLDEST.set(Some(OLDEST.get().map_or(modified, |o| o.min(modified))));
    serde_json::from_slice(&std::fs::read(&file).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}

/// Runs `f` against the disk cache only: the last copy of everything it reads, with the time
/// of its oldest part ("as of 09:41"), or None when anything is missing. Offline, `get` never
/// waits, so the future completes at once. (The web build has no disk: always None.)
pub fn from_disk<T, F: std::future::Future<Output = Result<T, String>>>(
    f: impl FnOnce() -> F,
) -> Option<(T, String)> {
    OFFLINE.set(true);
    OLDEST.set(None);
    let result = futures::executor::block_on(f());
    OFFLINE.set(false);
    let at = OLDEST.take()?;
    let secs = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    // Wall-clock time in India (UTC+5:30), which is what the team reads.
    let ist = (secs + 19_800).rem_euclid(86_400);
    result
        .ok()
        .map(|v| (v, format!("{:02}:{:02}", ist / 3600, ist % 3600 / 60)))
}

fn enc(symbol: &str) -> String {
    symbol
        .replace('^', "%5E")
        .replace('=', "%3D")
        .replace('&', "%26")
        .replace(' ', "%20")
}

#[derive(Clone, Deserialize)]
pub struct Bar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
}

#[derive(Clone)]
pub struct Instrument {
    pub symbol: String,
    pub name: String,
    pub currency: String,
    pub price: f64,
    pub change_pct: Option<f64>,
    pub plain: Plain,
    pub scoreboard: Vec<Claim>,
    pub findings: Vec<String>,
    pub bars: Vec<Bar>,
}

/// A typed name ("reliance") or a symbol ("RELIANCE.NS", "^NSEI") to a symbol.
pub async fn resolve(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Type a name or symbol.".into());
    }
    if t.contains(['.', '^', '=', '-'])
        || (t.len() <= 5 && t.chars().all(|c| c.is_ascii_uppercase()))
    {
        return Ok(t.to_string());
    }
    let hits = get(&format!("/api/v1/instruments/search?q={}", enc(t))).await?;
    hits["results"][0]["symbol"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("Nothing found for “{t}”."))
}

pub async fn instrument(symbol: &str, range: &str, fd: f64) -> Result<Instrument, String> {
    let s = enc(symbol);
    let a = get(&format!("/api/v1/analyze?symbol={s}&range=10y&fd={fd}")).await?;
    let bars = get(&format!("/api/v1/bars?symbol={s}&range={range}")).await?;
    let plain: Plain =
        serde_json::from_value(a["plain"].clone()).map_err(|e| format!("plain: {e}"))?;
    let quote = get(&format!("/api/v1/quote?symbol={s}")).await.ok();
    let q = quote.as_ref().map(|q| &q["quote"]);
    Ok(Instrument {
        symbol: a["data"]["symbol"].as_str().unwrap_or(symbol).into(),
        name: a["data"]["name"].as_str().unwrap_or(symbol).into(),
        currency: a["data"]["currency"].as_str().unwrap_or("").into(),
        price: q
            .and_then(|q| q["last_price"].as_f64())
            .or(a["report"]["last_price"].as_f64())
            .unwrap_or_default(),
        change_pct: q.and_then(|q| q["change_pct"].as_f64()),
        plain,
        scoreboard: serde_json::from_value(a["scoreboard"].clone()).unwrap_or_default(),
        findings: serde_json::from_value(a["report"]["findings"].clone()).unwrap_or_default(),
        bars: serde_json::from_value(bars["chart"]["bars"].clone())
            .map_err(|e| format!("bars: {e}"))?,
    })
}

#[derive(Clone, Deserialize)]
pub struct TodayItem {
    pub symbol: String,
    pub group: String,
    pub name: Option<String>,
    pub currency: Option<String>,
    pub instrument_type: Option<String>,
    pub last_price: Option<f64>,
    pub change_pct: Option<f64>,
    pub vol_ratio: Option<f64>,
    pub action: Option<Action>,
    pub headline: Option<String>,
    pub error: Option<String>,
}

pub async fn today() -> Result<Vec<TodayItem>, String> {
    let v = get("/api/v1/today").await?;
    serde_json::from_value(v["items"].clone()).map_err(|e| format!("today: {e}"))
}

#[derive(Clone, Deserialize)]
pub struct Impact {
    pub asset: String,
    pub direction: i32,
}

#[derive(Clone, Deserialize)]
pub struct Story {
    pub title: String,
    pub publisher: String,
    pub theme: String,
    #[serde(default)]
    pub impacts: Vec<Impact>,
}

#[derive(Clone, Deserialize)]
pub struct Lean {
    pub label: String,
    pub lean: i32,
}

#[derive(Clone, Deserialize)]
pub struct Desk {
    pub reader: String,
    pub stories: Vec<Story>,
    pub leans: Vec<Lean>,
}

pub async fn desk() -> Result<Desk, String> {
    serde_json::from_value(get("/api/v1/desk").await?).map_err(|e| format!("desk: {e}"))
}

/// Annual covariance of the picked symbols' returns (Ledoit–Wolf shrunk, 5 years), in their order.
pub async fn covariance(symbols: &[String]) -> Result<Vec<Vec<f64>>, String> {
    let list = symbols.iter().map(|s| enc(s)).collect::<Vec<_>>().join(",");
    let v = get(&format!("/api/v1/compare?symbols={list}&range=5y")).await?;
    serde_json::from_value(v["comparison"]["covariance_annual"].clone())
        .map_err(|e| format!("covariance: {e}"))
}

#[derive(Clone, Deserialize)]
pub struct BriefSection {
    pub title: String,
    pub bullets: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct Brief {
    pub writer: String,
    pub note: Option<String>,
    pub sections: Vec<BriefSection>,
}

/// The morning brief: facts from the app, worded by Gemini when every number checks out.
pub async fn brief() -> Result<Brief, String> {
    serde_json::from_value(get("/api/v1/brief").await?).map_err(|e| format!("brief: {e}"))
}

#[derive(Clone, Deserialize)]
pub struct Listing {
    pub symbol: String,
    pub etf: bool,
    pub median_value: f64,
    pub vol_annual: f64,
    pub return_1y: f64,
    pub worst_fall_1y: f64,
    pub last_close: f64,
    pub momentum_12_1: Option<f64>,
    pub reasons: Vec<String>,
}

#[derive(Clone, Deserialize)]
pub struct Universe {
    pub as_of: Option<String>,
    pub days_of_history: usize,
    pub n_listings: usize,
    pub n_consider: usize,
    pub n_avoid: usize,
    #[serde(default)]
    pub note: Option<String>,
    pub items: Vec<Listing>,
}

/// The screened exchange (`view` consider | avoid, `kind` stock | etf | all).
pub async fn universe(view: &str, kind: &str, q: &str) -> Result<Universe, String> {
    serde_json::from_value(
        get(&format!(
            "/api/v1/universe?view={view}&kind={kind}&q={}&limit=300",
            enc(q)
        ))
        .await?,
    )
    .map_err(|e| format!("universe: {e}"))
}

#[derive(Clone, Deserialize)]
pub struct Fund {
    pub name: String,
    pub nav: f64,
    pub return_1m: Option<f64>,
    pub return_3m: Option<f64>,
    pub return_1y: Option<f64>,
    pub index: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Funds {
    pub as_of: Option<String>,
    pub note: String,
    pub n: usize,
    pub items: Vec<Fund>,
}

/// AMFI mutual funds for one use: parking | index | active.
pub async fn funds(use_for: &str, q: &str) -> Result<Funds, String> {
    serde_json::from_value(
        get(&format!(
            "/api/v1/funds?use={use_for}&q={}&limit=300",
            enc(q)
        ))
        .await?,
    )
    .map_err(|e| format!("funds: {e}"))
}

#[derive(Debug, Clone, Deserialize)]
pub struct PlanAnswer {
    pub plan: gm_domain::analysis::planner::Plan,
    pub method: String,
}

/// The time-bound planner for an amount, a period in trading days and a loss limit.
pub async fn plan(
    amount: f64,
    days: usize,
    max_loss: f64,
    picks: &str,
) -> Result<PlanAnswer, String> {
    serde_json::from_value(
        get(&format!(
            "/api/v1/plan?amount={amount}&days={days}&max_loss={max_loss}&picks={}",
            enc(picks)
        ))
        .await?,
    )
    .map_err(|e| format!("plan: {e}"))
}
