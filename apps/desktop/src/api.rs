//! The API client, shared by the desktop and web builds: one async path over GPUI's HTTP client
//! (the browser's fetch on the web, `ureq` on its own threads on the desktop).
use std::sync::{Arc, Mutex, OnceLock};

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

/// The server chosen in Settings (desktop); empty means the default.
static SERVER: Mutex<String> = Mutex::new(String::new());

pub fn set_server(url: &str) {
    *SERVER.lock().expect("server") = url.trim().trim_end_matches('/').to_string();
}

/// Where requests go: `GM_API_URL` (for a local API), else Settings, else production.
pub fn base() -> String {
    if cfg!(target_family = "wasm") {
        return String::new();
    }
    if let Ok(url) = std::env::var("GM_API_URL") {
        return url;
    }
    let chosen = SERVER.lock().expect("server").clone();
    if chosen.is_empty() {
        DEFAULT_API.into()
    } else {
        chosen
    }
}

/// What the status bar shows: the server's own clock at its last answer, the last failure,
/// and who wrote the brief.
#[derive(Clone, Default, PartialEq)]
pub struct Status {
    pub answered_at: Option<String>,
    pub error: Option<String>,
    pub errors: u64,
    pub reader: Option<String>,
}

static STATUS: Mutex<Status> = Mutex::new(Status {
    answered_at: None,
    error: None,
    errors: 0,
    reader: None,
});

pub fn status() -> Status {
    STATUS.lock().expect("status").clone()
}

/// `Date: Sun, 29 Nov 2026 05:12:09 GMT` as India time, "10:42". The server's clock, so the
/// browser build needs no clock of its own.
fn ist(date: &str) -> Option<String> {
    let hms = date.split_whitespace().nth(4)?;
    let mut parts = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, m) = (parts.next()??, parts.next()??);
    let mins = (h * 60 + m + 330).rem_euclid(1440);
    Some(format!("{:02}:{:02}", mins / 60, mins % 60))
}

pub async fn get(path: &str) -> Result<Value, String> {
    if OFFLINE.get() {
        return from_cache(path);
    }
    let result = fetch(path).await;
    let mut status = STATUS.lock().expect("status");
    match &result {
        Ok((_, at)) => {
            status.answered_at = at.clone().or(status.answered_at.take());
            status.error = None;
        }
        Err(e) => {
            status.error = Some(e.clone());
            status.errors += 1;
        }
    }
    result.map(|(v, _)| v)
}

async fn fetch(path: &str) -> Result<(Value, Option<String>), String> {
    send(path, None).await
}

/// POST a JSON body; the answer is never cached (what is sent may be private, such as holdings).
pub async fn post(path: &str, body: &Value) -> Result<Value, String> {
    send(path, Some(body)).await.map(|(v, _)| v)
}

async fn send(path: &str, json: Option<&Value>) -> Result<(Value, Option<String>), String> {
    let mut req = http::Request::builder().uri(format!("{}{path}", base()));
    if json.is_some() {
        req = req
            .method(http::Method::POST)
            .header("content-type", "application/json");
    }
    // The desktop sends the beta token from its environment (never from disk); the browser
    // sends the sign-in cookie by itself.
    if let Ok(token) = std::env::var("GM_ACCESS_TOKEN") {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let req = req
        .body(json.map_or_else(AsyncBody::default, |j| AsyncBody::from(j.to_string())))
        .map_err(|e| e.to_string())?;
    let client = HTTP.get().ok_or("no HTTP client")?.clone();
    let resp = client.send(req).await.map_err(|e| e.to_string())?;
    let status = resp.status();
    let at = resp
        .headers()
        .get("date")
        .and_then(|d| d.to_str().ok())
        .and_then(ist);
    let mut bytes = Vec::new();
    resp.into_body()
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if status == http::StatusCode::UNAUTHORIZED {
        return Err("Not signed in: set GM_ACCESS_TOKEN (desktop) or sign in again (web).".into());
    }
    if !status.is_success() {
        return Err(error_text(status, &bytes));
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    // Kept on disk so the next launch shows it at once (market data only, no secrets; never
    // what was POSTed).
    if json.is_none()
        && !path.starts_with("/api/v1/live?")
        && let Some(file) = cache_file(path)
    {
        let _ = std::fs::create_dir_all(file.parent().expect("cache dir"));
        let _ = std::fs::write(&file, value.to_string());
    }
    Ok((value, at))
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
        let post = req.method() == http::Method::POST;
        let mut body = req.into_body();
        Box::pin(async move {
            let mut sent = Vec::new();
            futures::AsyncReadExt::read_to_end(&mut body, &mut sent).await?;
            std::thread::spawn(move || {
                let result = (|| -> anyhow::Result<(u16, Option<String>, Vec<u8>)> {
                    let mut resp = if post {
                        let mut r = ureq::post(&uri)
                            .config()
                            .http_status_as_error(false)
                            .build();
                        for (name, value) in &headers {
                            r = r.header(name.as_str(), value.to_str()?);
                        }
                        r.send(&sent[..])?
                    } else {
                        let mut r = ureq::get(&uri).config().http_status_as_error(false).build();
                        for (name, value) in &headers {
                            r = r.header(name.as_str(), value.to_str()?);
                        }
                        r.call()?
                    };
                    let status = resp.status().as_u16();
                    let date = resp
                        .headers()
                        .get("date")
                        .and_then(|d| d.to_str().ok())
                        .map(str::to_string);
                    Ok((status, date, resp.body_mut().read_to_vec()?))
                })();
                let _ = tx.send(result);
            });
            let (status, date, bytes) = rx.await??;
            let mut resp = http::Response::builder().status(status);
            if let Some(date) = date {
                resp = resp.header("date", date);
            }
            Ok(resp.body(AsyncBody::from(bytes))?)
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

/// Percent-encodes a query value (symbols, names typed into search).
fn enc(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Clone, Deserialize)]
pub struct Bar {
    pub date: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// Shares traded (0 where the source has none, as for intraday bars here).
    #[serde(default)]
    pub volume: f64,
}

/// Daily bars of any symbol, for "Compare with…" on the price chart.
pub async fn bars(symbol: &str, range: &str) -> Result<Vec<Bar>, String> {
    let v = get(&format!(
        "/api/v1/bars?symbol={}&range={range}",
        enc(symbol)
    ))
    .await?;
    serde_json::from_value(v["chart"]["bars"].clone()).map_err(|e| format!("bars: {e}"))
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
    /// The whole /analyze answer, for "every number behind it".
    pub analysis: Value,
    /// The data-quality report on the price history.
    pub quality: Value,
}

impl Instrument {
    /// What a round trip costs through its Indian route (NSE delivery for shares and ETFs).
    pub fn costs(&self) -> gm_domain::asset::Costs {
        serde_json::from_value(self.analysis["asset"]["costs"].clone()).unwrap_or_default()
    }

    pub fn class(&self) -> Option<gm_domain::asset::AssetClass> {
        serde_json::from_value(self.analysis["asset"]["class"].clone()).ok()
    }

    /// How a resident of India can hold it; None for shares, ETFs and indices.
    pub fn route(&self) -> Option<String> {
        self.analysis["asset"]["route"].as_str().map(str::to_string)
    }
}

/// What a failed call says on screen: the server's own sentence (`{"error": "…"}`), never a
/// status line and raw JSON.
pub fn error_text(status: http::StatusCode, body: &[u8]) -> String {
    let said = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string));
    match said {
        Some(e) => e,
        None if status.is_server_error() => {
            "The server couldn't answer just now; it is tried again shortly.".into()
        }
        None => format!("The server said no ({}).", status.as_u16()),
    }
}

/// A typed name ("reliance") or a symbol ("RELIANCE.NS", "^NSEI") to a symbol.
pub async fn resolve(text: &str) -> Result<String, String> {
    let t = text.trim();
    if t.is_empty() {
        return Err("Type a name or symbol.".into());
    }
    // A full symbol (exchange suffix, index, currency, future, coin) is used as typed.
    if t.contains(['.', '^', '=', '-']) {
        return Ok(t.to_uppercase());
    }
    let hits = get(&format!("/api/v1/instruments/search?q={}", enc(t))).await?;
    let found: Vec<&str> = hits["results"]
        .as_array()
        .map(|r| r.iter().filter_map(|h| h["symbol"].as_str()).collect())
        .unwrap_or_default();
    pick(t, &found).ok_or_else(|| format!("Nothing found for “{t}”."))
}

/// A bare ticker means its NSE listing when there is one (SBIN is SBIN.NS, not a US symbol),
/// then the exact symbol (AAPL), then the best match for a name.
pub fn pick(typed: &str, found: &[&str]) -> Option<String> {
    let t = typed.trim().to_uppercase();
    let nse = format!("{t}.NS");
    found
        .iter()
        .find(|s| **s == nse)
        .or_else(|| found.iter().find(|s| **s == t))
        .or(found.first())
        .map(|s| s.to_string())
}

/// The last month of adjusted closes, for a sparkline.
pub async fn spark(symbol: &str) -> Result<Vec<f64>, String> {
    let b = get(&format!("/api/v1/bars?symbol={}&range=1mo", enc(symbol))).await?;
    Ok(b["chart"]["bars"]
        .as_array()
        .map(|bars| {
            bars.iter()
                .filter_map(|b| b["adj_close"].as_f64().or(b["close"].as_f64()))
                .collect()
        })
        .unwrap_or_default())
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
        quality: bars["quality"].clone(),
        analysis: a,
    })
}

/// A lean as the server sends it: the lean itself and the trade on offer.
#[derive(Clone, Deserialize)]
pub struct LeanAnswer {
    #[serde(flatten)]
    pub lean: gm_domain::analysis::lean::Lean,
    #[serde(default)]
    pub todo: Option<gm_domain::analysis::lean::Todo>,
    #[serde(default)]
    pub exit: Option<Exit>,
}

/// When to sell (0.23): at a close below `stop`, otherwise on `sell_by`, the end of the month
/// the lean was measured over.
#[derive(Debug, Clone, Deserialize)]
pub struct Exit {
    pub stop: f64,
    #[serde(default)]
    pub sell_by: Option<chrono::NaiveDate>,
}

impl std::ops::Deref for LeanAnswer {
    type Target = gm_domain::analysis::lean::Lean;
    fn deref(&self) -> &Self::Target {
        &self.lean
    }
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
    /// A year's swings, for a usual day's move (0.26: urgent sell).
    #[serde(default)]
    pub vol_annual: Option<f64>,
    /// A usual open-to-close move, for today's likely close and chance of closing up (0.26).
    #[serde(default)]
    pub sigma_oc: Option<f64>,
    pub action: Option<Action>,
    pub headline: Option<String>,
    pub error: Option<String>,
    /// Buy now, Wait or Avoid, with its record and the trade on offer (0.20).
    #[serde(default)]
    pub lean: Option<LeanAnswer>,
    /// The last six weeks of closes.
    #[serde(default)]
    pub spark: Vec<f64>,
    /// When the server worked this answer out; an old one is kept when a refresh fails.
    #[serde(default)]
    pub analysed_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn today() -> Result<Vec<TodayItem>, String> {
    today_full().await.map(|t| t.0)
}

/// The list and the lean's live record (0.32).
pub async fn today_full() -> Result<(Vec<TodayItem>, Value), String> {
    let v = get("/api/v1/today").await?;
    let items = serde_json::from_value(v["items"].clone()).map_err(|e| format!("today: {e}"))?;
    Ok((items, v["lean_record"].clone()))
}

#[derive(Clone, Deserialize)]
pub struct Impact {
    pub asset: String,
    pub direction: i32,
    /// Why the headline moves it, in a sentence.
    #[serde(default)]
    pub reason: String,
}

/// A company a headline names, read for that company (0.23).
#[derive(Clone, Deserialize)]
pub struct Named {
    pub symbol: String,
    #[serde(default)]
    pub name: Option<String>,
    /// +1 good for the company, −1 bad, 0 unclear.
    #[serde(default)]
    pub direction: Option<i32>,
    /// 1 low, 2 medium, 3 high.
    #[serde(default)]
    pub materiality: Option<u8>,
    #[serde(default)]
    pub reason: Option<String>,
    /// The company's lean today, with its exit.
    #[serde(default)]
    pub lean: Option<NamedLean>,
}

#[derive(Clone, Deserialize)]
pub struct NamedLean {
    pub action: Option<gm_domain::analysis::lean::Action>,
    #[serde(default)]
    pub exit: Option<Exit>,
}

/// One news source's health: how many stories it gave and how late they reach us.
#[derive(Clone, Deserialize)]
pub struct DeskSource {
    pub name: String,
    pub ok: bool,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub lag_minutes: Option<f64>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Story {
    pub title: String,
    /// The article, to read and check it at its source.
    #[serde(default)]
    pub url: String,
    pub publisher: String,
    /// When it was published (the feed's own date).
    #[serde(default)]
    pub seen_at: Option<chrono::DateTime<chrono::Utc>>,
    pub theme: String,
    #[serde(default)]
    pub impacts: Vec<Impact>,
    #[serde(default)]
    pub companies: Vec<Named>,
    /// "high", "medium" or "low".
    #[serde(default)]
    pub importance: String,
}

#[derive(Clone, Deserialize)]
pub struct Lean {
    /// The key a story's impacts use ("nifty", "crude").
    #[serde(default)]
    pub asset: String,
    pub label: String,
    pub lean: i32,
    /// The stories behind it (indexes into `stories`), strongest first.
    #[serde(default)]
    pub drivers: Vec<usize>,
}

#[derive(Clone, Deserialize)]
pub struct Desk {
    /// When the server put this desk together.
    #[serde(default)]
    pub as_of: Option<chrono::DateTime<chrono::Utc>>,
    pub reader: String,
    pub stories: Vec<Story>,
    pub leans: Vec<Lean>,
    #[serde(default)]
    pub sources: Vec<DeskSource>,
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
    /// When the server built it (every 2 minutes), and the lead's own time.
    #[serde(default)]
    pub as_of: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub lead: Option<String>,
    #[serde(default)]
    pub lead_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub events: Vec<BriefEvent>,
    #[serde(default)]
    pub facts: BriefFacts,
}

/// The lists behind the brief's first sections, each line with its symbol and story link.
#[derive(Clone, Default, Deserialize)]
pub struct BriefFacts {
    #[serde(default)]
    pub sell_now: Vec<BriefLine>,
    #[serde(default)]
    pub sell: Vec<BriefLine>,
    #[serde(default)]
    pub buy: Vec<BriefLine>,
    #[serde(default)]
    pub watch: Vec<BriefLine>,
}

#[derive(Clone, Deserialize)]
pub struct BriefLine {
    pub name: String,
    #[serde(default)]
    pub symbol: String,
    pub line: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct BriefEvent {
    pub title: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub publisher: String,
    #[serde(default)]
    pub seen_at: Option<chrono::DateTime<chrono::Utc>>,
    #[serde(default)]
    pub moves: String,
}

/// One source on the "Is it working?" page: when it last delivered, and what it says.
#[derive(Clone, Deserialize)]
pub struct HealthRow {
    pub name: String,
    pub last_ok: Option<String>,
    pub detail: String,
}

#[derive(Clone, Deserialize)]
pub struct Health {
    pub checked_at: String,
    pub sources: Vec<HealthRow>,
}

/// When each of the server's sources last worked (`/api/v1/health/detail`).
pub async fn health() -> Result<Health, String> {
    serde_json::from_value(get("/api/v1/health/detail").await?).map_err(|e| format!("health: {e}"))
}

/// How long before `checked_at` a source last worked, in words. Both times come from the
/// server, so this needs no clock here (the browser build has none to call).
pub fn ago(checked_at: &str, last_ok: Option<&str>) -> String {
    let parse = |t: &str| chrono::DateTime::parse_from_rfc3339(t).ok();
    let (Some(now), Some(then)) = (parse(checked_at), last_ok.and_then(parse)) else {
        return "no record yet".into();
    };
    let mins = (now - then).num_minutes();
    match mins {
        m if m < 1 => "just now".into(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 48 * 60 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / (24 * 60)),
    }
}

/// Gemini's plain words for one part of a screen, from its facts: (text, who worded it), or
/// None when the app's own wording stands (no model, a number that didn't check out).
pub async fn explain(section: &str, facts: &Value) -> Result<Option<(String, String)>, String> {
    let v = post(
        "/api/v1/explain",
        &serde_json::json!({ "section": section, "facts": facts }),
    )
    .await?;
    Ok(v["text"].as_str().map(|t| {
        (
            t.to_string(),
            v["writer"].as_str().unwrap_or("the model").to_string(),
        )
    }))
}

/// The live brief (rebuilt by the server every 2 minutes): sell, buy, watch, what's moving.
pub async fn brief() -> Result<Brief, String> {
    let brief: Brief =
        serde_json::from_value(get("/api/v1/brief").await?).map_err(|e| format!("brief: {e}"))?;
    STATUS.lock().expect("status").reader = Some(brief.writer.clone());
    Ok(brief)
}

#[derive(Clone, Deserialize)]
pub struct Listing {
    pub symbol: String,
    pub etf: bool,
    pub median_value: f64,
    pub vol_annual: f64,
    pub return_1y: f64,
    #[serde(default)]
    pub return_1d: f64,
    #[serde(default)]
    pub return_3d: f64,
    #[serde(default)]
    pub return_1w: f64,
    #[serde(default)]
    pub return_1m: f64,
    pub worst_fall_1y: f64,
    pub last_close: f64,
    pub momentum_12_1: Option<f64>,
    /// Below its 2-year high (−0.3 is 30% under), for sorting on screen (0.35).
    #[serde(default)]
    pub from_high_2y: Option<f64>,
    pub reasons: Vec<String>,
}

/// A listed row's lean, sparkline and the move a ₹10 lakh order makes (0.20).
#[derive(Clone, Default, Deserialize)]
pub struct RowLean {
    pub action: Option<gm_domain::analysis::lean::Action>,
    /// Today's news changed the action (0.21), and why.
    #[serde(default)]
    pub news_driven: bool,
    #[serde(default)]
    pub driver: Option<gm_domain::analysis::lean::Driver>,
    #[serde(default)]
    pub spark: Vec<f64>,
    pub impact_10l: Option<f64>,
    #[serde(default)]
    pub exit: Option<Exit>,
    /// Today's live price is in the action and the sparkline (0.29).
    #[serde(default)]
    pub live_at: Option<String>,
}

/// One exchange on offer in Explore.
#[derive(Clone, Deserialize)]
pub struct MarketChoice {
    pub code: String,
    pub name: String,
    pub index: String,
    pub as_of: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct Universe {
    #[serde(default)]
    pub markets: Vec<MarketChoice>,
    /// NIFTY 50 today and against its 200-day average, in words (NSE and BSE, 0.29).
    #[serde(default)]
    pub market_today: Option<serde_json::Value>,
    /// The penny tab's checks (0.29): symbol → {passes, why_not, business}.
    #[serde(default)]
    pub penny: Option<std::collections::HashMap<String, serde_json::Value>>,
    /// What to add to a listed symbol to open it (".NS", ".BO", or "" when it has its own).
    #[serde(default)]
    pub suffix: String,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub names: std::collections::HashMap<String, String>,
    pub as_of: Option<String>,
    pub days_of_history: usize,
    pub n_listings: usize,
    pub n_consider: usize,
    pub n_avoid: usize,
    /// How many avoided listings each reason covers: thin, new, jumpy (0.23).
    #[serde(default)]
    pub avoid_reasons: std::collections::HashMap<String, usize>,
    #[serde(default)]
    pub note: Option<String>,
    pub items: Vec<Listing>,
    /// By symbol, for the rows sent (NSE and BSE only).
    #[serde(default)]
    pub leans: std::collections::HashMap<String, RowLean>,
}

/// One symbol's latest streamed trade.
#[derive(Clone, Debug, Deserialize)]
pub struct Tick {
    pub price: f64,
    pub change_pct: f64,
    pub at: String,
}

/// The latest trade for each symbol that has one (up to 50 at a time); the others are absent.
pub async fn live(symbols: &[String]) -> Result<std::collections::HashMap<String, Tick>, String> {
    let list = symbols.iter().map(|s| enc(s)).collect::<Vec<_>>().join(",");
    let v = get(&format!("/api/v1/live?symbols={list}")).await?;
    let ticks = v["ticks"].as_object().ok_or("live: no ticks")?;
    Ok(ticks
        .iter()
        .filter_map(|(k, t)| {
            serde_json::from_value(t.clone())
                .ok()
                .map(|t| (k.clone(), t))
        })
        .collect())
}

/// The screened exchange (`market` nse | bse | us | …, `view` consider | avoid, `kind` stock |
/// etf | all), sorted on the server over the whole list by `sort` (1d | 3d | 1w | 1m | 1y | vol).
pub async fn universe(
    market: &str,
    view: &str,
    kind: &str,
    q: &str,
    sort: Option<&str>,
    dir: Option<&str>,
) -> Result<Universe, String> {
    serde_json::from_value(
        get(&format!(
            "/api/v1/universe?market={market}&view={view}&kind={kind}&q={}&limit=300{}{}",
            enc(q),
            sort.map(|s| format!("&sort={s}")).unwrap_or_default(),
            dir.map(|d| format!("&dir={d}")).unwrap_or_default()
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
    #[serde(default)]
    pub spark: Vec<f64>,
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
    /// Each share's lean today with news applied (0.22), by NSE symbol.
    #[serde(default)]
    pub leans: std::collections::HashMap<String, PlanLean>,
    pub plan: gm_domain::analysis::planner::Plan,
    pub method: String,
    /// How the planner's pick did when replayed on past dates (#163), in one line.
    #[serde(default)]
    pub track_record: Option<serde_json::Value>,
    /// Why these choices for this period and amount.
    #[serde(default)]
    pub choices_why: Option<String>,
    /// What the period means in rupees (0.29): costs against a typical move for short periods.
    #[serde(default)]
    pub period: Option<String>,
    /// The best choice beyond the loss limit, with what it would take (0.29).
    #[serde(default)]
    pub best_outside: Option<serde_json::Value>,
    /// Overnight funds named as examples, with the typical yield (0.29).
    #[serde(default)]
    pub cash_funds: Option<serde_json::Value>,
    /// Picks left out, each with why (no longer trades, not listed).
    #[serde(default)]
    pub skipped_picks: Vec<serde_json::Value>,
    /// The close the prices come from, and the day to have sold by (YYYY-MM-DD).
    #[serde(default)]
    pub prices_as_of: Option<String>,
    #[serde(default)]
    pub sell_by: Option<String>,
    /// 0.23: the pick along the way, how it was chosen, a day trade or not, its evidence.
    #[serde(default)]
    pub fan: Option<Vec<gm_domain::analysis::planner::FanPoint>>,
    #[serde(default)]
    pub how: Vec<String>,
    #[serde(default)]
    pub intraday: bool,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub history_days: usize,
}

/// The time-bound planner for an amount, a period in trading days and a loss limit.
#[derive(Debug, Clone, Deserialize)]
pub struct PlanLean {
    pub action: Option<gm_domain::analysis::lean::Action>,
    #[serde(default)]
    pub news_driven: bool,
    #[serde(default)]
    pub driver: Option<gm_domain::analysis::lean::Driver>,
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub spark: Vec<f64>,
    #[serde(default)]
    pub exit: Option<Exit>,
}

/// What a plan is asked: the amount, period (0 = a day trade), loss limit, goal, and (0.23)
/// which pools to choose from (None = the server's default) and weights for the picks.
#[derive(Clone, Default)]
pub struct PlanAsk {
    pub amount: f64,
    pub days: usize,
    pub max_loss: f64,
    pub goal: f64,
    pub picks: String,
    pub pools: Option<Vec<&'static str>>,
    pub weights: String,
}

pub async fn plan(a: PlanAsk) -> Result<PlanAnswer, String> {
    let mut url = format!(
        "/api/v1/plan?amount={}&days={}&max_loss={}&goal={}&picks={}&weights={}",
        a.amount,
        a.days.max(1),
        a.max_loss,
        a.goal,
        enc(&a.picks),
        enc(&a.weights)
    );
    if a.days == 0 {
        url.push_str("&intraday=true");
    }
    if let Some(p) = &a.pools {
        url.push_str(&format!("&pools={}", p.join(",")));
    }
    serde_json::from_value(get(&url).await?).map_err(|e| format!("plan: {e}"))
}

/// One fan for the futures chart, `days` trading days ahead of the live price: the forecast
/// that replays the instrument's own past days (or the next model when history is short).
#[derive(Clone)]
pub struct Futures {
    pub days: usize,
    /// Daily returns the fit used: how many separate periods of `days` the history holds.
    pub history_days: usize,
    /// Whose long-run growth the fan uses: a single stock's home index, or "own history".
    pub drift_from: String,
    /// That growth as a yearly rate (log), and the span of history used.
    pub drift_annual: Option<f64>,
    pub first_date: Option<String>,
    pub last_date: Option<String>,
    pub projection: gm_domain::analysis::Projection,
    /// Today's bull/bear regime and, for this period, whether knowing it has helped.
    pub regime: Option<RegimeNow>,
    /// For this period: whether a fan built for today's volatility held its range better.
    pub filtered: Option<gm_domain::analysis::filtered::FilteredCheck>,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub struct RegimeNow {
    pub state: gm_domain::analysis::regime::State,
    pub days_in_state: usize,
    pub trend: f64,
    pub return_3m: f64,
    pub vol_ratio: f64,
    pub check: Option<gm_domain::analysis::regime::RegimeCheck>,
}

pub async fn futures(symbol: &str, price: f64, days: usize) -> Result<Futures, String> {
    let v = get(&format!(
        "/api/v1/projection?symbol={}&price={price}&days={days}",
        enc(symbol)
    ))
    .await?;
    let all: Vec<gm_domain::analysis::Projection> =
        serde_json::from_value(v["projections"].clone()).map_err(|e| format!("futures: {e}"))?;
    // The model the server chose for this period (the filtered fan where it held better),
    // then the plain replay, GARCH, GBM.
    let chosen = v["chart_model"].as_str().unwrap_or("bootstrap");
    let projection = [chosen, "bootstrap", "garch_t", "gbm"]
        .iter()
        .find_map(|m| all.iter().find(|p| p.model == *m))
        .cloned()
        .ok_or("no forecast for this instrument")?;
    Ok(Futures {
        days,
        history_days: v["history_days"].as_u64().unwrap_or(0) as usize,
        drift_from: v["drift_from"].as_str().unwrap_or("own history").into(),
        drift_annual: v["drift_annual"].as_f64(),
        first_date: v["first_date"].as_str().map(str::to_string),
        last_date: v["last_date"].as_str().map(str::to_string),
        projection,
        regime: serde_json::from_value(v["regime"].clone()).ok(),
        filtered: serde_json::from_value(v["filtered"].clone()).ok(),
    })
}

/// The latest trade: its price, when, and whether the market is open now.
#[derive(Clone, Deserialize)]
pub struct Quote {
    pub last_price: f64,
    pub change_pct: Option<f64>,
    pub last_trade_at: Option<String>,
    #[serde(default)]
    pub market_open: bool,
    /// A US share's session (0.28): "pre-market", "regular", "after-hours", "overnight", "closed".
    #[serde(default)]
    pub session: Option<String>,
    /// While the session runs: where today's close is likely to land (9 in 10).
    #[serde(skip)]
    pub close_range: Option<[f64; 2]>,
    /// Seconds since the last trade while the market is open (the server's clock).
    #[serde(skip)]
    pub behind_secs: Option<i64>,
}

/// Intraday bars (start, open, high, low, close) for "1d" (1-minute), "5d" (5-minute) or
/// "1mo" (30-minute); "3d" asks for "5d" and the chart keeps the last three sessions.
/// One intraday bar: start (Unix seconds), open, high, low, close and shares traded.
pub type Minute = (i64, f64, f64, f64, f64, f64);

pub async fn intraday(symbol: &str, range: &str) -> Result<Vec<Minute>, String> {
    let range = if range == "3d" { "5d" } else { range };
    let v = get(&format!(
        "/api/v1/intraday?symbol={}&range={range}",
        enc(symbol)
    ))
    .await?;
    let points = v["chart"]["points"]
        .as_array()
        .ok_or("intraday: no points")?;
    Ok(points
        .iter()
        .filter_map(|p| {
            Some((
                p["t"].as_i64()?,
                p["open"].as_f64()?,
                p["high"].as_f64()?,
                p["low"].as_f64()?,
                p["close"].as_f64()?,
                p["volume"].as_f64().unwrap_or(0.0),
            ))
        })
        .collect())
}

pub async fn quote(symbol: &str) -> Result<Quote, String> {
    let v = get(&format!("/api/v1/quote?symbol={}", enc(symbol))).await?;
    let mut q: Quote =
        serde_json::from_value(v["quote"].clone()).map_err(|e| format!("quote: {e}"))?;
    q.close_range = serde_json::from_value(v["close_range"].clone())
        .ok()
        .flatten();
    q.behind_secs = v["behind_secs"].as_i64();
    Ok(q)
}

#[derive(Clone, Deserialize)]
pub struct Hit {
    pub symbol: String,
    pub name: String,
    pub exchange: String,
    pub country: String,
    pub quote_type: String,
}

#[derive(Clone, Deserialize)]
pub struct Market {
    pub country: String,
    pub exchange: String,
    pub count: usize,
}

/// Search results across exchanges, with the markets they came from (for filters) and which
/// source answered (Yahoo, or the backups when Yahoo found nothing).
#[derive(Clone, Deserialize)]
pub struct Found {
    pub results: Vec<Hit>,
    pub markets: Vec<Market>,
    #[serde(default)]
    pub sources: Vec<String>,
}

/// Matches from the lists the server keeps (NSE, the world boards, currencies, metals), with no
/// call out: fast enough to answer every keystroke (0.27).
pub async fn quick_search(q: &str) -> Result<Found, String> {
    serde_json::from_value(
        get(&format!(
            "/api/v1/instruments/search?q={}&quick=true",
            enc(q)
        ))
        .await?,
    )
    .map_err(|e| format!("search: {e}"))
}

pub async fn search(q: &str, exchange: Option<&str>) -> Result<Found, String> {
    let filter = exchange.map_or(String::new(), |e| format!("&exchange={}", enc(e)));
    serde_json::from_value(get(&format!("/api/v1/instruments/search?q={}{filter}", enc(q))).await?)
        .map_err(|e| format!("search: {e}"))
}

/// Two to ten instruments side by side on their common days.
#[derive(Clone)]
pub struct Compared {
    pub comparison: gm_domain::analysis::multi::Comparison,
    /// Display names by symbol.
    pub names: Vec<(String, String)>,
    pub notes: Vec<String>,
}

pub async fn compare(symbols: &[String], range: &str) -> Result<Compared, String> {
    let list: Vec<String> = symbols.iter().map(|s| enc(s)).collect();
    let v = get(&format!(
        "/api/v1/compare?symbols={}&range={range}",
        list.join(",")
    ))
    .await?;
    let comparison =
        serde_json::from_value(v["comparison"].clone()).map_err(|e| format!("compare: {e}"))?;
    let names = v["instruments"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|i| {
                    let s = i["symbol"].as_str()?;
                    Some((s.to_string(), i["name"].as_str().unwrap_or(s).to_string()))
                })
                .collect()
        })
        .unwrap_or_default();
    let notes = serde_json::from_value(v["notes"].clone()).unwrap_or_default();
    Ok(Compared {
        comparison,
        names,
        notes,
    })
}

/// One instrument's call for a comparison table: its plain headline action.
/// What Compare shows for each instrument: its name, its lean (with today's news) and a month's
/// sparkline, from the same answer as the Instrument screen.
#[derive(Clone)]
pub struct Summary {
    pub name: String,
    pub lean: Option<LeanAnswer>,
    pub spark: Vec<f64>,
    /// The last price and its currency (Your mix converts it to rupees).
    pub price: Option<f64>,
    pub currency: String,
}

pub async fn summary(symbol: &str) -> Result<Summary, String> {
    let a = get(&format!("/api/v1/analyze?symbol={}&range=10y", enc(symbol))).await?;
    Ok(Summary {
        name: a["data"]["name"].as_str().unwrap_or(symbol).to_string(),
        lean: serde_json::from_value(a["lean"].clone()).ok(),
        spark: serde_json::from_value(a["spark"].clone()).unwrap_or_default(),
        price: a["report"]["last_price"].as_f64(),
        currency: a["data"]["currency"].as_str().unwrap_or("").to_string(),
    })
}

pub async fn action(symbol: &str) -> Result<Action, String> {
    let a = get(&format!("/api/v1/analyze?symbol={}&range=10y", enc(symbol))).await?;
    let plain: Plain =
        serde_json::from_value(a["plain"].clone()).map_err(|e| format!("plain: {e}"))?;
    Ok(plain.action)
}

/// One listing on the home page's "NSE today" lists.
#[derive(Clone, Deserialize)]
pub struct Mover {
    pub symbol: String,
    pub name: String,
    pub close: f64,
    pub change: f64,
    pub traded: f64,
}

/// NSE's latest daily file: the biggest gainers and losers and the most traded, among listings
/// fit to consider.
#[derive(Clone, Deserialize)]
pub struct Movers {
    pub as_of: Option<String>,
    pub gainers: Vec<Mover>,
    pub losers: Vec<Mover>,
    pub most_traded: Vec<Mover>,
}

/// A listing with today's cautions (`/api/v1/warnings`).
#[derive(Clone, Deserialize)]
pub struct Warned {
    pub symbol: String,
    pub name: Option<String>,
    pub risk: gm_domain::analysis::warnings::Risk,
    pub flags: Vec<gm_domain::analysis::warnings::Flag>,
}

#[derive(Clone, Deserialize)]
pub struct Warnings {
    pub as_of: Option<String>,
    #[serde(default)]
    pub n_flagged: usize,
    #[serde(default)]
    pub listings: Vec<Warned>,
    #[serde(default)]
    pub study: Vec<gm_domain::analysis::warnings::StudyRow>,
}

/// Today's cautions across NSE, or one symbol's (RELIANCE.NS or RELIANCE.BO).
/// A company's statements and yearly ratios (`/api/v1/fundamentals`).
/// "Buy today" from the whole NSE with each pick's four-sided reasons (0.26).
pub async fn suggest() -> Result<Value, String> {
    get("/api/v1/suggest").await
}

/// What the company says (0.26): its numbers, its NSE announcements and the reasons they give.
/// Why, from four sides: the maths, the news, the market and the company (0.26).
pub async fn why(symbol: &str) -> Result<Value, String> {
    get(&format!("/api/v1/why?symbol={}", enc(symbol))).await
}

/// The news recorder's calibration, including the news-moved leans' live record (0.28).
pub async fn calibration() -> Result<Value, String> {
    get("/api/v1/calibration").await
}

/// Intraday signals by market, their live record and the 60-session test (0.29).
pub async fn intraday_signals() -> Result<Value, String> {
    get("/api/v1/intraday_signals").await
}

/// Day trading in one answer: intraday and structure signals or the last session's, records,
/// tests and the 09:20 day trade (0.31).
pub async fn daytrading() -> Result<Value, String> {
    get("/api/v1/daytrading").await
}

/// The multi-timeframe structure read, its live record and its test (0.30).
pub async fn structure() -> Result<Value, String> {
    get("/api/v1/structure").await
}

/// Possible multibaggers: the business rule's study and today's candidates (0.28).
pub async fn potential() -> Result<Value, String> {
    get("/api/v1/potential").await
}

/// Today's chart signals on a share, each with its NSE record, beside the maths (0.26).
pub async fn chart_signals(symbol: &str) -> Result<Value, String> {
    get(&format!("/api/v1/chart_signals?symbol={}", enc(symbol))).await
}

pub async fn company(symbol: &str) -> Result<Value, String> {
    get(&format!("/api/v1/company?symbol={}", enc(symbol))).await
}

pub async fn fundamentals(symbol: &str) -> Result<Value, String> {
    get(&format!("/api/v1/fundamentals?symbol={}", enc(symbol))).await
}

/// The partner's 5-Star Setup check on one instrument, for `capital` rupees (`/api/v1/setup`).
pub async fn setup(symbol: &str, capital: f64) -> Result<Value, String> {
    get(&format!(
        "/api/v1/setup?symbol={}&capital={capital}",
        enc(symbol)
    ))
    .await
}

pub async fn warnings(symbol: Option<&str>) -> Result<Warnings, String> {
    let url = match symbol {
        Some(s) => format!("/api/v1/warnings?symbol={}", enc(s)),
        None => "/api/v1/warnings?limit=8".into(),
    };
    serde_json::from_value(get(&url).await?).map_err(|e| format!("warnings: {e}"))
}

pub async fn market() -> Result<Movers, String> {
    serde_json::from_value(get("/api/v1/market").await?).map_err(|e| format!("market: {e}"))
}

/// "I want to make ₹X": the odds per holding period from the instrument's own past stretches.
pub async fn goal(
    symbol: &str,
    amount: f64,
    goal: f64,
    max_loss: f64,
) -> Result<Vec<gm_domain::analysis::goal::GoalRow>, String> {
    let v = get(&format!(
        "/api/v1/goal?symbol={}&amount={amount}&goal={goal}&max_loss={max_loss}",
        enc(symbol)
    ))
    .await?;
    serde_json::from_value(v["rows"].clone()).map_err(|e| format!("goal: {e}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_servers_clock_reads_as_india_time() {
        assert_eq!(
            super::ist("Sun, 29 Nov 2026 05:12:09 GMT").as_deref(),
            Some("10:42")
        );
        assert_eq!(
            super::ist("Sun, 29 Nov 2026 20:00:00 GMT").as_deref(),
            Some("01:30")
        );
        assert_eq!(super::ist("garbage"), None);
    }
    #[test]
    fn a_bare_ticker_means_its_nse_listing_and_errors_read_plainly() {
        let p = |t, f: &[&str]| super::pick(t, f);
        assert_eq!(
            p("sbin", &["SBIN", "SBIN.NS", "SBIN.BO"]).as_deref(),
            Some("SBIN.NS")
        );
        assert_eq!(p("AAPL", &["AAPL", "AAPL.MX"]).as_deref(), Some("AAPL"));
        assert_eq!(
            p("reliance", &["RELIANCE.NS"]).as_deref(),
            Some("RELIANCE.NS")
        );
        assert_eq!(p("zzz", &[]), None);
        let e = |code: u16, body: &str| {
            super::error_text(
                super::http::StatusCode::from_u16(code).unwrap(),
                body.as_bytes(),
            )
        };
        assert_eq!(
            e(400, r#"{"error":"only 40 trading days in common"}"#),
            "only 40 trading days in common"
        );
        assert!(!e(502, "<html>").contains("<html>"));
    }
}

#[cfg(test)]
mod ago_tests {
    #[test]
    fn how_long_ago_reads_in_words_from_the_servers_own_clock() {
        let now = "2026-12-03T04:00:00Z";
        assert_eq!(super::ago(now, Some("2026-12-03T03:59:40Z")), "just now");
        assert_eq!(super::ago(now, Some("2026-12-03T03:45:00Z")), "15 min ago");
        assert_eq!(super::ago(now, Some("2026-12-02T22:00:00Z")), "6 h ago");
        assert_eq!(super::ago(now, Some("2026-11-29T04:00:00Z")), "4 days ago");
        assert_eq!(super::ago(now, None), "no record yet");
    }
}

/// "Day trade today" (0.24): today's picks with their live results, or the last session's.
#[derive(Clone, Debug, Deserialize)]
pub struct DayTrade {
    /// "open", "closed", "before" (no scan yet today) or "no_session".
    pub status: String,
    #[serde(default)]
    pub date: Option<String>,
    #[serde(default)]
    pub scanned: usize,
    pub picks: Vec<DayPick>,
    /// The share of scanned shares that opened 1% or more lower, and those that gapped down on
    /// their own (not picked: such shares kept falling) (0.26).
    #[serde(default)]
    pub breadth: f64,
    #[serde(default)]
    pub solo: Vec<SoloGap>,
    pub rule: DayRule,
    pub study: DayStudy,
    pub record: DayRecord,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DayPick {
    pub symbol: String,
    pub name: String,
    pub order: gm_domain::analysis::day_trade::Order,
    #[serde(default)]
    pub progress: Option<gm_domain::analysis::day_trade::Progress>,
    /// Set when the pick is from an earlier session.
    #[serde(default)]
    pub date: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct SoloGap {
    pub symbol: String,
    pub name: String,
    pub gap: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DayRule {
    pub gap: f64,
    pub stop: f64,
    pub universe: usize,
    pub entry: String,
    pub exit: String,
    pub capital: f64,
    pub risk: f64,
    pub cost: f64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DayStudy {
    /// The rule at 09:20 on Yahoo's 5-minute bars: trades, days, win, mean, t.
    #[serde(default)]
    pub at_0920: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct DayRecord {
    #[serde(default)]
    pub since: Option<String>,
    pub picks: usize,
    pub won: f64,
    pub mean: f64,
}

pub async fn day_trade() -> Result<DayTrade, String> {
    serde_json::from_value(get("/api/v1/daytrade").await?).map_err(|e| format!("day trade: {e}"))
}
