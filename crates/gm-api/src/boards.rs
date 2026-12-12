//! Explore beyond NSE: each other exchange's main index members (owner's choice, 29 Nov), as
//! Yahoo symbols in `index_members/*.txt` (written by `scripts/index_members.py` from
//! Wikipedia), screened like NSE on five years of Yahoo daily bars. A sweep at a polite pace
//! (one symbol a second, about 1,360 symbols) refreshes each market once a day; the boards are
//! kept on the data volume so answers don't wait after a restart.
//!
//! Traded value is converted to rupees at the day's rate, so the screen's liquidity rule and the
//! "traded a day" column mean the same everywhere. BSE is not here: its terms couldn't be read
//! (bseindia.com serves a script shell to automated clients), so Explore shows the BSE listings
//! of NSE's screened shares instead (`exchange::universe`).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use gm_domain::analysis::screen::{Screened, screen};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// Code, name, index and the member file. Beijing's exchange is left out: Yahoo doesn't carry it.
/// The NYSE and NASDAQ boards (0.29) have no member file: their members are every common stock
/// in Nasdaq Trader's daily directory (`us_listings`).
pub const MARKETS: [(&str, &str, &str, &str); 12] = [
    (
        "nyse",
        "US (NYSE)",
        "NYSE and NYSE American common stocks",
        "",
    ),
    ("nasdaq", "US (NASDAQ)", "NASDAQ common stocks", ""),
    (
        "us",
        "US (S&P 500)",
        "S&P 500",
        include_str!("index_members/us.txt"),
    ),
    (
        "uk",
        "UK (London)",
        "FTSE 100",
        include_str!("index_members/uk.txt"),
    ),
    (
        "de",
        "Germany (Xetra)",
        "DAX 40",
        include_str!("index_members/de.txt"),
    ),
    (
        "eu",
        "Europe",
        "Euro Stoxx 50 and CAC 40",
        include_str!("index_members/eu.txt"),
    ),
    (
        "jp",
        "Japan (Tokyo)",
        "Nikkei 225",
        include_str!("index_members/jp.txt"),
    ),
    (
        "hk",
        "Hong Kong",
        "Hang Seng",
        include_str!("index_members/hk.txt"),
    ),
    (
        "cn",
        "China (Shanghai, Shenzhen)",
        "CSI 300",
        include_str!("index_members/cn.txt"),
    ),
    (
        "sg",
        "Singapore",
        "Straits Times Index",
        include_str!("index_members/sg.txt"),
    ),
    // Not exchanges: curated lists screened without a traded-value rule (0.18).
    (
        "fx",
        "Currencies",
        "pairs tradable in India, then world majors",
        include_str!("index_members/fx.txt"),
    ),
    (
        "cmd",
        "World metals & energy (US$)",
        "gold, silver, copper, oil and gas futures on US exchanges (COMEX, NYMEX), in US dollars, not India's MCX",
        include_str!("index_members/commodities.txt"),
    ),
];

/// The curated boards of currencies and futures: no traded-value rule, no rupee rate needed, and
/// the list keeps its own order (the pairs tradable in India first).
pub fn is_curated(code: &str) -> bool {
    matches!(code, "fx" | "cmd")
}

/// The boards whose members are every listed common stock (0.29).
pub fn is_listing_board(code: &str) -> bool {
    matches!(code, "nyse" | "nasdaq")
}

/// History asked for: five years, so the screen's 500-day minimum is met everywhere.
const RANGE: &str = "5y";
/// A pause between symbols, to be a polite client.
const PACE: Duration = Duration::from_secs(1);
/// A market's board is rebuilt once it is this old.
const STALE: chrono::TimeDelta = chrono::TimeDelta::hours(20);
const SNAPSHOT: &str = "markets.json";

/// (symbol, name) from a member file; `#` lines are the source note.
pub fn members(file: &str) -> Vec<(&str, &str)> {
    file.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split_once('\t'))
        .collect()
}

/// The `# Source:` line of a member file.
pub fn source(file: &str) -> &str {
    file.lines()
        .find_map(|l| l.strip_prefix("# Source: "))
        .unwrap_or("")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Board {
    /// The latest trading day among the members.
    pub as_of: Option<NaiveDate>,
    pub refreshed: Option<DateTime<Utc>>,
    pub currency: String,
    /// Rupees per unit of `currency` used for traded value.
    pub inr_rate: f64,
    pub names: HashMap<String, String>,
    /// Members Yahoo didn't answer for this time.
    pub failed: Vec<String>,
    pub items: Vec<Screened>,
    /// Each member's last month of adjusted closes, for Explore's sparklines.
    #[serde(default)]
    pub sparks: HashMap<String, Vec<f64>>,
}

pub type Shared = std::sync::Arc<std::sync::RwLock<HashMap<String, Board>>>;

pub fn load_snapshot(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT)) else {
        return;
    };
    match serde_json::from_slice::<HashMap<String, Board>>(&bytes) {
        Ok(boards) => *state.markets.write().expect("markets lock") = boards,
        // Never silent: an unreadable snapshot means every board refetches (0.29).
        Err(error) => tracing::warn!(%error, "markets snapshot unreadable; boards refetch"),
    }
}

fn save(state: &AppState) {
    let bytes = serde_json::to_vec(&*state.markets.read().expect("markets lock"));
    let Some(dir) = &state.data_dir else { return };
    // A failed save loses every board at the next restart: never silent (0.29).
    match bytes {
        Ok(bytes) => {
            if let Err(error) = crate::write_atomic(&dir.join(SNAPSHOT), &bytes) {
                tracing::warn!(%error, "markets not saved");
            }
        }
        Err(error) => tracing::warn!(%error, "markets not saved: not serialisable"),
    }
}

/// A screened row that survives a restart: a very new listing can screen to NaN (too little
/// history). JSON writes NaN as null, which can't be read back as a number, so one such row made
/// the whole snapshot unreadable and every board came back empty after each restart (11 Dec
/// 2026). A row counts only if it reads back as written.
fn savable(s: &Screened) -> bool {
    serde_json::to_vec(s)
        .ok()
        .and_then(|b| serde_json::from_slice::<Screened>(&b).ok())
        .is_some()
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            // Every US common stock by board, from today's directory (0.29); empty if it failed,
            // which leaves those boards as they were.
            let listings =
                gm_integrations::us_listings::fetch(&gm_integrations::bhavcopy::client())
                    .await
                    .inspect_err(|error| tracing::warn!(%error, "US listings not fetched"))
                    .unwrap_or_default();
            // The curated lists first: twenty symbols, against hundreds for an exchange.
            // The curated lists first (twenty symbols), then the index boards (hundreds; the
            // S&P 500 seeds the US exchange boards), then every listed stock on NYSE and
            // NASDAQ (thousands). On a cold start the S&P 500 is back in minutes, not an hour.
            let order = MARKETS
                .iter()
                .filter(|m| is_curated(m.0))
                .chain(
                    MARKETS
                        .iter()
                        .filter(|m| !is_curated(m.0) && !is_listing_board(m.0)),
                )
                .chain(MARKETS.iter().filter(|m| is_listing_board(m.0)));
            for &(code, _, _, file) in order {
                let listed: Vec<(&str, &str)> = listings
                    .iter()
                    .filter(|l| l.board == code)
                    .map(|l| (l.symbol.as_str(), l.name.as_str()))
                    .collect();
                if is_listing_board(code) && listed.is_empty() {
                    continue;
                }
                let fresh = state
                    .markets
                    .read()
                    .expect("markets lock")
                    .get(code)
                    // A board saved before rows carried their lean (0.20) or sparkline (0.22) is
                    // rebuilt at once.
                    .filter(|b| b.items.iter().any(|s| s.lean.is_some()) && !b.sparks.is_empty())
                    .and_then(|b| b.refreshed)
                    .is_some_and(|t| Utc::now() - t < STALE);
                if !fresh {
                    let members = if is_listing_board(code) {
                        listed
                    } else {
                        members(file)
                    };
                    refresh(&state, code, &members, PACE).await;
                }
            }
            tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        }
    });
}

/// Fetches every member and screens them; a member that fails is counted, never shown empty.
///
/// A board shown for the first time fills in as it goes (0.29), and survives restarts: its
/// progress is saved every 250 members and a half-filled board is resumed, not restarted. The
/// NYSE and NASDAQ boards start from the S&P 500 members already screened (split by exchange),
/// and fetch four at a time. A board already complete stays shown until the new one is done.
pub async fn refresh(state: &AppState, code: &str, members: &[(&str, &str)], pace: Duration) {
    use futures_util::StreamExt as _;
    let existing = state
        .markets
        .read()
        .expect("markets lock")
        .get(code)
        .cloned();
    let first = existing.as_ref().is_none_or(|b| b.refreshed.is_none());
    let mut board = if first {
        existing.unwrap_or_default()
    } else {
        Board::default()
    };
    if first && is_listing_board(code) && board.items.is_empty() {
        let ours: HashSet<&str> = members.iter().map(|m| m.0).collect();
        if let Some(sp) = state.markets.read().expect("markets lock").get("us") {
            board.currency = sp.currency.clone();
            board.inr_rate = sp.inr_rate;
            board.as_of = sp.as_of;
            for s in sp.items.iter().filter(|s| ours.contains(s.symbol.as_str())) {
                board.items.push(s.clone());
                if let Some(n) = sp.names.get(&s.symbol) {
                    board.names.insert(s.symbol.clone(), n.clone());
                }
                if let Some(sp) = sp.sparks.get(&s.symbol) {
                    board.sparks.insert(s.symbol.clone(), sp.clone());
                }
            }
        }
        state
            .markets
            .write()
            .expect("markets lock")
            .insert(code.to_string(), board.clone());
    }
    let done: HashSet<String> = board
        .items
        .iter()
        .map(|s| s.symbol.clone())
        .chain(board.failed.iter().cloned())
        .collect();
    let todo: Vec<(String, String)> = members
        .iter()
        .filter(|m| !done.contains(m.0))
        .map(|(s, n)| (s.to_string(), n.to_string()))
        .collect();
    let at_once = if is_listing_board(code) { 4 } else { 1 };
    // Each chart is screened as it arrives and dropped, so a market's five-year histories are
    // never all in memory at once. The rupee rate is fetched once the currency is known.
    let yahoo = state.yahoo.clone();
    let mut charts = futures_util::stream::iter(todo)
        .map(move |(symbol, name)| {
            let yahoo = yahoo.clone();
            async move {
                let chart = yahoo.chart_uncached(&symbol, RANGE).await;
                tokio::time::sleep(pace).await;
                (symbol, name, chart)
            }
        })
        .buffer_unordered(at_once);
    let mut since_save = 0usize;
    while let Some((symbol, name, chart)) = charts.next().await {
        let (symbol, name) = (symbol.as_str(), name.as_str());
        if let Ok(c) = &chart
            && c.bars.len() > 1
        {
            let spark = crate::lean::spark(&c.bars);
            if spark.iter().all(|x| x.is_finite()) {
                board.sparks.insert(symbol.to_string(), spark);
            }
        }
        match chart {
            Ok(c) if c.bars.len() > 1 && is_curated(code) => {
                // The list's own name ("USD/INR", "Gold"), not Yahoo's ("GOLD DEC 26").
                board.names.insert(symbol.to_string(), name.to_string());
                board.as_of = board.as_of.max(c.bars.last().map(|b| b.date));
                let row = with_lean(screen_market_chart(symbol, &c), &c);
                if savable(&row) {
                    board.items.push(row);
                } else {
                    board.failed.push(symbol.to_string());
                }
            }
            Ok(c) if c.bars.len() > 1 => {
                board.names.insert(
                    symbol.to_string(),
                    c.meta.name.clone().unwrap_or_else(|| name.to_string()),
                );
                if board.currency.is_empty() || !board.inr_rate.is_finite() || board.inr_rate <= 0.0
                {
                    board.currency = c.meta.currency.clone().unwrap_or_default();
                    board.inr_rate = inr_rate(state, &board.currency).await;
                    // Without the rate the traded values (and the liquidity screen) would be
                    // wrong, and NaN can't be saved as JSON: keep the last board, retry later.
                    if !board.inr_rate.is_finite() {
                        return;
                    }
                }
                board.as_of = board.as_of.max(c.bars.last().map(|b| b.date));
                let row = with_lean(screen_chart(symbol, &c, board.inr_rate), &c);
                if savable(&row) {
                    board.items.push(row);
                } else {
                    board.failed.push(symbol.to_string());
                }
            }
            _ => board.failed.push(symbol.to_string()),
        }
        since_save += 1;
        if first && since_save >= 250 {
            since_save = 0;
            state
                .markets
                .write()
                .expect("markets lock")
                .insert(code.to_string(), board.clone());
            save(state);
        }
    }
    if !is_curated(code) {
        board
            .items
            .sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
    }
    board.refreshed = Some(Utc::now());
    tracing::info!(
        code,
        screened = board.items.len(),
        failed = board.failed.len(),
        "market refreshed"
    );
    state
        .markets
        .write()
        .expect("markets lock")
        .insert(code.to_string(), board);
    save(state);
}

/// The row's lean from its own adjusted closes, and its lights as facts (0.29). Explore shows
/// only the facts outside NSE: the lean was tested on NSE, and in the US it showed no edge.
fn with_lean(mut s: Screened, c: &gm_integrations::yahoo::ChartData) -> Screened {
    let closes: Vec<f64> = c.bars.iter().map(|b| b.adjusted_close()).collect();
    s.lean = gm_domain::analysis::lean::lean(&closes, None, None).map(|l| l.action);
    if let Some(facts) = lights(&closes) {
        s.reasons.insert(0, facts);
    }
    s
}

/// The lean's four lights in words: "Above its 200-day average, up over the year, calm."
pub fn lights(closes: &[f64]) -> Option<String> {
    use gm_domain::analysis::lean::State;
    let p = (*gm_domain::analysis::lean::patterns(closes).last()?)?;
    let pick = |st: State, yes: &'static str, no: &'static str| match st {
        State::For => Some(yes),
        State::Against => Some(no),
        _ => None,
    };
    let words: Vec<&str> = [
        pick(
            p[0],
            "above its 200-day average",
            "below its 200-day average",
        ),
        pick(p[1], "up over the year", "down over the year"),
        pick(p[2], "calm", "swinging more than usual"),
        (p[3] == State::Against).then_some("a big fall this month"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut s = words.join(", ");
    if let Some(c) = s.get_mut(..1) {
        c.make_ascii_uppercase();
    }
    (!s.is_empty()).then(|| format!("{s}."))
}

/// The NSE screen on Yahoo bars: adjusted log returns, and traded value in rupees.
fn screen_chart(symbol: &str, c: &gm_integrations::yahoo::ChartData, inr_rate: f64) -> Screened {
    let price = |b: &gm_domain::types::PriceBar| b.adj_close.unwrap_or(b.close);
    // Moves beyond a halving or doubling are bad prints or unadjusted actions.
    let returns: Vec<f64> = c
        .bars
        .windows(2)
        .map(|w| (price(&w[1]) / price(&w[0])).ln())
        .filter(|r| r.is_finite() && r.abs() < std::f64::consts::LN_2)
        .collect();
    let values: Vec<f64> = c
        .bars
        .iter()
        .map(|b| b.close * b.volume as f64 * inr_rate)
        .collect();
    screen(
        symbol,
        &returns,
        &values,
        c.bars.last().map_or(0.0, |b| b.close),
    )
}

/// A currency pair or a futures contract: its returns (no split or bad-print filter beyond the
/// parser's), screened without a traded-value rule, with how a resident can hold it.
fn screen_market_chart(symbol: &str, c: &gm_integrations::yahoo::ChartData) -> Screened {
    let returns: Vec<f64> = c
        .bars
        .windows(2)
        .map(|w| (w[1].adjusted_close() / w[0].adjusted_close()).ln())
        .filter(|r| r.is_finite())
        .collect();
    let class = gm_domain::asset::classify(symbol, c.meta.instrument_type.as_deref(), None);
    gm_domain::analysis::screen::screen_market(
        symbol,
        &returns,
        c.bars.last().map_or(0.0, |b| b.close),
        gm_domain::asset::route(symbol, class).as_deref(),
    )
}

/// Rupees per unit: London quotes in pence (GBp), so a hundredth of a pound.
pub(crate) async fn inr_rate(state: &AppState, currency: &str) -> f64 {
    let (code, scale) = match currency {
        "" | "INR" => return 1.0,
        "GBp" => ("GBP", 0.01),
        c => (c, 1.0),
    };
    match state.yahoo.chart(&format!("{code}INR=X"), "5d").await {
        Ok(c) => c.bars.last().map_or(f64::NAN, |b| b.close) * scale,
        Err(error) => {
            tracing::warn!(%error, currency, "no rupee rate; traded values unknown");
            f64::NAN
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_is_screened_like_nse_with_its_value_in_rupees() {
        let c = gm_integrations::yahoo::parse_chart(
            include_str!("../../gm-integrations/tests/fixtures/yahoo_chart_reliance_10y.json"),
            Utc::now(),
        )
        .unwrap();
        let once = screen_chart("RELIANCE.NS", &c, 1.0);
        let twice = screen_chart("RELIANCE.NS", &c, 2.0);
        assert_eq!(once.n_days, c.bars.len() - 1);
        assert!(once.vol_annual > 0.1 && once.vol_annual < 0.6, "{once:?}");
        assert!((twice.median_value / once.median_value - 2.0).abs() < 1e-9);
        assert_eq!(
            once.verdict,
            gm_domain::analysis::screen::Verdict::Consider,
            "{once:?}"
        );
    }

    #[test]
    fn a_row_that_cannot_be_saved_is_left_out() {
        let row = gm_domain::analysis::screen::screen("NEW", &[0.01; 300], &[1e6; 301], 10.0);
        assert!(super::savable(&row), "{row:?}");
        // A brand-new listing can screen to NaN, which JSON can't hold.
        let mut bad = row.clone();
        bad.vol_annual = f64::NAN;
        assert!(!super::savable(&bad));
        // An optional figure written as null reads back as "none": harmless.
        bad.vol_annual = 0.2;
        bad.from_high_2y = Some(f64::NAN);
        assert!(super::savable(&bad));
    }

    #[test]
    fn the_lights_read_as_facts() {
        // A steady riser for 300 days: above its average and up over the year.
        let closes: Vec<f64> = (0..300)
            .map(|k| 100.0 * (0.001 * k as f64).exp() * if k % 2 == 0 { 1.002 } else { 0.998 })
            .collect();
        let l = lights(&closes).unwrap();
        assert!(
            l.starts_with("Above its 200-day average, up over the year"),
            "{l}"
        );
        assert!(l.ends_with('.'));
        assert!(lights(&closes[..50]).is_none());
    }

    #[test]
    fn every_member_file_parses_with_the_market_s_own_suffixes() {
        let suffixes: HashMap<&str, &[&str]> = HashMap::from([
            ("us", &[""][..]),
            ("uk", &[".L"][..]),
            ("de", &[".DE", ".PA"][..]),
            (
                "eu",
                &[
                    ".PA", ".DE", ".AS", ".MI", ".MC", ".BR", ".HE", ".IR", ".LS", ".VI",
                ][..],
            ),
            ("jp", &[".T"][..]),
            ("hk", &[".HK"][..]),
            ("cn", &[".SS", ".SZ"][..]),
            ("sg", &[".SI"][..]),
            ("fx", &["=X", ".NYB"][..]),
            ("cmd", &["=F"][..]),
        ]);
        for (code, _, index, file) in MARKETS {
            // The NYSE and NASDAQ boards come from the daily directory (us_listings' test).
            if is_listing_board(code) {
                assert!(file.is_empty());
                continue;
            }
            let m = members(file);
            // Curated lists are short and cite their own source (RBI, NSE, Yahoo).
            if is_curated(code) {
                assert!(m.len() >= 7, "{code}: only {}", m.len());
                assert!(!source(file).is_empty(), "{code}: no source");
            } else {
                assert!(m.len() >= 30, "{code} ({index}): only {}", m.len());
                assert!(source(file).contains("wikipedia.org"), "{code}: no source");
            }
            for (sym, name) in &m {
                let ok = suffixes[code].iter().any(|s| match *s {
                    "" => !sym.contains('.'),
                    s => sym.ends_with(s),
                });
                assert!(ok && !name.is_empty(), "{code}: {sym} {name}");
                gm_integrations::yahoo::validate_symbol(sym).unwrap();
            }
        }
    }
}
