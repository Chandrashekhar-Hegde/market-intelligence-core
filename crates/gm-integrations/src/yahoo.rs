//! Yahoo Finance chart + search client.
//!
//! ponytail: unofficial public endpoints, free EOD + ~15 min delayed quotes. Fine for a
//! private beta; swap for a licensed feed if it rate-limits, blocks cloud IPs, or goes paid.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::{DateTime, NaiveDate, Utc};
use gm_domain::PriceBar;
use serde::{Deserialize, Serialize};

use crate::ProviderError;

pub const SOURCE: &str = "yahoo-chart-v8";
const BASE_URL: &str = "https://query1.finance.yahoo.com";
const USER_AGENT: &str = "Mozilla/5.0 (compatible; market-intelligence-core)";
/// Ranges Yahoo accepts for daily bars. Anything else is rejected before it reaches the network.
pub const VALID_RANGES: [&str; 9] = ["5d", "1mo", "3mo", "6mo", "1y", "2y", "5y", "10y", "max"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstrumentMeta {
    pub symbol: String,
    pub name: Option<String>,
    pub currency: Option<String>,
    pub exchange: Option<String>,
    pub instrument_type: Option<String>,
    pub timezone: Option<String>,
    /// Last traded price (delayed).
    pub last_price: Option<f64>,
    pub last_trade_at: Option<DateTime<Utc>>,
    /// Change and % change vs the previous session's close, as Yahoo reports them.
    pub change: Option<f64>,
    pub change_pct: Option<f64>,
    pub day_volume: Option<i64>,
    /// Regular session in progress at fetch time. Yahoo keeps the previous session's window on
    /// exchange holidays, so this is also false on holidays without a calendar of our own.
    pub market_open: bool,
    /// For US shares and ETFs (23/5 since 6 Dec 2026): "pre-market", "regular", "after-hours",
    /// "overnight" or "closed". None elsewhere: there `market_open` is the regular session.
    #[serde(default)]
    pub session: Option<String>,
    /// TradingView's name for this listing, when known (for the embedded live chart).
    pub tradingview_symbol: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CorporateAction {
    Dividend {
        date: NaiveDate,
        amount: f64,
    },
    Split {
        date: NaiveDate,
        numerator: f64,
        denominator: f64,
    },
}

impl CorporateAction {
    pub fn date(&self) -> NaiveDate {
        match self {
            Self::Dividend { date, .. } | Self::Split { date, .. } => *date,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartData {
    pub meta: InstrumentMeta,
    /// Completed daily bars, oldest first. `close` is split-adjusted; `adj_close` is split+dividend adjusted.
    pub bars: Vec<PriceBar>,
    pub corporate_actions: Vec<CorporateAction>,
    /// True when today's still-forming bar was removed because the session was open at fetch time.
    pub dropped_partial_bar: bool,
    /// Bad prints (a price that jumps away and straight back) removed before anyone uses the bars.
    #[serde(default)]
    pub bad_prints_removed: Vec<NaiveDate>,
    /// Splits or bonus issues the vendor hadn't adjusted for, applied here: (first bar at the
    /// new level, price ratio new ÷ old).
    #[serde(default)]
    pub splits_inferred: Vec<(NaiveDate, f64)>,
    pub source: String,
    pub fetched_at: DateTime<Utc>,
}

/// One intraday bar (1 or 5 minutes). Display-only: the analysis path stays on daily bars.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntradayPoint {
    /// Bar start, Unix seconds (UTC).
    pub t: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntradayData {
    pub meta: InstrumentMeta,
    /// "1m" or "5m".
    pub interval: String,
    /// The price today's change is measured from: last price minus Yahoo's day change. Yahoo's
    /// own `previousClose` can be stale (on 26 Nov 2026 it was two sessions old for NIFTY after a
    /// holiday), and for crypto the change is over 24 hours; this keeps the line and the change
    /// shown next to it consistent. Falls back to `chartPreviousClose`.
    pub previous_close: Option<f64>,
    /// Regular session window of the latest session (Unix seconds), when Yahoo gives one.
    pub session_start: Option<i64>,
    pub session_end: Option<i64>,
    pub points: Vec<IntradayPoint>,
    pub source: String,
    pub fetched_at: DateTime<Utc>,
}

/// Intraday ranges and the bar size used for each.
pub const INTRADAY_RANGES: [(&str, &str); 3] = [("1d", "1m"), ("5d", "5m"), ("1mo", "30m")];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub symbol: String,
    pub name: String,
    /// Display name of the exchange (NSE, BSE, NASDAQ, Tokyo, …).
    pub exchange: String,
    pub country: String,
    pub quote_type: String,
}

// ---- wire format -------------------------------------------------------------------------

#[derive(Deserialize)]
struct ChartEnvelope {
    chart: ChartBody,
}

#[derive(Deserialize)]
struct ChartBody {
    result: Option<Vec<ChartResult>>,
    error: Option<YahooError>,
}

#[derive(Deserialize)]
struct YahooError {
    code: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChartResult {
    meta: WireMeta,
    #[serde(default)]
    timestamp: Vec<i64>,
    indicators: Indicators,
    events: Option<WireEvents>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireMeta {
    symbol: String,
    currency: Option<String>,
    full_exchange_name: Option<String>,
    instrument_type: Option<String>,
    exchange_timezone_name: Option<String>,
    long_name: Option<String>,
    short_name: Option<String>,
    regular_market_price: Option<f64>,
    regular_market_time: Option<i64>,
    chart_previous_close: Option<f64>,
    fullday_change: Option<f64>,
    regular_market_change_percent: Option<f64>,
    regular_market_volume: Option<i64>,
    #[serde(default)]
    gmtoffset: i64,
    current_trading_period: Option<TradingPeriods>,
}

#[derive(Deserialize)]
struct TradingPeriods {
    regular: Option<TradingPeriod>,
}

#[derive(Deserialize)]
pub struct TradingPeriod {
    start: i64,
    end: i64,
}

#[derive(Deserialize)]
struct Indicators {
    quote: Vec<WireQuote>,
    adjclose: Option<Vec<WireAdjClose>>,
}

#[derive(Deserialize)]
struct WireQuote {
    #[serde(default)]
    open: Vec<Option<f64>>,
    #[serde(default)]
    high: Vec<Option<f64>>,
    #[serde(default)]
    low: Vec<Option<f64>>,
    #[serde(default)]
    close: Vec<Option<f64>>,
    #[serde(default)]
    volume: Vec<Option<i64>>,
}

#[derive(Deserialize)]
struct WireAdjClose {
    #[serde(default)]
    adjclose: Vec<Option<f64>>,
}

#[derive(Deserialize)]
struct WireEvents {
    #[serde(default)]
    dividends: BTreeMap<String, WireDividend>,
    #[serde(default)]
    splits: BTreeMap<String, WireSplit>,
}

#[derive(Deserialize)]
struct WireDividend {
    amount: f64,
    date: i64,
}

#[derive(Deserialize)]
struct WireSplit {
    date: i64,
    numerator: f64,
    denominator: f64,
}

#[derive(Deserialize)]
struct SearchEnvelope {
    // No serde default: a body without `quotes` (an error object, a block page) is an upstream
    // failure, not "no matches". Defaulting it hid exactly that in production (Nov 2026).
    quotes: Option<Vec<WireSearchQuote>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireSearchQuote {
    symbol: Option<String>,
    shortname: Option<String>,
    longname: Option<String>,
    exchange: Option<String>,
    exch_disp: Option<String>,
    quote_type: Option<String>,
}

// ---- parsing (pure, tested against recorded responses) -----------------------------------

fn local_date(ts: i64, gmtoffset: i64) -> Option<NaiveDate> {
    DateTime::from_timestamp(ts + gmtoffset, 0).map(|dt| dt.date_naive())
}

/// Parse a v8 chart response. `now` decides whether the last bar is a still-forming session bar.
fn chart_result(body: &str) -> Result<ChartResult, ProviderError> {
    let envelope: ChartEnvelope = serde_json::from_str(body).map_err(|e| {
        let snippet = body.chars().take(200).collect::<String>();
        ProviderError::Unavailable(format!("malformed chart response ({e}): {snippet}"))
    })?;
    if let Some(error) = envelope.chart.error {
        let code = error.code.unwrap_or_default();
        let description = error.description.unwrap_or_default();
        return Err(if code == "Not Found" {
            ProviderError::SymbolNotFound(description)
        } else {
            ProviderError::Unavailable(format!("{code}: {description}"))
        });
    }
    envelope
        .chart
        .result
        .and_then(|mut results| results.pop())
        .ok_or_else(|| ProviderError::Unavailable("empty chart result".to_string()))
}

fn instrument_meta(meta: &WireMeta, market_open: bool) -> InstrumentMeta {
    let session = us_listing(meta).then(|| {
        us_session(
            Utc::now().timestamp(),
            meta.gmtoffset,
            regular_session(meta),
        )
        .to_string()
    });
    // A US share trades in all four sessions, not only the regular one.
    let market_open = session.as_deref().map_or(market_open, |s| s != "closed");
    InstrumentMeta {
        symbol: meta.symbol.clone(),
        name: meta.long_name.clone().or_else(|| meta.short_name.clone()),
        currency: meta.currency.clone(),
        exchange: meta.full_exchange_name.clone(),
        instrument_type: meta.instrument_type.clone(),
        timezone: meta.exchange_timezone_name.clone(),
        last_price: meta.regular_market_price,
        last_trade_at: meta
            .regular_market_time
            .and_then(|ts| DateTime::from_timestamp(ts, 0)),
        change: meta.fullday_change,
        change_pct: meta.regular_market_change_percent,
        day_volume: meta.regular_market_volume,
        market_open,
        session,
        tradingview_symbol: crate::markets::tradingview_symbol(&meta.symbol),
    }
}

/// A share or ETF listed in New York (Nasdaq, NYSE and the rest): these trade 23/5.
fn us_listing(meta: &WireMeta) -> bool {
    meta.exchange_timezone_name.as_deref() == Some("America/New_York")
        && matches!(meta.instrument_type.as_deref(), Some("EQUITY" | "ETF"))
}

/// The US session at `now_ts` (0.28). Since 6 Dec 2026 Nasdaq and NYSE Arca trade US shares 23
/// hours a day, Sunday 21:00 to Friday 20:00 New York time: overnight 21:00–04:00 (limit orders
/// only), pre-market 04:00–09:30, regular 09:30–16:00, after-hours 16:00–20:00, a pause
/// 20:00–21:00. `gmtoffset` is New York's offset from UTC now (Yahoo's, so daylight saving
/// follows it). A weekday whose regular period Yahoo dates to an earlier day is a holiday.
pub fn us_session(now_ts: i64, gmtoffset: i64, regular: Option<&TradingPeriod>) -> &'static str {
    use chrono::{Datelike, Weekday};
    let local = now_ts + gmtoffset;
    let Some(t) = DateTime::from_timestamp(local, 0) else {
        return "closed";
    };
    let minutes = (local.rem_euclid(86_400) / 60) as u32;
    let day = t.weekday();
    let holiday = regular.is_some_and(|r| {
        DateTime::from_timestamp(r.start + gmtoffset, 0)
            .is_some_and(|d| d.date_naive() < t.date_naive())
    }) && (4 * 60..20 * 60).contains(&minutes);
    match (day, minutes) {
        (Weekday::Sat, _) => "closed",
        (Weekday::Sun, m) if m < 21 * 60 => "closed",
        (Weekday::Fri, m) if m >= 20 * 60 => "closed",
        _ if holiday => "closed",
        (_, m) if !(4 * 60..21 * 60).contains(&m) => "overnight",
        (_, m) if m < 9 * 60 + 30 => "pre-market",
        (_, m) if m < 16 * 60 => "regular",
        (_, m) if m < 20 * 60 => "after-hours",
        _ => "closed",
    }
}

fn regular_session(meta: &WireMeta) -> Option<&TradingPeriod> {
    meta.current_trading_period
        .as_ref()
        .and_then(|periods| periods.regular.as_ref())
}

/// Parse a v8 chart response at an intraday interval. Rows with any missing price are gaps in
/// trading (Yahoo emits all-null minutes), not bars.
pub fn parse_intraday(
    body: &str,
    interval: &str,
    now: DateTime<Utc>,
) -> Result<IntradayData, ProviderError> {
    let result = chart_result(body)?;
    let quote = result
        .indicators
        .quote
        .first()
        .ok_or_else(|| ProviderError::Unavailable("chart has no quote block".to_string()))?;
    let at = |v: &[Option<f64>], i: usize| v.get(i).copied().flatten();
    let points = result
        .timestamp
        .iter()
        .enumerate()
        .filter_map(|(i, &t)| {
            Some(IntradayPoint {
                t,
                open: at(&quote.open, i)?,
                high: at(&quote.high, i)?,
                low: at(&quote.low, i)?,
                close: at(&quote.close, i)?,
                volume: quote.volume.get(i).copied().flatten().unwrap_or(0),
            })
        })
        .collect();
    let session = regular_session(&result.meta);
    let now_ts = now.timestamp();
    let market_open = session.is_some_and(|s| now_ts >= s.start && now_ts < s.end);
    Ok(IntradayData {
        meta: instrument_meta(&result.meta, market_open),
        interval: interval.to_string(),
        previous_close: match (result.meta.regular_market_price, result.meta.fullday_change) {
            (Some(price), Some(change)) => Some(price - change),
            _ => result.meta.chart_previous_close,
        },
        session_start: session.map(|s| s.start),
        session_end: session.map(|s| s.end),
        points,
        source: SOURCE.to_string(),
        fetched_at: now,
    })
}

pub fn parse_chart(body: &str, now: DateTime<Utc>) -> Result<ChartData, ProviderError> {
    let result = chart_result(body)?;
    let meta = &result.meta;
    let offset = meta.gmtoffset;
    let quote = result
        .indicators
        .quote
        .first()
        .ok_or_else(|| ProviderError::Unavailable("chart has no quote block".to_string()))?;
    let adj = result
        .indicators
        .adjclose
        .as_ref()
        .and_then(|blocks| blocks.first())
        .map(|block| block.adjclose.as_slice())
        .unwrap_or(&[]);
    let at = |v: &[Option<f64>], i: usize| v.get(i).copied().flatten();

    // BTreeMap keyed by date: sorts, and Yahoo's occasional duplicate last row keeps the later one.
    let mut by_date = BTreeMap::new();
    let last = result.timestamp.len().saturating_sub(1);
    for (i, ts) in result.timestamp.iter().enumerate() {
        // Yahoo sends the latest day's open, high and low but leaves its close empty until it
        // settles the bar (often a day later; seen 2 Dec 2026), while the quote block already
        // has the last price of that day. Without this the analysis ran a session behind.
        let close = at(&quote.close, i).or_else(|| {
            (i == last)
                .then(|| meta.regular_market_time.and_then(|t| local_date(t, offset)))
                .flatten()
                .filter(|d| Some(*d) == local_date(*ts, offset))
                .and(meta.regular_market_price)
        });
        let (Some(date), Some(open), Some(high), Some(low), Some(close)) = (
            local_date(*ts, offset),
            at(&quote.open, i),
            at(&quote.high, i),
            at(&quote.low, i),
            close,
        ) else {
            continue; // Yahoo emits all-null rows for non-trading days; they are not bars.
        };
        by_date.insert(
            date,
            PriceBar {
                symbol: meta.symbol.clone(),
                date,
                open,
                high,
                low,
                close,
                // A close taken from the last price is also the adjusted one: adjustments only
                // ever rescale the days before a dividend or split, never the latest.
                adj_close: at(adj, i).or_else(|| at(&quote.close, i).is_none().then_some(close)),
                volume: quote.volume.get(i).copied().flatten().unwrap_or(0),
                source: SOURCE.to_string(),
            },
        );
    }
    let mut bars = by_date.into_values().collect::<Vec<_>>();
    let bad_prints_removed = gm_domain::quality::bad_prints(&bars);
    bars.retain(|b| !bad_prints_removed.contains(&b.date));
    // Only shares and funds split; a jump in a currency, futures (a contract roll) or index
    // series is a real move.
    let class = gm_domain::asset::classify(
        &meta.symbol,
        meta.instrument_type.as_deref(),
        meta.long_name.as_deref().or(meta.short_name.as_deref()),
    );
    let splits_inferred = if gm_domain::asset::can_split(class) {
        gm_domain::quality::unrecorded_splits(&bars)
    } else {
        Vec::new()
    };
    gm_domain::quality::apply_splits(&mut bars, &splits_inferred);

    let session = regular_session(meta);
    let now_ts = now.timestamp();
    let market_open = session.is_some_and(|s| now_ts >= s.start && now_ts < s.end);
    let mut dropped_partial_bar = false;
    if let Some(session) = session
        && now_ts >= session.start
        && now_ts < session.end
        && bars.last().map(|bar| bar.date) == local_date(session.start, offset)
    {
        bars.pop();
        dropped_partial_bar = true;
    }

    let mut corporate_actions = Vec::new();
    if let Some(events) = &result.events {
        for dividend in events.dividends.values() {
            if let Some(date) = local_date(dividend.date, offset) {
                corporate_actions.push(CorporateAction::Dividend {
                    date,
                    amount: dividend.amount,
                });
            }
        }
        for split in events.splits.values() {
            if let Some(date) = local_date(split.date, offset) {
                corporate_actions.push(CorporateAction::Split {
                    date,
                    numerator: split.numerator,
                    denominator: split.denominator,
                });
            }
        }
    }
    corporate_actions.sort_by_key(CorporateAction::date);

    Ok(ChartData {
        meta: instrument_meta(meta, market_open),
        bars,
        corporate_actions,
        dropped_partial_bar,
        bad_prints_removed,
        splits_inferred,
        source: SOURCE.to_string(),
        fetched_at: now,
    })
}

/// Instrument types the analysis engine can work with (any exchange). Options are excluded:
/// their prices are driven by the underlying and expiry, not a return process of their own.
const ANALYSABLE_TYPES: [&str; 7] = [
    "EQUITY",
    "ETF",
    "INDEX",
    "MUTUALFUND",
    "CRYPTOCURRENCY",
    "CURRENCY",
    "FUTURE",
];

/// Parse a search response: every exchange, analysable instrument types only.
pub fn parse_search(body: &str) -> Result<Vec<SearchHit>, ProviderError> {
    let snippet = || body.chars().take(200).collect::<String>();
    let envelope: SearchEnvelope = serde_json::from_str(body).map_err(|e| {
        ProviderError::Unavailable(format!("malformed search response ({e}): {}", snippet()))
    })?;
    let quotes = envelope.quotes.ok_or_else(|| {
        ProviderError::Unavailable(format!("search response has no quotes: {}", snippet()))
    })?;
    let raw_count = quotes.len();
    let hits = quotes
        .into_iter()
        .filter(|q| {
            q.quote_type
                .as_deref()
                .is_some_and(|t| ANALYSABLE_TYPES.contains(&t))
        })
        .filter_map(|q| {
            let symbol = q.symbol?;
            let (exchange, country) =
                crate::markets::listing_market(&symbol, q.exchange.as_deref());
            let display = if exchange == "Other" {
                q.exch_disp.or(q.exchange)?
            } else {
                exchange.to_string()
            };
            Some(SearchHit {
                name: q.longname.or(q.shortname).unwrap_or_else(|| symbol.clone()),
                symbol,
                exchange: display,
                country: country.to_string(),
                quote_type: q.quote_type.unwrap_or_default(),
            })
        })
        .collect::<Vec<_>>();
    if raw_count > 0 && hits.is_empty() {
        tracing::warn!(raw_count, body = %snippet(), "search returned quotes but none were usable");
    }
    Ok(hits)
}

/// Symbols reach a URL path, so they are whitelisted: Yahoo tickers are short and use
/// A-Z 0-9 ^ & . - _ and = (FX `INR=X`, futures `GC=F`).
pub fn validate_symbol(symbol: &str) -> Result<String, ProviderError> {
    let symbol = symbol.trim().to_uppercase();
    let ok = (1..=32).contains(&symbol.len())
        && symbol
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "^&.-_=".contains(c));
    if ok {
        Ok(symbol)
    } else {
        Err(ProviderError::InvalidRequest(format!(
            "invalid symbol: {symbol:?}"
        )))
    }
}

pub fn validate_range(range: &str) -> Result<&'static str, ProviderError> {
    VALID_RANGES
        .iter()
        .find(|valid| **valid == range)
        .copied()
        .ok_or_else(|| {
            ProviderError::InvalidRequest(format!(
                "invalid range {range:?}; expected one of {}",
                VALID_RANGES.join(", ")
            ))
        })
}

// ---- fundamentals ---------------------------------------------------------------------------

/// The statement lines asked for, without Yahoo's `annual`/`quarterly` prefix: what the quality
/// metrics (#87) and the investor formulas (#176: Piotroski, Altman, Greenblatt, Graham) need.
pub const FUNDAMENTAL_FIELDS: &[&str] = &[
    "TotalRevenue",
    // Since Dec 2026 Yahoo returns TotalRevenue empty and serves sales here instead.
    "OperatingRevenue",
    "GrossProfit",
    "OperatingIncome",
    "EBIT",
    "NetIncome",
    "PretaxIncome",
    "TaxProvision",
    "InterestExpense",
    "DepreciationAndAmortization",
    "TotalAssets",
    "CurrentAssets",
    "CurrentLiabilities",
    "CashAndCashEquivalents",
    "LongTermDebt",
    "TotalDebt",
    "StockholdersEquity",
    "RetainedEarnings",
    "OrdinarySharesNumber",
    "OperatingCashFlow",
    "CapitalExpenditure",
    "FreeCashFlow",
];

/// One reporting period: its end date and the lines Yahoo had for it (in `currency`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Period {
    pub end: NaiveDate,
    pub values: BTreeMap<String, f64>,
}

/// A company's statements from Yahoo's fundamentals time series: about four years of annual
/// figures and five quarters (all Yahoo serves free). Empty for indices, funds and currencies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fundamentals {
    pub symbol: String,
    pub currency: Option<String>,
    /// Oldest first.
    pub annual: Vec<Period>,
    pub quarterly: Vec<Period>,
}

pub fn parse_fundamentals(symbol: &str, body: &str) -> Result<Fundamentals, ProviderError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| {
        ProviderError::Unavailable(format!("yahoo fundamentals: {e}: {}", snippet(body)))
    })?;
    let ts = &v["timeseries"];
    if !ts["error"].is_null() || !ts["result"].is_array() {
        // Never read a body we don't understand as "no statements" (AGENTS.md gotcha).
        return Err(ProviderError::Unavailable(format!(
            "yahoo fundamentals: {}",
            snippet(body)
        )));
    }
    let mut currency = None;
    let mut annual: BTreeMap<NaiveDate, BTreeMap<String, f64>> = BTreeMap::new();
    let mut quarterly = annual.clone();
    for r in ts["result"].as_array().into_iter().flatten() {
        let Some(kind) = r["meta"]["type"][0].as_str() else {
            continue;
        };
        let (into, field) = match (kind.strip_prefix("annual"), kind.strip_prefix("quarterly")) {
            (Some(f), _) => (&mut annual, f),
            (_, Some(f)) => (&mut quarterly, f),
            _ => continue,
        };
        for point in r[kind].as_array().into_iter().flatten() {
            let (Some(date), Some(raw)) = (
                point["asOfDate"]
                    .as_str()
                    .and_then(|d| d.parse::<NaiveDate>().ok()),
                point["reportedValue"]["raw"].as_f64(),
            ) else {
                continue; // Yahoo pads missing periods with null.
            };
            if currency.is_none() {
                currency = point["currencyCode"].as_str().map(str::to_string);
            }
            let values = into.entry(date).or_default();
            if field == "OperatingRevenue" {
                // Revenue when TotalRevenue is missing (Yahoo, Dec 2026); TotalRevenue wins.
                values.entry("TotalRevenue".to_string()).or_insert(raw);
            } else {
                values.insert(field.to_string(), raw);
            }
        }
    }
    let periods = |m: BTreeMap<NaiveDate, BTreeMap<String, f64>>| {
        m.into_iter()
            .map(|(end, values)| Period { end, values })
            .collect()
    };
    Ok(Fundamentals {
        symbol: symbol.to_string(),
        currency,
        annual: periods(annual),
        quarterly: periods(quarterly),
    })
}

fn snippet(body: &str) -> String {
    body.chars().take(200).collect()
}

// ---- company (quoteSummary) -------------------------------------------------------------------

/// What Yahoo says about a company (0.26): what it does, its debt, growth and margins, who holds
/// it, and its insiders' trades. Yahoo gives no buy or sell side for Indian insider trades.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CompanyProfile {
    pub sector: Option<String>,
    pub industry: Option<String>,
    pub summary: Option<String>,
    pub officers: Vec<Officer>,
    pub total_debt: Option<f64>,
    pub total_cash: Option<f64>,
    pub debt_to_equity: Option<f64>,
    pub revenue: Option<f64>,
    pub revenue_growth: Option<f64>,
    pub earnings_growth: Option<f64>,
    pub profit_margin: Option<f64>,
    pub insiders_held: Option<f64>,
    pub institutions_held: Option<f64>,
    pub insider_trades: Vec<InsiderTrade>,
    /// The business's numbers (0.27): what it keeps, what it earns, what the market pays.
    #[serde(default)]
    pub business: Business,
}

/// Yahoo's latest business numbers (fractions; multiples as they are). Analyst figures are often
/// missing for small companies.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Business {
    pub industry_key: Option<String>,
    pub employees: Option<f64>,
    pub ebitda: Option<f64>,
    pub ebitda_margin: Option<f64>,
    pub gross_margin: Option<f64>,
    pub operating_margin: Option<f64>,
    pub roe: Option<f64>,
    pub free_cash_flow: Option<f64>,
    pub ev_to_ebitda: Option<f64>,
    pub price_to_book: Option<f64>,
    pub analyst_target: Option<f64>,
    pub analysts: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Officer {
    pub name: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InsiderTrade {
    pub name: String,
    pub relation: String,
    pub shares: f64,
    pub date: Option<String>,
}

pub fn parse_company(symbol: &str, body: &str) -> Result<CompanyProfile, ProviderError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| {
        ProviderError::Unavailable(format!("quoteSummary {symbol}: {e}: {}", snippet(body)))
    })?;
    let r = &v["quoteSummary"]["result"][0];
    if r.is_null() {
        return Err(ProviderError::Unavailable(format!(
            "quoteSummary {symbol}: no result: {}",
            snippet(body)
        )));
    }
    let raw = |x: &serde_json::Value| x["raw"].as_f64().or_else(|| x.as_f64());
    let text = |x: &serde_json::Value| x.as_str().filter(|s| !s.is_empty()).map(String::from);
    let p = &r["assetProfile"];
    let f = &r["financialData"];
    let h = &r["majorHoldersBreakdown"];
    let k = &r["defaultKeyStatistics"];
    let business = Business {
        industry_key: text(&p["industryKey"]),
        employees: raw(&p["fullTimeEmployees"]),
        ebitda: raw(&f["ebitda"]),
        ebitda_margin: raw(&f["ebitdaMargins"]),
        gross_margin: raw(&f["grossMargins"]),
        operating_margin: raw(&f["operatingMargins"]),
        roe: raw(&f["returnOnEquity"]),
        free_cash_flow: raw(&f["freeCashflow"]),
        ev_to_ebitda: raw(&k["enterpriseToEbitda"]),
        price_to_book: raw(&k["priceToBook"]),
        analyst_target: raw(&f["targetMeanPrice"]),
        analysts: raw(&f["numberOfAnalystOpinions"]),
    };
    Ok(CompanyProfile {
        business,
        sector: text(&p["sector"]),
        industry: text(&p["industry"]),
        summary: text(&p["longBusinessSummary"]),
        officers: p["companyOfficers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| {
                Some(Officer {
                    name: text(&o["name"])?,
                    title: text(&o["title"]).unwrap_or_default(),
                })
            })
            .collect(),
        total_debt: raw(&f["totalDebt"]),
        total_cash: raw(&f["totalCash"]),
        // Yahoo gives debt to equity in percent.
        debt_to_equity: raw(&f["debtToEquity"]).map(|x| x / 100.0),
        revenue: raw(&f["totalRevenue"]),
        revenue_growth: raw(&f["revenueGrowth"]),
        earnings_growth: raw(&f["earningsGrowth"]),
        profit_margin: raw(&f["profitMargins"]),
        insiders_held: raw(&h["insidersPercentHeld"]),
        institutions_held: raw(&h["institutionsPercentHeld"]),
        insider_trades: r["insiderTransactions"]["transactions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some(InsiderTrade {
                    name: text(&t["filerName"])?,
                    relation: text(&t["filerRelation"]).unwrap_or_default(),
                    shares: raw(&t["shares"]).unwrap_or(0.0),
                    date: t["startDate"]["fmt"].as_str().map(String::from),
                })
            })
            .collect(),
    })
}

// ---- client --------------------------------------------------------------------------------

type ChartCache = HashMap<(String, &'static str), (Instant, Arc<ChartData>)>;
type IntradayCache = HashMap<(String, &'static str), (Instant, Arc<IntradayData>)>;
type FundamentalsCache = HashMap<String, (Instant, Arc<Fundamentals>)>;
type CompanyCache = HashMap<String, (Instant, Arc<CompanyProfile>)>;
/// Search answers by (query, region), kept `SEARCH_TTL` so typing the same letters again is instant.
type SearchCache = HashMap<(String, String), (Instant, Vec<SearchHit>)>;
const SEARCH_TTL: Duration = Duration::from_secs(600);

#[derive(Clone)]
pub struct YahooClient {
    http: reqwest::Client,
    base_url: String,
    // ponytail: unbounded in-process cache, fine for one instance + a private beta.
    // Move to Postgres/Redis when there are multiple instances or the key space grows.
    cache: Arc<Mutex<ChartCache>>,
    intraday_cache: Arc<Mutex<IntradayCache>>,
    fundamentals_cache: Arc<Mutex<FundamentalsCache>>,
    company_cache: Arc<Mutex<CompanyCache>>,
    search_cache: Arc<Mutex<SearchCache>>,
    /// Yahoo's session cookie and crumb for quoteSummary, kept 6 hours.
    crumb: Arc<Mutex<Option<(Instant, String, String)>>>,
}

impl Default for YahooClient {
    fn default() -> Self {
        Self::new(BASE_URL)
    }
}

impl YahooClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(10))
            .build()
            .expect("static reqwest config is valid");
        Self {
            http,
            base_url: base_url.into(),
            cache: Arc::default(),
            intraday_cache: Arc::default(),
            fundamentals_cache: Arc::default(),
            company_cache: Arc::default(),
            search_cache: Arc::default(),
            crumb: Arc::default(),
        }
    }

    /// Daily bars + corporate actions. Short ranges are cached briefly (they carry the delayed
    /// quote); long ranges change at most once a day.
    pub async fn chart(&self, symbol: &str, range: &str) -> Result<Arc<ChartData>, ProviderError> {
        let symbol = validate_symbol(symbol)?;
        let range = validate_range(range)?;
        let ttl = Duration::from_secs(if matches!(range, "5d" | "1mo") {
            60
        } else {
            15 * 60
        });
        let key = (symbol.clone(), range);
        if let Some((at, data)) = self.cache.lock().expect("cache lock").get(&key)
            && at.elapsed() < ttl
        {
            return Ok(Arc::clone(data));
        }
        let data = self.chart_uncached(&symbol, range).await?;
        self.cache
            .lock()
            .expect("cache lock")
            .insert(key, (Instant::now(), Arc::clone(&data)));
        Ok(data)
    }

    /// The same daily bars without keeping them: for sweeps over many symbols (the other
    /// exchanges' index members), which would otherwise fill the cache for good.
    pub async fn chart_uncached(
        &self,
        symbol: &str,
        range: &str,
    ) -> Result<Arc<ChartData>, ProviderError> {
        let symbol = validate_symbol(symbol)?;
        let range = validate_range(range)?;
        let mut url = reqwest::Url::parse(&self.base_url)
            .map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| ProviderError::InvalidRequest("base url cannot be a base".to_string()))?
            .extend(["v8", "finance", "chart", &symbol]);
        url.query_pairs_mut()
            .append_pair("range", range)
            .append_pair("interval", "1d")
            .append_pair("events", "div,splits");
        let body = self.get_with_retry(url).await?;
        Ok(Arc::new(parse_chart(&body, Utc::now())?))
    }

    /// Today's (or the last session's) 1-minute bars, or 5 days of 5-minute bars. Cached for
    /// 30 s: the live stream fills the gap between refreshes.
    pub async fn intraday(
        &self,
        symbol: &str,
        range: &str,
    ) -> Result<Arc<IntradayData>, ProviderError> {
        let symbol = validate_symbol(symbol)?;
        let (range, interval) = INTRADAY_RANGES
            .iter()
            .find(|(r, _)| *r == range)
            .copied()
            .ok_or_else(|| {
                ProviderError::InvalidRequest(format!(
                    "invalid intraday range {range:?}; expected 1d, 5d or 1mo"
                ))
            })?;
        let key = (symbol.clone(), range);
        if let Some((at, data)) = self.intraday_cache.lock().expect("cache lock").get(&key)
            && at.elapsed() < Duration::from_secs(30)
        {
            return Ok(Arc::clone(data));
        }
        let mut url = reqwest::Url::parse(&self.base_url)
            .map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| ProviderError::InvalidRequest("base url cannot be a base".to_string()))?
            .extend(["v8", "finance", "chart", &symbol]);
        url.query_pairs_mut()
            .append_pair("range", range)
            .append_pair("interval", interval);
        let body = self.get_with_retry(url).await?;
        let data = Arc::new(parse_intraday(&body, interval, Utc::now())?);
        self.intraday_cache
            .lock()
            .expect("cache lock")
            .insert(key, (Instant::now(), Arc::clone(&data)));
        Ok(data)
    }

    /// Yahoo's session cookie and crumb, which quoteSummary needs (0.26). The cookie comes
    /// from fc.yahoo.com for Yahoo itself, or `<base>/fc` for a test stub.
    async fn crumb(&self, fresh: bool) -> Result<(String, String), ProviderError> {
        if !fresh
            && let Some((at, cookie, crumb)) = self.crumb.lock().expect("crumb lock").as_ref()
            && at.elapsed() < Duration::from_secs(6 * 3600)
        {
            return Ok((cookie.clone(), crumb.clone()));
        }
        let cookie_url = if self.base_url == BASE_URL {
            "https://fc.yahoo.com".to_string()
        } else {
            format!("{}/fc", self.base_url)
        };
        let resp = self
            .http
            .get(&cookie_url)
            .send()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("yahoo cookie: {e}")))?;
        let cookie: String = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok()?.split(';').next().map(String::from))
            .collect::<Vec<_>>()
            .join("; ");
        let crumb = self
            .http
            .get(format!("{}/v1/test/getcrumb", self.base_url))
            .header(reqwest::header::COOKIE, &cookie)
            .send()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("yahoo crumb: {e}")))?
            .text()
            .await
            .map_err(|e| ProviderError::Unavailable(format!("yahoo crumb: {e}")))?;
        if crumb.is_empty() || crumb.len() > 40 || crumb.contains('<') {
            return Err(ProviderError::Unavailable(format!(
                "yahoo crumb: {}",
                snippet(&crumb)
            )));
        }
        *self.crumb.lock().expect("crumb lock") =
            Some((Instant::now(), cookie.clone(), crumb.clone()));
        Ok((cookie, crumb))
    }

    /// What Yahoo says about a company (`CompanyProfile`). Kept a day.
    pub async fn company(&self, symbol: &str) -> Result<Arc<CompanyProfile>, ProviderError> {
        let symbol = validate_symbol(symbol)?;
        if let Some((at, data)) = self.company_cache.lock().expect("cache lock").get(&symbol)
            && at.elapsed() < Duration::from_secs(24 * 3600)
        {
            return Ok(Arc::clone(data));
        }
        let mut last = None;
        for fresh in [false, true] {
            let (cookie, crumb) = self.crumb(fresh).await?;
            let mut url = reqwest::Url::parse(&self.base_url)
                .map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
            url.path_segments_mut()
                .map_err(|_| {
                    ProviderError::InvalidRequest("base url cannot be a base".to_string())
                })?
                .extend(["v10", "finance", "quoteSummary", &symbol]);
            url.query_pairs_mut()
                .append_pair(
                    "modules",
                    "assetProfile,financialData,majorHoldersBreakdown,insiderTransactions,defaultKeyStatistics",
                )
                .append_pair("crumb", &crumb);
            let resp = self
                .http
                .get(url)
                .header(reqwest::header::COOKIE, cookie)
                .send()
                .await
                .map_err(|e| ProviderError::Unavailable(format!("quoteSummary {symbol}: {e}")))?;
            let status = resp.status();
            let body = resp
                .text()
                .await
                .map_err(|e| ProviderError::Unavailable(format!("quoteSummary {symbol}: {e}")))?;
            // A stale crumb answers 401: fetch a new one once.
            if status == reqwest::StatusCode::UNAUTHORIZED {
                last = Some(ProviderError::Unavailable(format!(
                    "quoteSummary {symbol}: 401"
                )));
                continue;
            }
            let data = Arc::new(parse_company(&symbol, &body)?);
            self.company_cache
                .lock()
                .expect("cache lock")
                .insert(symbol, (Instant::now(), Arc::clone(&data)));
            return Ok(data);
        }
        Err(last.unwrap_or_else(|| ProviderError::Unavailable(format!("quoteSummary {symbol}"))))
    }

    /// Annual and quarterly statements. Kept a day: companies report quarterly.
    /// ponytail: in memory only; write to the data volume when #176 sweeps the whole exchange.
    pub async fn fundamentals(&self, symbol: &str) -> Result<Arc<Fundamentals>, ProviderError> {
        let symbol = validate_symbol(symbol)?;
        if let Some((at, data)) = self
            .fundamentals_cache
            .lock()
            .expect("cache lock")
            .get(&symbol)
            && at.elapsed() < Duration::from_secs(24 * 3600)
        {
            return Ok(Arc::clone(data));
        }
        let mut url = reqwest::Url::parse(&self.base_url)
            .map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|_| ProviderError::InvalidRequest("base url cannot be a base".to_string()))?
            .extend([
                "ws",
                "fundamentals-timeseries",
                "v1",
                "finance",
                "timeseries",
                &symbol,
            ]);
        let types: Vec<String> = ["annual", "quarterly"]
            .iter()
            .flat_map(|k| FUNDAMENTAL_FIELDS.iter().map(move |f| format!("{k}{f}")))
            .collect();
        let now = Utc::now().timestamp();
        url.query_pairs_mut()
            .append_pair("symbol", &symbol)
            .append_pair("type", &types.join(","))
            // Ten years back; Yahoo returns what it has (about four).
            .append_pair("period1", &(now - 10 * 366 * 86_400).to_string())
            .append_pair("period2", &now.to_string());
        let data = Arc::new(parse_fundamentals(
            &symbol,
            &self.get_with_retry(url).await?,
        )?);
        self.fundamentals_cache
            .lock()
            .expect("cache lock")
            .insert(symbol, (Instant::now(), Arc::clone(&data)));
        Ok(data)
    }

    /// `region` ("IN", "US", …) steers Yahoo's ranking towards that market's listings.
    pub async fn search(&self, query: &str, region: &str) -> Result<Vec<SearchHit>, ProviderError> {
        let query = query.trim();
        if query.is_empty() || query.len() > 64 {
            return Err(ProviderError::InvalidRequest(
                "query must be 1-64 characters".to_string(),
            ));
        }
        let mut url = reqwest::Url::parse(&self.base_url)
            .map_err(|e| ProviderError::InvalidRequest(e.to_string()))?;
        url.set_path("/v1/finance/search");
        url.query_pairs_mut()
            .append_pair("q", query)
            .append_pair("quotesCount", "25")
            .append_pair("newsCount", "0")
            .append_pair("region", region)
            .append_pair("lang", if region == "IN" { "en-IN" } else { "en-US" });
        let key = (query.to_lowercase(), region.to_string());
        if let Some((at, hits)) = self.search_cache.lock().expect("cache lock").get(&key)
            && at.elapsed() < SEARCH_TTL
        {
            return Ok(hits.clone());
        }
        let hits = parse_search(&self.get_with_retry(url).await?)?;
        // ponytail: never evicted beyond the TTL check; a few thousand queries a day is small.
        if !hits.is_empty() {
            self.search_cache
                .lock()
                .expect("cache lock")
                .insert(key, (Instant::now(), hits.clone()));
        }
        Ok(hits)
    }

    /// GET with two retries on 429/5xx/transport errors (0.5 s, then 1.5 s backoff).
    async fn get_with_retry(&self, url: reqwest::Url) -> Result<String, ProviderError> {
        let mut last_error = String::new();
        for delay_ms in [0, 500, 1500] {
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            match self.http.get(url.clone()).send().await {
                Ok(response) => {
                    let status = response.status();
                    // 404 carries a JSON "Not Found" body that parse_chart turns into SymbolNotFound.
                    if status.is_success() || status == reqwest::StatusCode::NOT_FOUND {
                        return response
                            .text()
                            .await
                            .map_err(|e| ProviderError::Unavailable(e.to_string()));
                    }
                    last_error = format!("upstream status {status}");
                    if !(status.is_server_error()
                        || status == reqwest::StatusCode::TOO_MANY_REQUESTS)
                    {
                        break;
                    }
                }
                Err(error) => last_error = error.to_string(),
            }
        }
        Err(ProviderError::Unavailable(format!("yahoo: {last_error}")))
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn us_shares_trade_23_hours_on_weekdays() {
        // New York in winter: UTC−5. Thursday 10 Dec 2026, 00:00 New York = 05:00 UTC.
        let off = -5 * 3600;
        let thu = 1_796_878_800; // 2026-12-10 00:00 New York (05:00 UTC)
        let at = |day: i64, h: i64, m: i64| thu + day * 86_400 + h * 3600 + m * 60;
        let today = TradingPeriod {
            start: at(0, 9, 30),
            end: at(0, 16, 0),
        };
        let s = |t: i64| us_session(t, off, Some(&today));
        assert_eq!(s(at(0, 3, 0)), "overnight");
        assert_eq!(s(at(0, 8, 0)), "pre-market");
        assert_eq!(s(at(0, 10, 0)), "regular");
        assert_eq!(s(at(0, 17, 0)), "after-hours");
        assert_eq!(s(at(0, 20, 30)), "closed", "the pause");
        assert_eq!(s(at(0, 22, 0)), "overnight");
        // Friday after 20:00, Saturday and Sunday before 21:00: closed; Sunday 21:00 opens.
        let fri = TradingPeriod {
            start: at(1, 9, 30),
            end: at(1, 16, 0),
        };
        assert_eq!(us_session(at(1, 20, 30), off, Some(&fri)), "closed");
        assert_eq!(us_session(at(2, 12, 0), off, Some(&fri)), "closed");
        assert_eq!(us_session(at(3, 20, 0), off, Some(&fri)), "closed");
        assert_eq!(us_session(at(3, 21, 30), off, Some(&fri)), "overnight");
        // A weekday holiday: Yahoo still shows the last session's period.
        assert_eq!(us_session(at(4, 11, 0), off, Some(&fri)), "closed");
    }

    #[test]
    fn a_company_profile_reads_what_it_does_its_debt_growth_and_insiders() {
        let body = include_str!("../tests/fixtures/yahoo_company_cupid.json");
        let c = parse_company("CUPID.NS", body).unwrap();
        assert_eq!(c.industry.as_deref(), Some("Household & Personal Products"));
        assert!((c.revenue_growth.unwrap() - 1.225).abs() < 1e-9);
        assert!(
            (c.debt_to_equity.unwrap() - 0.20193).abs() < 1e-9,
            "percent to a share"
        );
        assert!((c.insiders_held.unwrap() - 0.64426005).abs() < 1e-9);
        assert_eq!(c.insider_trades.len(), 23);
        assert_eq!(c.insider_trades[0].relation, "Promoter");
        assert_eq!(c.insider_trades[0].date.as_deref(), Some("2026-09-28"));
        assert!(c.officers[0].title.starts_with("MD"));
        // The business (0.27): margins, returns, cash and what the market pays.
        let b = &c.business;
        assert_eq!(
            b.industry_key.as_deref(),
            Some("household-personal-products")
        );
        assert!((b.ebitda_margin.unwrap() - 0.333).abs() < 0.001);
        assert!((b.roe.unwrap() - 0.359).abs() < 0.001);
        assert!((b.ev_to_ebitda.unwrap() - 330.2).abs() < 0.1);
        assert!(b.free_cash_flow.unwrap() < 0.0);
        assert_eq!(b.analyst_target, None, "small caps have no analysts");
        assert!(
            parse_company(
                "X.NS",
                r#"{"quoteSummary":{"result":null,"error":{"code":"Not Found"}}}"#
            )
            .is_err()
        );
    }

    use super::*;

    const RELIANCE: &str = include_str!("../tests/fixtures/yahoo_chart_reliance_1y.json");
    const NOT_FOUND: &str = include_str!("../tests/fixtures/yahoo_chart_not_found.json");
    const SEARCH: &str = include_str!("../tests/fixtures/yahoo_search_nifty.json");
    const FUNDAMENTALS: &str = include_str!("../tests/fixtures/yahoo_fundamentals_reliance.json");

    #[test]
    fn revenue_falls_back_to_operating_revenue_when_total_is_empty() {
        // Yahoo since Dec 2026: annualTotalRevenue comes back empty, annualOperatingRevenue has it.
        let point = |v: f64| serde_json::json!({"asOfDate": "2026-03-31", "currencyCode": "INR", "reportedValue": {"raw": v}});
        let body = |total: Vec<serde_json::Value>| {
            serde_json::json!({"timeseries": {"error": null, "result": [
                {"meta": {"type": ["annualOperatingRevenue"]}, "annualOperatingRevenue": [point(5.0)]},
                {"meta": {"type": ["annualTotalRevenue"]}, "annualTotalRevenue": total},
            ]}})
            .to_string()
        };
        let f = parse_fundamentals("X.NS", &body(vec![])).unwrap();
        assert_eq!(f.annual[0].values["TotalRevenue"], 5.0);
        assert!(!f.annual[0].values.contains_key("OperatingRevenue"));
        // When Yahoo does send TotalRevenue, it wins.
        let f = parse_fundamentals("X.NS", &body(vec![point(7.0)])).unwrap();
        assert_eq!(f.annual[0].values["TotalRevenue"], 7.0);
    }

    #[test]
    fn fundamentals_are_read_by_period_and_line() {
        // As Yahoo sent it on 3 Dec 2026.
        let f = parse_fundamentals("RELIANCE.NS", FUNDAMENTALS).unwrap();
        assert_eq!(f.currency.as_deref(), Some("INR"));
        assert_eq!(f.annual.len(), 4);
        assert!(f.annual.windows(2).all(|w| w[0].end < w[1].end));
        let fy26 = f.annual.last().unwrap();
        assert_eq!(fy26.end, NaiveDate::from_ymd_opt(2026, 3, 31).unwrap());
        assert_eq!(fy26.values["TotalRevenue"], 10_572_190_000_000.0);
        assert_eq!(fy26.values["NetIncome"], 807_750_000_000.0);
        assert!(
            fy26.values.contains_key("TotalAssets")
                && fy26.values.contains_key("OperatingCashFlow")
        );
        assert_eq!(
            f.quarterly.last().unwrap().values["NetIncome"],
            255_480_000_000.0
        );
        // An index has no statements: empty, not an error.
        let idx = parse_fundamentals(
            "^NSEI",
            r#"{"timeseries":{"result":[{"meta":{"symbol":["^NSEI"],"type":["annualNetIncome"]}}],"error":null}}"#,
        )
        .unwrap();
        assert!(idx.annual.is_empty() && idx.currency.is_none());
        // A body we don't understand is an error carrying the body, never "no statements".
        let e = parse_fundamentals("X", r#"{"finance":{"error":{"code":"Unauthorized"}}}"#)
            .unwrap_err();
        assert!(e.to_string().contains("Unauthorized"), "{e}");
    }

    fn after_close() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap()
    }

    /// Recorded 2026-11-27: GOLDBEES sits at 1/100 of its price on 19–20 Dec 2019, and gold
    /// really did jump 7% and fall 8% on 21–22 Jan 2026 (kept).
    #[test]
    fn bad_prints_are_removed_before_anyone_uses_the_bars() {
        const GOLDBEES: &str = include_str!("../tests/fixtures/yahoo_chart_goldbees_10y.json");
        let data = parse_chart(GOLDBEES, after_close()).unwrap();
        let d = |m: u32, day: u32| NaiveDate::from_ymd_opt(2019, m, day).unwrap();
        assert_eq!(data.bad_prints_removed, vec![d(12, 19), d(12, 20)]);
        assert!(
            data.bars
                .iter()
                .all(|b| !data.bad_prints_removed.contains(&b.date))
        );
        // No day left moves more than 15%: gold doesn't.
        let worst = data
            .bars
            .windows(2)
            .map(|w| (w[1].adjusted_close() / w[0].adjusted_close()).ln().abs())
            .fold(0.0, f64::max);
        assert!(worst < 0.15, "{worst}");
        // Clean series are untouched.
        assert!(
            parse_chart(RELIANCE, after_close())
                .unwrap()
                .bad_prints_removed
                .is_empty()
        );
    }

    #[test]
    fn parses_recorded_chart() {
        let data = parse_chart(RELIANCE, after_close()).unwrap();
        assert_eq!(data.meta.symbol, "RELIANCE.NS");
        assert_eq!(data.meta.currency.as_deref(), Some("INR"));
        assert_eq!(data.bars.len(), 248);
        assert!(!data.dropped_partial_bar);
        assert!(data.bars.windows(2).all(|w| w[0].date < w[1].date));
        assert!(
            data.bars
                .iter()
                .all(|b| b.adj_close.is_some() && b.close > 0.0)
        );
        assert!(data.corporate_actions.contains(&CorporateAction::Dividend {
            date: local_date(1_780_631_100, 19_800).unwrap(),
            amount: 6.0,
        }));
        // Dividend adjustment only scales history before the ex-date.
        let first = &data.bars[0];
        let last = data.bars.last().unwrap();
        assert!(first.adj_close.unwrap() < first.close);
        assert!((last.adj_close.unwrap() - last.close).abs() < 1e-9);
    }

    #[test]
    fn a_settled_day_without_its_close_takes_the_last_price() {
        // As Yahoo sent it on 2 Dec 2026: the day's open, high and low, but no close yet.
        let mut v: serde_json::Value = serde_json::from_str(RELIANCE).unwrap();
        let r = &mut v["chart"]["result"][0];
        let last_ts = r["timestamp"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_i64()
            .unwrap();
        let n = r["timestamp"].as_array().unwrap().len();
        r["indicators"]["quote"][0]["close"][n - 1] = serde_json::Value::Null;
        r["indicators"]["adjclose"][0]["adjclose"][n - 1] = serde_json::Value::Null;
        r["meta"]["regularMarketPrice"] = 1349.1.into();
        r["meta"]["regularMarketTime"] = (last_ts + 6 * 3600).into();
        let data = parse_chart(&v.to_string(), after_close()).unwrap();
        assert_eq!(data.bars.len(), 248, "the day is kept");
        assert_eq!(data.bars.last().unwrap().close, 1349.1);
        assert_eq!(data.bars.last().unwrap().adj_close, Some(1349.1));
        // A last price from another day doesn't stand in for this one.
        let r = &mut v["chart"]["result"][0];
        r["meta"]["regularMarketTime"] = (last_ts + 3 * 86_400).into();
        let data = parse_chart(&v.to_string(), after_close()).unwrap();
        assert_eq!(data.bars.len(), 247, "no close, no bar");
    }

    #[test]
    fn drops_bar_of_open_session() {
        // Inside the session recorded in the fixture's currentTradingPeriod.
        let during = DateTime::from_timestamp(1_795_150_000, 0).unwrap();
        let open = parse_chart(RELIANCE, during).unwrap();
        assert!(open.dropped_partial_bar);
        assert!(open.meta.market_open);
        assert!(
            !parse_chart(RELIANCE, after_close())
                .unwrap()
                .meta
                .market_open
        );
        assert_eq!(open.bars.len(), 247);
    }

    const RELIANCE_1M: &str = include_str!("../tests/fixtures/yahoo_chart_reliance_1d_1m.json");
    const BTC_1M: &str = include_str!("../tests/fixtures/yahoo_chart_btc_1d_1m.json");

    #[test]
    fn parses_recorded_intraday_and_skips_null_minutes() {
        let data = parse_intraday(RELIANCE_1M, "1m", after_close()).unwrap();
        assert_eq!(data.meta.symbol, "RELIANCE.NS");
        assert_eq!(data.interval, "1m");
        // 375 minutes in the NSE session, 13 of them all-null in the recording.
        assert_eq!(data.points.len(), 362);
        assert_eq!(data.points[0].t, 1_795_664_700);
        assert_eq!(data.session_start, Some(1_795_664_700));
        assert_eq!(data.session_end, Some(1_795_687_200));
        assert!((data.previous_close.unwrap() - 1373.9).abs() < 1e-9);
        assert_eq!(data.meta.change, Some(22.3));
        assert_eq!(data.meta.change_pct, Some(1.623));
        assert!(data.meta.day_volume.unwrap() > 0);
        assert!(data.points.windows(2).all(|w| w[0].t < w[1].t));
        assert!(
            data.points
                .iter()
                .all(|p| p.low <= p.close && p.close <= p.high)
        );
        assert!(!data.meta.market_open);
        // Inside the recorded session the market reads as open.
        let during = DateTime::from_timestamp(1_795_670_000, 0).unwrap();
        assert!(
            parse_intraday(RELIANCE_1M, "1m", during)
                .unwrap()
                .meta
                .market_open
        );
    }

    #[test]
    fn parses_round_the_clock_intraday() {
        let data = parse_intraday(BTC_1M, "1m", after_close()).unwrap();
        assert_eq!(data.meta.symbol, "BTC-USD");
        assert!(data.points.len() > 700);
        assert!(data.points.iter().all(|p| p.close > 0.0));
    }

    #[test]
    fn intraday_errors_carry_the_body() {
        assert!(matches!(
            parse_intraday(NOT_FOUND, "1m", after_close()),
            Err(ProviderError::SymbolNotFound(_))
        ));
        let Err(ProviderError::Unavailable(message)) =
            parse_intraday("<html>blocked</html>", "1m", after_close())
        else {
            panic!("a block page must be an error");
        };
        assert!(message.contains("blocked"), "{message}");
    }

    #[test]
    fn not_found_maps_to_symbol_not_found() {
        assert!(matches!(
            parse_chart(NOT_FOUND, after_close()),
            Err(ProviderError::SymbolNotFound(_))
        ));
    }

    #[test]
    fn parses_splits_and_skips_null_rows() {
        let body = r#"{"chart":{"result":[{"meta":{"symbol":"X.NS","gmtoffset":19800},
            "timestamp":[1700000000,1700086400,1700172800],
            "indicators":{"quote":[{"open":[10,null,5],"high":[11,null,6],"low":[9,null,4],"close":[10,null,5],"volume":[1,null,2]}]},
            "events":{"splits":{"1700172800":{"date":1700172800,"numerator":2,"denominator":1}}}}],"error":null}}"#;
        let data = parse_chart(body, after_close()).unwrap();
        assert_eq!(data.bars.len(), 2);
        assert!(data.bars.iter().all(|b| b.adj_close.is_none()));
        assert!(matches!(
            data.corporate_actions[..],
            [CorporateAction::Split {
                numerator: 2.0,
                denominator: 1.0,
                ..
            }]
        ));
    }

    #[test]
    fn only_shares_and_funds_are_split_adjusted() {
        // 60 days at 100, then 60 at 50: a 2-for-1 split on a share, a real halving elsewhere.
        let chart = |symbol: &str, kind: &str| {
            let ts: Vec<i64> = (0..120).map(|i| 1_700_000_000 + i * 86_400).collect();
            let px: Vec<f64> = (0..120)
                .map(|i| if i < 60 { 100.0 } else { 50.0 })
                .collect();
            serde_json::json!({"chart": {"result": [{
                "meta": {"symbol": symbol, "instrumentType": kind, "gmtoffset": 0},
                "timestamp": ts,
                "indicators": {"quote": [{"open": px, "high": px, "low": px, "close": px,
                    "volume": vec![1000; 120]}]},
            }], "error": null}})
            .to_string()
        };
        let share = parse_chart(&chart("X.NS", "EQUITY"), after_close()).unwrap();
        assert_eq!(
            share.splits_inferred.len(),
            1,
            "a share's halving is a split"
        );
        assert_eq!(share.bars[0].close, 50.0, "and the history is adjusted");
        for (sym, kind) in [
            ("GC=F", "FUTURE"),
            ("INR=X", "CURRENCY"),
            ("^NSEI", "INDEX"),
        ] {
            let d = parse_chart(&chart(sym, kind), after_close()).unwrap();
            assert!(d.splits_inferred.is_empty(), "{sym}");
            assert_eq!(d.bars[0].close, 100.0, "{sym} keeps its prices");
        }
    }

    #[test]
    fn search_errors_are_not_silent_empty_results() {
        let err = parse_search(r#"{"finance":{"error":{"code":"Unauthorized"}}}"#).unwrap_err();
        assert!(
            matches!(&err, ProviderError::Unavailable(m) if m.contains("no quotes") && m.contains("Unauthorized")),
            "{err:?}"
        );
        assert!(parse_search("<html>blocked</html>").is_err());
        // A genuine empty result is still fine.
        assert!(parse_search(r#"{"quotes":[]}"#).unwrap().is_empty());
    }

    const SEARCH_RELIANCE_IN: &str =
        include_str!("../tests/fixtures/yahoo_search_reliance_in.json");

    #[test]
    fn search_hits_carry_exchange_and_country() {
        let hits = parse_search(SEARCH_RELIANCE_IN).unwrap();
        let reliance = hits.iter().find(|h| h.symbol == "RELIANCE.NS").unwrap();
        assert_eq!(
            (reliance.exchange.as_str(), reliance.country.as_str()),
            ("NSE", "India")
        );
        let nfty = parse_search(SEARCH).unwrap();
        let us = nfty.iter().find(|h| h.symbol == "NFTY").unwrap();
        assert_eq!(
            (us.exchange.as_str(), us.country.as_str()),
            ("NASDAQ", "USA")
        );
    }

    #[test]
    fn search_covers_every_exchange() {
        let hits = parse_search(SEARCH).unwrap();
        assert!(
            hits.iter()
                .any(|h| h.symbol == "^NSEI" && h.exchange == "NSE")
        );
        // A US-listed ETF on NIFTY is a valid result now; the app is global.
        assert!(
            hits.iter()
                .any(|h| h.symbol == "NFTY" && h.quote_type == "ETF")
        );
        assert_eq!(hits.len(), 7);
        let options = r#"{"quotes":[{"symbol":"AAPL261218C00200000","quoteType":"OPTION","exchange":"OPR"}]}"#;
        assert!(parse_search(options).unwrap().is_empty());
    }

    #[test]
    fn rejects_unsafe_symbols_and_ranges() {
        assert_eq!(validate_symbol(" reliance.ns ").unwrap(), "RELIANCE.NS");
        assert!(validate_symbol("^NSEI").is_ok());
        assert_eq!(validate_symbol("inr=x").unwrap(), "INR=X");
        for bad in ["", "A/B", "../x", "X?y=1", &"A".repeat(33)] {
            assert!(validate_symbol(bad).is_err(), "{bad}");
        }
        assert!(validate_range("10y").is_ok());
        assert!(validate_range("1h").is_err());
    }

    #[tokio::test]
    #[ignore = "hits the live Yahoo API"]
    async fn live_chart_and_search() {
        let client = YahooClient::default();
        let data = client.chart("RELIANCE.NS", "1mo").await.unwrap();
        assert!(data.bars.len() > 10);
        assert!(!client.search("reliance", "IN").await.unwrap().is_empty());
        let intraday = client.intraday("BTC-USD", "1d").await.unwrap();
        assert!(intraday.points.len() > 100, "crypto trades round the clock");
    }
}
