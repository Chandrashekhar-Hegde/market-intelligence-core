//! Optional: a language model reads headlines instead of the built-in rules.
//!
//! Any OpenAI-compatible chat endpoint works: free tiers such as Groq or Google Gemini (its
//! OpenAI-compatible endpoint), OpenRouter's free models, or a self-hosted Ollama. Claude is
//! planned once a key exists. Configured by `GM_LLM_BASE_URL`, `GM_LLM_MODEL` and (except for
//! Ollama) `GM_LLM_API_KEY`. Each headline is read once and cached; any failure falls back to
//! the built-in reader, so news never depends on the model being up.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use gm_domain::analysis::news_reader::Reading;
use serde::Deserialize;

use crate::ProviderError;

const KINDS: [&str; 14] = [
    "results",
    "order_win",
    "guidance",
    "rating",
    "legal",
    "credit",
    "management",
    "stake",
    "payout",
    "fundraise",
    "merger",
    "approval",
    "price_move",
    "general",
];

#[derive(Clone)]
pub struct LlmConfig {
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    /// Gap between background requests (free tiers allow about 15 a minute).
    pub pace: Duration,
}

/// The keys never reach a log: Debug shows how many there are, not what they are.
impl std::fmt::Debug for LlmConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmConfig")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field(
                "api_key",
                &self
                    .api_key
                    .as_deref()
                    .map(|k| format!("<{} key(s) hidden>", keys_in(k))),
            )
            .field("pace", &self.pace)
            .finish()
    }
}

impl LlmConfig {
    /// None unless both `GM_LLM_BASE_URL` and `GM_LLM_MODEL` are set.
    pub fn from_env() -> Option<Self> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Some(Self {
            base_url: get("GM_LLM_BASE_URL")?,
            model: get("GM_LLM_MODEL")?,
            pace: pace_for(get("GM_LLM_API_KEY").map_or(1, |k| keys_in(&k))),
            api_key: get("GM_LLM_API_KEY"),
        })
    }
}

#[derive(Clone)]
pub struct LlmReader {
    http: reqwest::Client,
    config: LlmConfig,
    cache: Arc<Mutex<HashMap<String, Reading>>>,
    market_cache: Arc<Mutex<HashMap<String, MarketReading>>>,
    /// Titles queued or being read in the background, so none is sent twice.
    pending: Arc<Mutex<std::collections::HashSet<(bool, String)>>>,
    /// Why the last background batch failed, cleared by the next success: the app says so
    /// instead of silently showing the built-in reader.
    last_error: Arc<Mutex<Option<String>>>,
    /// When the model last returned a batch of readings (for the health page, #240).
    last_ok: Arc<Mutex<Option<chrono::DateTime<chrono::Utc>>>>,
    /// Titles waiting for the model (market reading or company reading), drained by one worker
    /// in full batches, so many small callers don't each spend a request of a daily quota.
    queue: Arc<Mutex<std::collections::VecDeque<(bool, String)>>>,
    worker: Arc<std::sync::atomic::AtomicBool>,
    /// Which of the comma-separated keys is in use (see `keys`).
    key_index: Arc<std::sync::atomic::AtomicUsize>,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    content: String,
}

#[derive(Deserialize)]
struct WireReading {
    kind: String,
    direction: i64,
    materiality: i64,
    reason: String,
}

const PROMPT: &str = "You read stock-market headlines for an Indian retail investor. For each \
headline, in order, return one JSON object: {\"kind\": one of results, order_win, guidance, \
rating, legal, credit, management, stake, payout, fundraise, merger, approval, price_move \
(a report of the share price moving, e.g. \"shares rise 3%\", \"profit booking\"), general; \
\"direction\": 1 if it is good for the company's share price, -1 if bad, 0 if unclear; \
\"materiality\": 3 if this kind of news usually moves the price a lot, 2 somewhat, 1 hardly; \
\"reason\": one short plain-English sentence}. Read negations carefully (a probe being dropped \
is good news). Reply with only a JSON array, nothing else.";

/// Parse the model's reply into one reading per headline, or an error if it doesn't fit.
pub fn parse_reply(
    content: &str,
    expected: usize,
    model: &str,
) -> Result<Vec<Reading>, ProviderError> {
    let bad = |why: &str| {
        ProviderError::Unavailable(format!(
            "llm reply {why}: {}",
            content.chars().take(200).collect::<String>()
        ))
    };
    let start = content.find('[').ok_or_else(|| bad("has no JSON array"))?;
    let end = content.rfind(']').ok_or_else(|| bad("has no JSON array"))?;
    let wire: Vec<WireReading> =
        serde_json::from_str(&content[start..=end]).map_err(|_| bad("is not the expected JSON"))?;
    if wire.len() != expected {
        return Err(bad("has the wrong number of readings"));
    }
    Ok(wire
        .into_iter()
        .map(|w| Reading {
            kind: if KINDS.contains(&w.kind.as_str()) {
                w.kind
            } else {
                "general".into()
            },
            direction: w.direction.clamp(-1, 1) as i8,
            materiality: w.materiality.clamp(1, 3) as u8,
            reason: w.reason.chars().take(240).collect(),
            reader: model.to_string(),
        })
        .collect())
}

/// Headlines sent per request: small enough to keep replies well-formed and under free-tier
/// token limits.
pub const BATCH: usize = 25;

const MARKET_PROMPT: &str = "You read market headlines for an Indian retail investor. For each \
headline, in order, return one JSON object: {\"theme\": one of Rates, Currency, Commodities, \
Flows, AI & tech, Market report, Other; \"impacts\": a list of {\"asset\": one of nifty \
(Indian shares), banks (Indian banks), it (Indian IT exporters), omc (Indian oil marketers), \
gold, silver, usdinr (dollar in rupees; up = weaker rupee), crude, us (US shares), nasdaq (US \
tech), metals (Indian metal makers), copper, realty (Indian property developers), auto (Indian \
carmakers); \"direction\": 1 if the news usually pushes it up, -1 down; \"reason\": one short \
plain-English sentence}}. Be strict: list an asset only when the headline reports a new event \
that moves it through a well-known channel (a rate decision, inflation data, a change in crude, \
metal or gold prices, a currency move, foreign-investor flows, a policy that changes earnings). Give NO impacts for: \
reports that a price or index already moved (\"stock slips\", \"shares rally\", \"futures \
climb\"), forecasts and analyst chatter, speeches without a decision, routine regulatory \
housekeeping, or one company's news. Most headlines have no impacts. Always give the theme, \
even with an empty impacts list. Reply with only a JSON array, nothing else.";

#[derive(Deserialize)]
struct WireMarket {
    #[serde(default)]
    theme: String,
    #[serde(default)]
    impacts: Vec<WireImpact>,
}

#[derive(Deserialize)]
struct WireImpact {
    asset: String,
    direction: i64,
    #[serde(default)]
    reason: String,
}

/// A market-news reading from the model: theme and (asset, direction, reason).
pub type MarketReading = (String, Vec<(String, i8, String)>);

/// The JSON array in a reply, whatever text surrounds it.
fn json_array(content: &str) -> Option<&str> {
    let start = content.find('[')?;
    let end = content.rfind(']')?;
    (end > start).then(|| &content[start..=end])
}

/// Parse a market reply into one reading per headline.
pub fn parse_market_reply(
    content: &str,
    expected: usize,
) -> Result<Vec<MarketReading>, ProviderError> {
    let bad = |why: &str| ProviderError::Unavailable(format!("llm market reply {why}"));
    let wire: Vec<WireMarket> =
        serde_json::from_str(json_array(content).ok_or_else(|| bad("has no JSON array"))?)
            .map_err(|_| bad("is not the expected JSON"))?;
    if wire.len() != expected {
        return Err(bad("has the wrong number of readings"));
    }
    Ok(wire
        .into_iter()
        .map(|w| {
            (
                w.theme,
                w.impacts
                    .into_iter()
                    .map(|i| (i.asset, i.direction.clamp(-1, 1) as i8, i.reason))
                    .collect(),
            )
        })
        .collect())
}

impl LlmReader {
    pub fn new(config: LlmConfig) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("static reqwest config is valid"),
            config,
            cache: Arc::default(),
            market_cache: Arc::default(),
            pending: Arc::default(),
            last_error: Arc::default(),
            last_ok: Arc::default(),
            queue: Arc::default(),
            worker: Arc::default(),
            key_index: Arc::default(),
        }
    }

    pub fn model(&self) -> &str {
        &self.config.model
    }

    /// Which key is in use (1-based) and how many there are: a key moves on when its daily
    /// limit is reached, so "3 of 3" late in the day means the first two ran out.
    pub fn key_in_use(&self) -> (usize, usize) {
        let n = self.keys().len();
        let i = self.key_index.load(std::sync::atomic::Ordering::SeqCst);
        (if n == 0 { 0 } else { i % n + 1 }, n)
    }

    /// Why the model isn't reading right now, in plain words; None when the last batch worked.
    pub fn trouble(&self) -> Option<String> {
        self.last_error.lock().expect("error lock").clone()
    }

    /// When the model last read a batch.
    pub fn last_ok(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        *self.last_ok.lock().expect("ok lock")
    }

    /// One chat completion. Free tiers answer 429 or 503 under load: one retry after a pause.
    async fn chat(&self, system: &str, titles: &[String]) -> Result<String, ProviderError> {
        let numbered = titles
            .iter()
            .enumerate()
            // One line per headline: a line break inside one would read as two.
            .map(|(i, t)| {
                format!(
                    "{}. {}",
                    i + 1,
                    t.split_whitespace().collect::<Vec<_>>().join(" ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        self.complete(system, &numbered).await
    }

    /// The keys in `api_key`, which may list several separated by commas: when one is refused
    /// for its daily limit, the next is used (owner, 28 Nov 2026: two free Gemini keys).
    fn keys(&self) -> Vec<&str> {
        self.config
            .api_key
            .as_deref()
            .map(|k| {
                k.split(',')
                    .map(str::trim)
                    .filter(|k| !k.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// One chat completion: `system` instructions, `user` message; returns the reply text.
    pub async fn complete(&self, system: &str, user: &str) -> Result<String, ProviderError> {
        use std::sync::atomic::Ordering;
        let url = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        let body = serde_json::json!({
            "model": self.config.model,
            "temperature": 0,
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
        });
        let keys = self.keys();
        let mut retried = false;
        let mut switched = 0;
        loop {
            let mut request = self.http.post(&url).json(&body);
            if !keys.is_empty() {
                let i = self.key_index.load(Ordering::SeqCst) % keys.len();
                request = request.bearer_auth(keys[i]);
            }
            let response = request
                .send()
                .await
                .map_err(|e| ProviderError::Unavailable(format!("llm: {}", with_causes(&e))))?;
            let status = response.status();
            let text = response
                .text()
                .await
                .map_err(|e| ProviderError::Unavailable(format!("llm: {}", with_causes(&e))))?;
            if status.is_success() {
                let parsed: ChatResponse = serde_json::from_str(&text)
                    .map_err(|e| ProviderError::Unavailable(format!("llm reply: {e}")))?;
                return parsed
                    .choices
                    .into_iter()
                    .next()
                    .map(|c| c.message.content)
                    .ok_or_else(|| ProviderError::Unavailable("llm reply has no choices".into()));
            }
            // Gemini wraps errors in an array; others send an object. Keep the message either way.
            let last_error = format!("llm status {status}: {}", error_message(&text));
            let daily = status.as_u16() == 429 && last_error.contains("per day");
            if daily && switched + 1 < keys.len() {
                // This key is spent for the day: move everyone to the next one.
                self.key_index.fetch_add(1, Ordering::SeqCst);
                switched += 1;
                continue;
            }
            if retried || daily || !(status.as_u16() == 429 || status.as_u16() == 503) {
                return Err(ProviderError::Unavailable(last_error));
            }
            retried = true;
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
    }

    /// Company readings for `titles`, in order. Cached titles are not sent again.
    pub async fn read(&self, titles: &[String]) -> Result<Vec<Reading>, ProviderError> {
        let missing = missing(titles, &self.cache);
        let mut work: Vec<&[String]> = missing.chunks(BATCH).rev().collect();
        let mut skipped = None;
        while let Some(chunk) = work.pop() {
            let content = match self.chat(PROMPT, chunk).await {
                Ok(c) => c,
                // A big batch that times out is tried again in halves (#240).
                Err(e) if timed_out(&e) && chunk.len() > MIN_SPLIT => {
                    split(chunk, &mut work);
                    continue;
                }
                Err(e) => return Err(e),
            };
            match parse_reply(&content, chunk.len(), &self.config.model) {
                Ok(readings) => {
                    *self.last_ok.lock().expect("ok lock") = Some(chrono::Utc::now());
                    let mut cache = self.cache.lock().expect("cache lock");
                    for (title, reading) in chunk.iter().cloned().zip(readings) {
                        cache.insert(title, reading);
                    }
                }
                Err(e) if miscounted(&e) => {
                    if chunk.len() > MIN_SPLIT {
                        split(chunk, &mut work);
                    } else {
                        // Left to the built-in reader; the other chunks are still read.
                        skipped = Some(e);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(e) = skipped {
            return Err(e);
        }
        collect(titles, &self.cache)
    }

    /// Market readings (theme and asset effects) for `titles`, in order, cached likewise.
    pub async fn read_market(
        &self,
        titles: &[String],
    ) -> Result<Vec<MarketReading>, ProviderError> {
        let missing = missing(titles, &self.market_cache);
        let mut work: Vec<&[String]> = missing.chunks(BATCH).rev().collect();
        let mut skipped = None;
        while let Some(chunk) = work.pop() {
            let content = match self.chat(MARKET_PROMPT, chunk).await {
                Ok(c) => c,
                // A big batch that times out is tried again in halves (#240).
                Err(e) if timed_out(&e) && chunk.len() > MIN_SPLIT => {
                    split(chunk, &mut work);
                    continue;
                }
                Err(e) => return Err(e),
            };
            match parse_market_reply(&content, chunk.len()) {
                Ok(readings) => {
                    *self.last_ok.lock().expect("ok lock") = Some(chrono::Utc::now());
                    let mut cache = self.market_cache.lock().expect("cache lock");
                    for (title, reading) in chunk.iter().cloned().zip(readings) {
                        cache.insert(title, reading);
                    }
                }
                Err(e) if miscounted(&e) => {
                    if chunk.len() > MIN_SPLIT {
                        split(chunk, &mut work);
                    } else {
                        // Left to the built-in reader; the other chunks are still read.
                        skipped = Some(e);
                    }
                }
                Err(e) => return Err(e),
            }
        }
        if let Some(e) = skipped {
            return Err(e);
        }
        collect(titles, &self.market_cache)
    }
}

/// An error with its causes ("error sending request" alone doesn't say whether it was a
/// timeout, DNS or a reset connection).
fn with_causes(e: &dyn std::error::Error) -> String {
    let mut out = e.to_string();
    let mut source = e.source();
    while let Some(s) = source {
        out.push_str(": ");
        out.push_str(&s.to_string());
        source = s.source();
    }
    out
}

/// A reply that skipped or merged headlines (seen in production on 30 Nov 2026, every minute
/// of the session) is read again in two halves, down to one headline, so one awkward headline
/// costs a few retries instead of the whole batch falling back to the built-in reader.
fn miscounted(e: &ProviderError) -> bool {
    e.to_string().contains("wrong number of readings")
}

/// A request that ran out of time (reqwest names it in the error's causes).
fn timed_out(e: &ProviderError) -> bool {
    e.to_string().contains("timed out")
}

fn split<'a>(chunk: &'a [String], work: &mut Vec<&'a [String]>) {
    let (a, b) = chunk.split_at(chunk.len() / 2);
    work.push(b);
    work.push(a);
}

/// Background batches go out at most this often: at most 480 a day (25 headlines each), within
/// two free keys' daily quota (about 500 each). On 30 Nov 2026 a 5-second pace with the
/// minute-by-minute desk spent both keys by 12:09 IST, leaving the afternoon to the built-in
/// reader. New headlines show at once with the built-in reading and get the model's within a
/// few minutes.
pub const PACE: Duration = Duration::from_secs(180);
/// Background batches each key may spend a day: about half of a free key's ~500 requests,
/// leaving room for the brief and for retries.
pub const BATCHES_PER_KEY: u64 = 240;

/// How many keys a comma-separated `GM_LLM_API_KEY` holds.
pub fn keys_in(list: &str) -> usize {
    list.split(',')
        .filter(|k| !k.trim().is_empty())
        .count()
        .max(1)
}

/// The background pace that spends at most `BATCHES_PER_KEY` a day per key: 6 minutes with one
/// key, 3 with two (`PACE`), 2 with three.
pub fn pace_for(keys: usize) -> Duration {
    Duration::from_secs(86_400 / (BATCHES_PER_KEY * keys.max(1) as u64))
}
/// A miscounted reply is split no further than this many headlines, so one awkward headline
/// costs a few calls, not a call per headline.
const MIN_SPLIT: usize = 4;

impl LlmReader {
    /// What the model has already read, without asking it anything.
    /// Readings kept from before a restart, so they aren't asked for again.
    pub fn remember(
        &self,
        company: impl IntoIterator<Item = (String, Reading)>,
        market: impl IntoIterator<Item = (String, MarketReading)>,
    ) {
        self.cache.lock().expect("cache lock").extend(company);
        self.market_cache.lock().expect("cache lock").extend(market);
    }

    pub fn cached(&self, titles: &[String]) -> Vec<Option<Reading>> {
        let cache = self.cache.lock().expect("cache lock");
        titles.iter().map(|t| cache.get(t).cloned()).collect()
    }

    pub fn cached_market(&self, titles: &[String]) -> Vec<Option<MarketReading>> {
        let cache = self.market_cache.lock().expect("cache lock");
        titles.iter().map(|t| cache.get(t).cloned()).collect()
    }

    /// Reads the titles not yet read in the background, paced, so no request waits for the
    /// model. `market` picks the market prompt. Failures are logged; the built-in reader covers.
    pub fn read_in_background(&self, titles: &[String], market: bool) {
        use std::sync::atomic::Ordering;
        {
            let done_company = self.cache.lock().expect("cache lock");
            let done_market = self.market_cache.lock().expect("cache lock");
            let mut pending = self.pending.lock().expect("pending lock");
            let mut queue = self.queue.lock().expect("queue lock");
            for t in titles {
                let done = if market {
                    done_market.contains_key(t)
                } else {
                    done_company.contains_key(t)
                };
                if !done && pending.insert((market, t.clone())) {
                    queue.push_back((market, t.clone()));
                }
            }
            if queue.is_empty() {
                return;
            }
        }
        if self.worker.swap(true, Ordering::SeqCst) {
            return; // the worker running already will get to them
        }
        let reader = self.clone();
        tokio::spawn(async move {
            // The kinds take turns, so the desk's market headlines never wait behind a long run
            // of company headlines (one batch every PACE).
            let mut last_market = false;
            loop {
                // Up to BATCH titles of one kind (market or company): the other kind than last
                // time if any is waiting, else whatever is at the front.
                let next: Option<(bool, Vec<String>)> = {
                    let mut queue = reader.queue.lock().expect("queue lock");
                    let other = queue.iter().any(|(m, _)| *m != last_market);
                    let pick = if other {
                        Some(!last_market)
                    } else {
                        queue.front().map(|(m, _)| *m)
                    };
                    pick.map(|market| {
                        let mut chunk = Vec::new();
                        queue.retain(|(m, t)| {
                            let take = *m == market && chunk.len() < BATCH;
                            if take {
                                chunk.push(t.clone());
                            }
                            !take
                        });
                        (market, chunk)
                    })
                };
                let Some((market, chunk)) = next else {
                    reader.worker.store(false, Ordering::SeqCst);
                    // A caller may have queued titles after the queue was seen empty.
                    let more = !reader.queue.lock().expect("queue lock").is_empty();
                    if more && !reader.worker.swap(true, Ordering::SeqCst) {
                        continue;
                    }
                    break;
                };
                let chunk = chunk.as_slice();
                let result = if market {
                    reader.read_market(chunk).await.map(|_| ())
                } else {
                    reader.read(chunk).await.map(|_| ())
                };
                let trouble = result.as_ref().err().map(|error| {
                    let text = error.to_string();
                    if text.contains("429") && text.contains("per day") {
                        DAILY_LIMIT.to_string()
                    } else if text.contains("429") {
                        "busy (rate limited); retrying shortly".to_string()
                    } else {
                        "unavailable just now".to_string()
                    }
                });
                last_market = market;
                match &result {
                    Err(error) => {
                        tracing::warn!(%error, market, "llm reader: batch failed; built-in reader covers it")
                    }
                    Ok(()) => {
                        tracing::info!(market, headlines = chunk.len(), "llm reader: batch read")
                    }
                }
                let wait = match trouble.as_deref() {
                    Some(DAILY_LIMIT) => DAILY_LIMIT_BACKOFF,
                    _ => reader.config.pace,
                };
                *reader.last_error.lock().expect("error lock") = trouble;
                {
                    let mut pending = reader.pending.lock().expect("pending lock");
                    for t in chunk {
                        pending.remove(&(market, t.clone()));
                    }
                }
                tokio::time::sleep(wait).await;
            }
        });
    }
}

const DAILY_LIMIT: &str = "over its free daily limit; it resets at midnight Pacific time (13:30 IST in winter, 12:30 IST in summer)";
/// After a "requests per day" refusal, wait this long before asking again rather than spending
/// every retry on a closed quota.
const DAILY_LIMIT_BACKOFF: Duration = Duration::from_secs(30 * 60);

fn missing<T>(titles: &[String], cache: &Mutex<HashMap<String, T>>) -> Vec<String> {
    let cache = cache.lock().expect("cache lock");
    let mut seen = std::collections::HashSet::new();
    titles
        .iter()
        .filter(|t| !cache.contains_key(*t) && seen.insert(t.as_str()))
        .cloned()
        .collect()
}

fn collect<T: Clone>(
    titles: &[String],
    cache: &Mutex<HashMap<String, T>>,
) -> Result<Vec<T>, ProviderError> {
    let cache = cache.lock().expect("cache lock");
    titles
        .iter()
        .map(|t| {
            cache
                .get(t)
                .cloned()
                .ok_or_else(|| ProviderError::Unavailable("llm reading missing".into()))
        })
        .collect()
}

/// The message in an error body: `{"error":{"message":..}}`, `[{"error":{..}}]` (Gemini), or text.
fn error_message(body: &str) -> String {
    let value: Option<serde_json::Value> = serde_json::from_str(body).ok();
    let error = value.as_ref().map(|v| match v {
        serde_json::Value::Array(items) => items.first().cloned().unwrap_or_default(),
        other => other.clone(),
    });
    error
        .as_ref()
        .and_then(|e| e["error"]["message"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| body.chars().take(200).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn debug_never_shows_a_key() {
        let config = LlmConfig {
            base_url: "https://x".into(),
            model: "m".into(),
            api_key: Some("sk-secret-one,sk-secret-two".into()),
            pace: Duration::ZERO,
        };
        let shown = format!("{config:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("<2 key(s) hidden>"), "{shown}");
    }

    use super::*;

    #[test]
    fn the_pace_spends_each_keys_share_of_the_day() {
        assert_eq!(pace_for(1), Duration::from_secs(360));
        assert_eq!(pace_for(2), PACE);
        assert_eq!(pace_for(3), Duration::from_secs(120));
        assert_eq!(keys_in("a, b,c"), 3);
        assert_eq!(keys_in("a"), 1);
        assert_eq!(keys_in(" , "), 1);
    }

    #[test]
    fn market_replies_and_error_bodies() {
        let reply = "```json\n[{\"theme\":\"Commodities\",\"impacts\":[{\"asset\":\"crude\",\"direction\":1,\"reason\":\"Supply risk.\"},{\"asset\":\"omc\",\"direction\":-2}]},{\"theme\":\"Market report\"}]\n```";
        let r = parse_market_reply(reply, 2).unwrap();
        assert_eq!(r[0].0, "Commodities");
        assert_eq!(
            r[0].1,
            vec![
                ("crude".to_string(), 1, "Supply risk.".to_string()),
                ("omc".to_string(), -1, String::new())
            ]
        );
        assert!(r[1].1.is_empty());
        assert!(parse_market_reply(reply, 3).is_err());
        // Gemini sometimes answers {} for a headline with no effects.
        let sparse =
            parse_market_reply("[{}, {\"theme\": \"Rates\", \"impacts\": []}]", 2).unwrap();
        assert_eq!((sparse[0].0.as_str(), sparse[0].1.len()), ("", 0));
        // Gemini sends errors as an array.
        let gemini = r#"[{"error":{"code":503,"message":"This model is currently experiencing high demand.","status":"UNAVAILABLE"}}]"#;
        assert_eq!(
            error_message(gemini),
            "This model is currently experiencing high demand."
        );
        assert_eq!(
            error_message(r#"{"error":{"message":"bad key"}}"#),
            "bad key"
        );
        assert_eq!(error_message("oops"), "oops");
    }

    #[test]
    fn replies_are_validated_and_clamped() {
        let reply = "Here you go:\n[{\"kind\":\"legal\",\"direction\":1,\"materiality\":2,\"reason\":\"Probe dropped.\"},\
                     {\"kind\":\"weird\",\"direction\":-5,\"materiality\":9,\"reason\":\"Bad.\"}]";
        let r = parse_reply(reply, 2, "test-model").unwrap();
        assert_eq!(
            (r[0].kind.as_str(), r[0].direction, r[0].materiality),
            ("legal", 1, 2)
        );
        assert_eq!(
            (r[1].kind.as_str(), r[1].direction, r[1].materiality),
            ("general", -1, 3)
        );
        assert_eq!(r[0].reader, "test-model");
        assert!(parse_reply(reply, 3, "m").is_err(), "count must match");
        assert!(parse_reply("I cannot help with that.", 1, "m").is_err());
    }
}
