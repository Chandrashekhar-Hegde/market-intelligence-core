//! Every NSE stock and ETF, from NSE's own daily files: the last two years of closes and traded
//! values, kept on the data volume and topped up each evening, and the screen built on them
//! (`/api/v1/universe`). One file a day covers the whole exchange.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
};
use chrono::NaiveDate;
use gm_domain::analysis::screen::{Screened, Verdict, screen};
use serde::{Deserialize, Serialize};

use crate::AppState;

/// NSE's public archive of daily files.
pub const NSE_ARCHIVES: &str = "https://nsearchives.nseindia.com";
/// Trading days kept: about two years, what the screen needs (`MIN_DAYS` is 500).
const KEEP_DAYS: usize = 520;
/// A pause between archive requests, to be a polite client.
const PACE: Duration = Duration::from_millis(700);
const SNAPSHOT: &str = "exchange.json";
/// The 5-Star watch lists stocks within this distance under the base's high (the book's
/// "close to resistance").
pub const WATCH_NEAR: f64 = 0.05;
const FIVE_STAR_NOTE: &str = "What 5-Star means, simply: a share that has been rising, then rested for 4 to 8 months without falling much, has gone quiet lately, and was bought more than sold while it rested. People who use it buy when the price breaks above the top of that resting range. The five checks: (1) the price is above its 50- and 200-day averages, so it has been rising; (2) the rest fell 25% or less from its high; (3) the last two weeks moved less than the rest of the base; (4) the high was tested a second time, or a quiet day sat inside a strong one; (5) more shares changed hands on up days than on down days. Is it worth following? On every NSE listing since 2016, the 141 breakouts that passed all five won 23% of the time and lost 0.8% a trade on average (held about 6 days, with the setup's own stop), no better than random shares bought the same day with the same stop. So this is a list to watch, not a call.";

/// One listing's day: index into `Store::days`, close, log return from the exchange's previous
/// close (split-adjusted by NSE), and traded value in rupees.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Point(pub u32, pub f32, pub f32, pub f32);

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Store {
    pub days: Vec<NaiveDate>,
    /// Weekdays that had no file (holidays), so they are not asked for again.
    pub holidays: BTreeSet<NaiveDate>,
    pub series: HashMap<String, Vec<Point>>,
    /// Company names from the daily file (newer format only), for searching by name.
    #[serde(default)]
    pub names: HashMap<String, String>,
    /// From NSE's full daily file, for the warnings: per listing, its days' overnight gap,
    /// delivery share and where it closed in the day's range.
    #[serde(default)]
    pub extra: HashMap<String, Vec<Extra>>,
    /// Days whose full file has been read (or found missing).
    #[serde(default)]
    pub full_days: BTreeSet<NaiveDate>,
    /// NIFTY 50 and NIFTY Smallcap 100 closes by day, from NSE's daily index file (0.25: the
    /// small-cap cycle in Why; Yahoo has no history of the Smallcap 100).
    #[serde(default)]
    pub indices: std::collections::BTreeMap<NaiveDate, [f64; 2]>,
}

/// Index into `Store::days`, the day's open, high and low, and its delivery % (None when not
/// reported: an Option, not NaN, because JSON writes NaN as null and can't read it back).
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Extra(pub u32, pub f32, pub f32, pub f32, pub Option<f32>);

impl Store {
    /// Days saved before 0.27 kept unadjusted splits and bonuses as moves; they become none, so
    /// `ohlcv` and `closes_of` rescale the bars before them.
    fn clean_moves(&mut self) {
        for p in self.series.values_mut() {
            for x in p.iter_mut() {
                if (x.2 as f64).abs() > gm_domain::quality::MAX_REAL_MOVE {
                    x.2 = 0.0;
                }
            }
        }
    }

    fn add(&mut self, day: NaiveDate, rows: &[gm_integrations::bhavcopy::Row]) {
        if rows.is_empty() {
            self.holidays.insert(day);
            return;
        }
        let idx = self.days.len() as u32;
        self.days.push(day);
        for r in rows {
            if let Some(name) = &r.name {
                self.names.insert(r.symbol.clone(), name.clone());
            }
            // A split or bonus NSE didn't adjust is not a move (`quality::real_move`).
            let ret = gm_domain::quality::real_move(r.close, r.prev_close);
            self.series.entry(r.symbol.clone()).or_default().push(Point(
                idx,
                r.close as f32,
                ret as f32,
                (r.close * r.volume) as f32,
            ));
        }
    }

    fn add_full(&mut self, day: NaiveDate, rows: &[gm_integrations::bhavcopy::FullRow]) {
        self.full_days.insert(day);
        let Some(idx) = self.days.iter().position(|d| *d == day) else {
            return;
        };
        for r in rows {
            if !self.series.contains_key(&r.symbol) {
                continue;
            }
            let points = self.extra.entry(r.symbol.clone()).or_default();
            points.retain(|e| e.0 != idx as u32);
            points.push(Extra(
                idx as u32,
                r.open as f32,
                r.high as f32,
                r.low as f32,
                r.delivery_pct.map(|d| d as f32),
            ));
        }
    }

    /// Keeps the newest `KEEP_DAYS` trading days, in date order.
    fn tidy(&mut self) {
        let mut order: Vec<usize> = (0..self.days.len()).collect();
        order.sort_by_key(|&i| self.days[i]);
        let keep: Vec<usize> = order[order.len().saturating_sub(KEEP_DAYS)..].to_vec();
        let remap: HashMap<u32, u32> = keep
            .iter()
            .enumerate()
            .map(|(new, &old)| (old as u32, new as u32))
            .collect();
        self.days = keep.iter().map(|&i| self.days[i]).collect();
        for points in self.series.values_mut() {
            points.retain_mut(|p| match remap.get(&p.0) {
                Some(&n) => {
                    p.0 = n;
                    true
                }
                None => false,
            });
            points.sort_by_key(|p| p.0);
        }
        self.series.retain(|_, p| !p.is_empty());
        for points in self.extra.values_mut() {
            points.retain_mut(|p| match remap.get(&p.0) {
                Some(&n) => {
                    p.0 = n;
                    true
                }
                None => false,
            });
            points.sort_by_key(|p| p.0);
        }
        self.extra.retain(|_, p| !p.is_empty());
        let kept: BTreeSet<NaiveDate> = self.days.iter().copied().collect();
        self.full_days.retain(|d| kept.contains(d));
        self.indices.retain(|d, _| kept.contains(d));
        let series = &self.series;
        self.names.retain(|s, _| series.contains_key(s));
    }

    /// One listing's daily bars, split-adjusted backwards from NSE's adjusted returns (the
    /// close the day before a split is rescaled, so a split is not a fall). Days without the
    /// full file use the close for open, high and low.
    /// Each day of `symbol` that NSE's full file covers, as (open, low, close) by day index, for
    /// a day trade from the open (0.23). Days without the full file have no open or low, so
    /// they are left out rather than counted as flat.
    pub fn sessions(&self, symbol: &str) -> HashMap<u32, gm_domain::analysis::planner::Session> {
        let close: HashMap<u32, f64> = self
            .series
            .get(symbol)
            .map(|p| p.iter().map(|x| (x.0, x.1 as f64)).collect())
            .unwrap_or_default();
        self.extra
            .get(symbol)
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let (o, l) = (e.1 as f64, e.3 as f64);
                let c = *close.get(&e.0)?;
                (o > 0.0 && l > 0.0 && l <= o.min(c)).then_some((e.0, (o, l, c)))
            })
            .collect()
    }

    /// The 5-Star checklist at the latest close (`setup::check`).
    pub fn five_star(&self, symbol: &str) -> Option<gm_domain::analysis::setup::Check> {
        let bars = self.ohlcv(symbol);
        let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();
        gm_domain::analysis::setup::check(
            &bars,
            &gm_domain::indicators::ema_series(&closes, gm_domain::analysis::setup::TREND_FAST),
            &gm_domain::indicators::ema_series(&closes, gm_domain::analysis::setup::TREND_SLOW),
            bars.len().checked_sub(1)?,
        )
    }

    pub fn ohlcv(&self, symbol: &str) -> Vec<gm_domain::analysis::setup::Ohlcv> {
        let Some(p) = self.series.get(symbol) else {
            return Vec::new();
        };
        let extra: HashMap<u32, &Extra> = self
            .extra
            .get(symbol)
            .map(|e| e.iter().map(|x| (x.0, x)).collect())
            .unwrap_or_default();
        let mut scale = vec![1.0; p.len()];
        for k in (1..p.len()).rev() {
            // The exchange's previous close is close[k] / e^ret; any gap to the close held is a split.
            let prev = p[k].1 as f64 / (p[k].2 as f64).exp();
            scale[k - 1] = scale[k] * prev / p[k - 1].1 as f64;
        }
        p.iter()
            .zip(scale)
            .map(|(x, f)| {
                let c = x.1 as f64;
                let (o, h, l) = extra
                    .get(&x.0)
                    .map_or((c, c, c), |e| (e.1 as f64, e.2 as f64, e.3 as f64));
                gm_domain::analysis::setup::Ohlcv {
                    open: o * f,
                    high: h * f,
                    low: l * f,
                    close: c * f,
                    volume: if c > 0.0 { x.3 as f64 / c / f } else { 0.0 },
                }
            })
            .collect()
    }

    pub fn screen(&self) -> Vec<Screened> {
        let last = self.days.len().saturating_sub(1) as u32;
        let mut out: Vec<Screened> = self
            .series
            .iter()
            // Listings that still trade (seen in the last 5 sessions).
            .filter(|(_, p)| p.last().is_some_and(|x| x.0 + 5 > last))
            .map(|(sym, p)| {
                // Moves beyond a halving or doubling are bad prints or unadjusted actions.
                let returns: Vec<f64> = p
                    .iter()
                    .map(|x| x.2 as f64)
                    .filter(|r| r.abs() < std::f64::consts::LN_2)
                    .collect();
                let values: Vec<f64> = p.iter().map(|x| x.3 as f64).collect();
                let mut s = screen(sym, &returns, &values, p.last().map_or(0.0, |x| x.1 as f64));
                s.etf = gm_domain::analysis::screen::is_etf(
                    sym,
                    self.names.get(sym).map(String::as_str),
                );
                // Once a day, so Explore can list the Buy-now leans without working them out
                // on every request.
                s.lean =
                    gm_domain::analysis::lean::lean(&closes_of(p), None, None).map(|l| l.action);
                s
            })
            .collect();
        out.sort_by(|a, b| b.median_value.total_cmp(&a.median_value));
        out
    }
}

/// Weekdays in the last two-plus years not yet in the store (newest first, so the screen is
/// useful early), up to today's file once NSE has published it (after about 18:30 IST).
fn missing(store: &Store, today_ist: NaiveDate, after_close: bool) -> Vec<NaiveDate> {
    let have: BTreeSet<NaiveDate> = store
        .days
        .iter()
        .copied()
        .chain(store.holidays.iter().copied())
        .collect();
    let end = if after_close {
        today_ist
    } else {
        today_ist.pred_opt().expect("date")
    };
    (0..760)
        .filter_map(|i| end.checked_sub_days(chrono::Days::new(i)))
        // Weekends too: NSE trades some (Diwali's Muhurat session, Budget-day Saturdays), and a
        // missed session would read as a split in `ohlcv`. A weekend without one answers 404 and
        // is remembered as a holiday.
        .filter(|d| !have.contains(d))
        .collect()
}

fn save(state: &AppState, store: &Store) {
    if let Some(dir) = &state.data_dir
        && let Ok(bytes) = serde_json::to_vec(store)
        && let Err(error) = crate::write_atomic(&dir.join(SNAPSHOT), &bytes)
    {
        tracing::warn!(%error, "exchange store not saved");
    }
}

/// Loads the store, then keeps it filled: missing days (newest first), then each evening.
/// The saved store from the data volume, so answers don't wait for the archive after a restart.
pub fn load_snapshot(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT)) else {
        return;
    };
    match serde_json::from_slice::<Store>(&bytes) {
        Ok(mut store) => {
            store.clean_moves();
            let screened = store.screen();
            *state.exchange.write().expect("exchange lock") = (store, screened);
        }
        // A file that can't be read is kept aside, never overwritten by a fresh fetch, so two
        // years of history can be recovered.
        Err(error) => {
            let aside = dir.join(format!("{SNAPSHOT}.unreadable"));
            tracing::error!(%error, ?aside, "exchange store unreadable; kept aside, refetching");
            let _ = std::fs::rename(dir.join(SNAPSHOT), aside);
        }
    }
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let http = gm_integrations::bhavcopy::client();
        // Warnings from the saved store at once, before any new file arrives.
        if !state
            .exchange
            .read()
            .expect("exchange lock")
            .0
            .days
            .is_empty()
        {
            let s = state.clone();
            tokio::task::spawn_blocking(move || compute_warnings(&s));
        }
        loop {
            let now = chrono::Utc::now() + chrono::Duration::minutes(330);
            let after_close =
                now.time() >= chrono::NaiveTime::from_hms_opt(18, 45, 0).expect("time");
            let todo = missing(
                &state.exchange.read().expect("exchange lock").0,
                now.date_naive(),
                after_close,
            );
            let mut fetched = 0;
            'days: for day in todo {
                // A dropped connection is common on a busy archive: three tries, 10 s apart.
                let mut rows = None;
                for attempt in 0..3 {
                    match gm_integrations::bhavcopy::fetch(&http, NSE_ARCHIVES, day).await {
                        Ok(r) => {
                            rows = Some(r);
                            break;
                        }
                        Err(error) if attempt == 2 => {
                            tracing::warn!(%error, %day, "exchange: daily file not fetched; retrying later");
                            break 'days;
                        }
                        Err(_) => tokio::time::sleep(Duration::from_secs(10)).await,
                    }
                }
                if let Some(rows) = rows {
                    state
                        .exchange
                        .write()
                        .expect("exchange lock")
                        .0
                        .add(day, &rows);
                    fetched += 1;
                    if fetched % 25 == 0 {
                        refresh(&state);
                    }
                }
                tokio::time::sleep(PACE).await;
            }
            if fetched > 0 {
                refresh(&state);
                tracing::info!(fetched, "exchange store topped up");
            }
            // The full files (delivery, open, high, low) for every day held, newest first.
            let todo: Vec<NaiveDate> = {
                let guard = state.exchange.read().expect("exchange lock");
                let mut d: Vec<NaiveDate> = guard
                    .0
                    .days
                    .iter()
                    .filter(|d| !guard.0.full_days.contains(d))
                    .copied()
                    .collect();
                d.sort_unstable_by(|a, b| b.cmp(a));
                d
            };
            let mut full = 0;
            for day in todo {
                match gm_integrations::bhavcopy::fetch_full(&http, NSE_ARCHIVES, day).await {
                    Ok(rows) => {
                        state
                            .exchange
                            .write()
                            .expect("exchange lock")
                            .0
                            .add_full(day, &rows);
                        full += 1;
                        if full % 50 == 0 {
                            save(&state, &state.exchange.read().expect("exchange lock").0);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, %day, "exchange: full daily file not fetched; retrying later");
                        break;
                    }
                }
                tokio::time::sleep(PACE).await;
            }
            if full > 0 {
                save(&state, &state.exchange.read().expect("exchange lock").0);
                tracing::info!(full, "exchange full files read");
            }
            // The index closes for every day held, newest first (0.25).
            let todo: Vec<NaiveDate> = {
                let guard = state.exchange.read().expect("exchange lock");
                let mut d: Vec<NaiveDate> = guard
                    .0
                    .days
                    .iter()
                    .filter(|d| !guard.0.indices.contains_key(d))
                    .copied()
                    .collect();
                d.sort_unstable_by(|a, b| b.cmp(a));
                d
            };
            let mut read = 0;
            for day in todo {
                match gm_integrations::bhavcopy::fetch_indices(&http, NSE_ARCHIVES, day).await {
                    Ok(text) => {
                        if let Some(v) = gm_integrations::bhavcopy::parse_indices(&text) {
                            state
                                .exchange
                                .write()
                                .expect("exchange lock")
                                .0
                                .indices
                                .insert(day, v);
                            read += 1;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(%error, %day, "exchange: index file not fetched; retrying later");
                        break;
                    }
                }
                tokio::time::sleep(PACE).await;
            }
            if read > 0 {
                save(&state, &state.exchange.read().expect("exchange lock").0);
                tracing::info!(read, "exchange index closes read");
            }
            if fetched > 0 || full > 0 || state.warnings.read().expect("warnings lock").is_none() {
                let s = state.clone();
                let _ = tokio::task::spawn_blocking(move || compute_warnings(&s)).await;
            }
            tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        }
    });
}

fn refresh(state: &AppState) {
    state.exchange.write().expect("exchange lock").0.tidy();
    // Screening works out every listing's lean (seconds on the whole exchange), so it runs
    // under the read lock and readers keep the previous screen until it is done.
    let screened = state.exchange.read().expect("exchange lock").0.screen();
    let mut guard = state.exchange.write().expect("exchange lock");
    // The lean's live record (0.32): the newest day's leans, once a day.
    crate::lean_record::record(state, &guard.0, &screened);
    guard.1 = screened;
    save(state, &guard.0);
}

/// Today's warnings across the exchange and the study of what followed past firings.
#[derive(Debug, Clone, Serialize)]
pub struct WarningsReport {
    pub as_of: Option<NaiveDate>,
    /// Trading days in the store, and how many have NSE's delivery figures.
    pub days: usize,
    pub days_with_delivery: usize,
    /// The study's first half ends here; the test half follows it.
    pub split_date: Option<NaiveDate>,
    pub listings: Vec<Warned>,
    pub study: Vec<gm_domain::analysis::warnings::StudyRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Warned {
    pub symbol: String,
    pub name: Option<String>,
    /// The most serious kind among its flags.
    pub risk: gm_domain::analysis::warnings::Risk,
    pub flags: Vec<gm_domain::analysis::warnings::Flag>,
    /// Today's traded value, rupees (to order the list).
    pub value: f64,
}

pub type SharedWarnings = std::sync::Arc<std::sync::RwLock<Option<WarningsReport>>>;

/// Every listing's days as the detectors need them, with the exchange's median move each day.
fn detector_days(store: &Store) -> HashMap<String, Vec<gm_domain::analysis::warnings::Day>> {
    use gm_domain::analysis::warnings::Day;
    let mut by_day: Vec<Vec<f64>> = vec![Vec::new(); store.days.len()];
    for points in store.series.values() {
        for p in points {
            if let Some(v) = by_day.get_mut(p.0 as usize)
                && (p.2 as f64).abs() < std::f64::consts::LN_2
            {
                v.push(p.2 as f64);
            }
        }
    }
    let market: Vec<f64> = by_day
        .iter()
        .map(|v| {
            if v.is_empty() {
                0.0
            } else {
                gm_domain::analysis::numeric::quantile_sorted(
                    &gm_domain::analysis::numeric::sorted(v),
                    0.5,
                )
            }
        })
        .collect();
    store
        .series
        .iter()
        .map(|(sym, points)| {
            let extra: HashMap<u32, &Extra> = store
                .extra
                .get(sym)
                .map(|e| e.iter().map(|x| (x.0, x)).collect())
                .unwrap_or_default();
            let days = points
                .iter()
                // Moves beyond a halving or doubling are bad prints or unadjusted actions.
                .filter(|p| (p.2 as f64).abs() < std::f64::consts::LN_2)
                .map(|p| {
                    let e = extra.get(&p.0);
                    let close = p.1 as f64;
                    // The exchange's previous close, from today's close and return.
                    let prev = close / (p.2 as f64).exp();
                    Day {
                        t: p.0,
                        ret: p.2 as f64,
                        market: market.get(p.0 as usize).copied().unwrap_or(0.0),
                        value: p.3 as f64,
                        gap: e
                            .filter(|e| e.1 > 0.0 && prev > 0.0)
                            .map(|e| (e.1 as f64 / prev).ln()),
                        delivery: e.and_then(|e| e.4).map(f64::from),
                        close_at: e.map_or(0, |e| {
                            if p.1 >= e.2 {
                                1
                            } else if p.1 <= e.3 {
                                -1
                            } else {
                                0
                            }
                        }),
                    }
                })
                .collect();
            (sym.clone(), days)
        })
        .collect()
}

/// Flags for the latest day, and the study over the store (first half against second).
pub fn compute_warnings(state: &AppState) {
    use gm_domain::analysis::warnings::{Risk, detect, study};
    let (days, as_of, n_days, n_full, names, split, split_date) = {
        let guard = state.exchange.read().expect("exchange lock");
        let store = &guard.0;
        let split = (store.days.len() / 2) as u32;
        (
            detector_days(store),
            store.days.last().copied(),
            store.days.len(),
            store.full_days.len(),
            store.names.clone(),
            split,
            store.days.get(split as usize).copied(),
        )
    };
    let last = n_days.saturating_sub(1) as u32;
    let day = as_of.map_or_else(
        || "on the last day".to_string(),
        |d| d.format("on %-d %b").to_string(),
    );
    let mut listings: Vec<Warned> = days
        .iter()
        .filter(|(_, d)| d.last().is_some_and(|x| x.t == last))
        .filter_map(|(sym, d)| {
            let etf = gm_domain::analysis::screen::is_etf(sym, names.get(sym).map(String::as_str));
            let flags = detect(d, etf, &day);
            let risk = if flags.iter().any(|f| f.risk == Risk::Manipulation) {
                Risk::Manipulation
            } else {
                Risk::Unusual
            };
            (!flags.is_empty()).then(|| Warned {
                symbol: sym.clone(),
                name: names.get(sym).cloned(),
                risk,
                flags,
                value: d.last().map_or(0.0, |x| x.value),
            })
        })
        .collect();
    listings.sort_by(|a, b| {
        (b.risk == Risk::Manipulation)
            .cmp(&(a.risk == Risk::Manipulation))
            .then(b.value.total_cmp(&a.value))
    });
    // ETFs are left out of the study too: their volume follows creations and redemptions.
    let all: Vec<Vec<gm_domain::analysis::warnings::Day>> = days
        .into_iter()
        .filter(|(sym, _)| {
            !gm_domain::analysis::screen::is_etf(sym, names.get(sym).map(String::as_str))
        })
        .map(|(_, d)| d)
        .collect();
    let rows = study(&all, split);
    tracing::info!(flagged = listings.len(), "warnings computed");
    *state.warnings.write().expect("warnings lock") = Some(WarningsReport {
        as_of,
        days: n_days,
        days_with_delivery: n_full,
        split_date,
        listings,
        study: rows,
    });
}

#[derive(Debug, Deserialize)]
pub struct WarningsQuery {
    /// An NSE or BSE symbol (RELIANCE, RELIANCE.NS or RELIANCE.BO): only its flags.
    symbol: Option<String>,
    limit: Option<usize>,
}

/// Today's cautions: unusual activity and manipulation risk, each with its facts, and what
/// followed such firings in the past.
pub async fn warnings(
    State(state): State<AppState>,
    Query(q): Query<WarningsQuery>,
) -> Json<serde_json::Value> {
    let empty = state.warnings.read().expect("warnings lock").is_none();
    let loaded = !state
        .exchange
        .read()
        .expect("exchange lock")
        .0
        .days
        .is_empty();
    if empty && loaded {
        let s = state.clone();
        let _ = tokio::task::spawn_blocking(move || compute_warnings(&s)).await;
    }
    let guard = state.warnings.read().expect("warnings lock");
    let Some(r) = guard.as_ref() else {
        return Json(serde_json::json!({
            "note": "Warnings are being computed from NSE's daily files; they appear once the store has loaded.",
            "listings": [], "study": [],
        }));
    };
    let wanted = q.symbol.as_deref().map(|s| {
        s.trim_end_matches(".NS")
            .trim_end_matches(".BO")
            .to_ascii_uppercase()
    });
    let listings: Vec<&Warned> = r
        .listings
        .iter()
        .filter(|w| wanted.as_ref().is_none_or(|s| &w.symbol == s))
        .take(q.limit.unwrap_or(50).min(500))
        .collect();
    Json(serde_json::json!({
        "as_of": r.as_of,
        "days": r.days,
        "days_with_delivery": r.days_with_delivery,
        "split_date": r.split_date,
        "n_flagged": r.listings.len(),
        "listings": listings,
        "study": r.study,
        "note": "Cautions, never buy or sell: each says what is unusual today against the share's own last 60 sessions. The study shows how often a firing was followed by a big move within a week, against an ordinary day; only a detector proven there may ever raise a stronger alert.",
    }))
}

/// How many listings each list on the home page shows.
const MOVERS: usize = 10;

/// The home page's "NSE today": the biggest gainers and losers and the most traded on the
/// latest daily file, among listings the screen marks fit to consider (otherwise thinly traded
/// shares at their circuit limits fill the lists).
pub async fn market(State(state): State<AppState>) -> Json<serde_json::Value> {
    let guard = state.exchange.read().expect("exchange lock");
    let (store, screened) = &*guard;
    let Some((last, as_of)) = store.days.iter().enumerate().max_by_key(|(_, d)| **d) else {
        return Json(
            serde_json::json!({ "as_of": null, "gainers": [], "losers": [], "most_traded": [] }),
        );
    };
    let fit: std::collections::HashSet<&str> = screened
        .iter()
        .filter(|s| s.verdict == Verdict::Consider)
        .map(|s| s.symbol.as_str())
        .collect();
    let today: Vec<(&String, Point)> = store
        .series
        .iter()
        .filter(|(s, _)| fit.contains(s.as_str()))
        .filter_map(|(s, points)| {
            points
                .last()
                .filter(|p| p.0 as usize == last)
                .map(|p| (s, *p))
        })
        .collect();
    let item = |(s, p): &(&String, Point)| {
        serde_json::json!({
            "symbol": format!("{s}.NS"),
            "name": store.names.get(*s).cloned().unwrap_or_else(|| (*s).clone()),
            "close": p.1,
            "change": (p.2 as f64).exp_m1(),
            "traded": p.3,
        })
    };
    let top = |mut v: Vec<(&String, Point)>, key: fn(&Point) -> f32| {
        v.sort_by(|a, b| key(&b.1).total_cmp(&key(&a.1)));
        v.iter().take(MOVERS).map(item).collect::<Vec<_>>()
    };
    Json(serde_json::json!({
        "as_of": as_of,
        "source": "NSE bhavcopy (nsearchives)",
        "gainers": top(today.clone(), |p| p.2),
        "losers": top(today.clone(), |p| -p.2),
        "most_traded": top(today, |p| p.3),
    }))
}

pub type Shared = std::sync::Arc<std::sync::RwLock<(Store, Vec<Screened>)>>;

#[derive(Debug, Deserialize)]
pub struct UniverseQuery {
    /// nse (default) | bse | one of `boards::MARKETS`.
    market: Option<String>,
    /// consider | avoid | momentum | all (default consider).
    view: Option<String>,
    /// stock | etf | all (default all).
    kind: Option<String>,
    /// Part of a symbol or name.
    q: Option<String>,
    limit: Option<usize>,
    /// Over the whole list before the limit (0.33): lean | name | price | value | from_high |
    /// momentum | 1d | 3d | 1w | 1m | 1y | vol. Each in its natural order (lean: Buy now first;
    /// name: A–Z; from_high: furthest under first; the rest highest first) unless `dir` says.
    sort: Option<String>,
    /// asc | desc: overrides the key's natural order.
    dir: Option<String>,
}

/// The sort keys `sort_rows` knows (0.33), for the API's description and the app's control.
pub const SORT_KEYS: [&str; 12] = [
    "lean",
    "name",
    "price",
    "value",
    "from_high",
    "momentum",
    "1d",
    "3d",
    "1w",
    "1m",
    "1y",
    "vol",
];

/// Rows by a column over the whole list (0.33). Each key has a natural order (lean: Buy now,
/// Wait, Avoid, then none; name: A–Z; from_high: furthest under its 2-year high first; the rest
/// highest first); `dir` ("asc"/"desc") overrides it. Missing values go last either way; ties by
/// amount traded. An unknown or missing key keeps the list's own order.
fn sort_rows(
    rows: &mut [&Screened],
    by: Option<&str>,
    dir: Option<&str>,
    names: &HashMap<String, String>,
) {
    use gm_domain::analysis::lean::Action;
    use std::cmp::Ordering;
    let Some(by) = by.filter(|b| SORT_KEYS.contains(b)) else {
        return;
    };
    let number = |s: &Screened| -> Option<f64> {
        let v = match by {
            "lean" => Some(match s.lean {
                Some(Action::BuyNow) => 3.0,
                Some(Action::Wait) => 2.0,
                Some(Action::Avoid) => 1.0,
                None => return None,
            }),
            "price" => Some(s.last_close),
            "value" => Some(s.median_value),
            "from_high" => s.from_high_2y,
            "momentum" => s.momentum_12_1,
            "1d" => Some(s.return_1d),
            "3d" => Some(s.return_3d),
            "1w" => Some(s.return_1w),
            "1m" => Some(s.return_1m),
            "1y" => Some(s.return_1y),
            "vol" => Some(s.vol_annual),
            _ => None,
        };
        v.filter(|x| x.is_finite())
    };
    let natural_asc = matches!(by, "name" | "from_high");
    let asc = match dir {
        Some("asc") => true,
        Some("desc") => false,
        _ => natural_asc,
    };
    let name = |s: &Screened| {
        names
            .get(&s.symbol)
            .map_or(s.symbol.to_lowercase(), |n| n.to_lowercase())
    };
    rows.sort_by(|a, b| {
        let primary = if by == "name" {
            name(a).cmp(&name(b))
        } else {
            match (number(a), number(b)) {
                (Some(x), Some(y)) => x.total_cmp(&y),
                // Missing last, whichever way the list runs.
                (Some(_), None) => return Ordering::Less,
                (None, Some(_)) => return Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        };
        let primary = if asc { primary } else { primary.reverse() };
        primary.then(b.median_value.total_cmp(&a.median_value))
    });
}

/// The screened exchange: what is fit to consider and what to avoid, each with its reason.
pub async fn universe(
    State(state): State<AppState>,
    Query(q): Query<UniverseQuery>,
) -> Json<serde_json::Value> {
    let market = q.market.as_deref().unwrap_or("nse");
    let view = q.view.as_deref().unwrap_or("consider");
    let kind = q.kind.as_deref().unwrap_or("all");
    let needle = q.q.as_deref().map(str::to_ascii_uppercase);
    // Today's news can change an NSE listing's lean (owner decision, 5 Dec 2026).
    let overlay = if matches!(market, "nse" | "bse") {
        crate::news_move::nse_overlay(&state).await
    } else {
        Default::default()
    };
    let lean_of = |s: &Screened| overlay.get(&s.symbol).map(|o| o.action).or(s.lean);
    let guard = state.exchange.read().expect("exchange lock");
    let (store, screened) = &*guard;
    // Every market on offer, with how fresh it is, for the picker.
    let nse_as_of = store.days.iter().max().copied();
    let boards = state.markets.read().expect("markets lock");
    let mut list = vec![
        serde_json::json!({"code": "nse", "name": "India (NSE)", "index": "every share and ETF", "as_of": nse_as_of}),
        serde_json::json!({"code": "bse", "name": "India (BSE)", "index": "BSE listings of NSE's shares", "as_of": nse_as_of}),
    ];
    list.extend(crate::boards::MARKETS.iter().map(|(code, name, index, _)| {
        serde_json::json!({"code": code, "name": name, "index": index,
            "as_of": boards.get(*code).and_then(|b| b.as_of)})
    }));
    if let Some((code, name, index, file)) = crate::boards::MARKETS.iter().find(|m| m.0 == market) {
        let empty = crate::boards::Board::default();
        let b = boards.get(*code).unwrap_or(&empty);
        let label = match *code {
            "nyse" => "NYSE",
            "nasdaq" => "NASDAQ",
            _ => "",
        };
        let penny = penny_checks(&state, label, "");
        let fits = |s: &Screened| match view {
            "penny" => penny.contains_key(&s.symbol),
            "avoid" => s.verdict == Verdict::Avoid,
            "all" => true,
            "momentum" => s.verdict == Verdict::Consider && !s.etf && s.momentum_12_1.is_some(),
            _ => s.verdict == Verdict::Consider,
        };
        let matches = |s: &Screened| {
            needle.as_ref().is_none_or(|n| {
                s.symbol.contains(n.as_str())
                    || b.names
                        .get(&s.symbol)
                        .is_some_and(|x| x.to_ascii_uppercase().contains(n.as_str()))
            })
        };
        let mut items: Vec<&Screened> = b.items.iter().filter(|s| fits(s) && matches(s)).collect();
        if view == "penny" {
            sort_penny(&mut items, &penny);
        } else if view == "momentum" {
            // The past year's strongest movers, as on NSE (0.29): the top 30 by 12-1 momentum.
            items.sort_by(|a, b| {
                b.momentum_12_1
                    .unwrap_or(0.0)
                    .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
            });
            items.truncate(gm_domain::analysis::screen::MOMENTUM_TOP);
        } else {
            sort_rows(&mut items, q.sort.as_deref(), q.dir.as_deref(), &b.names);
        }
        items.truncate(q.limit.unwrap_or(200).min(2000));
        let consider = b
            .items
            .iter()
            .filter(|s| s.verdict == Verdict::Consider)
            .count();
        let names: HashMap<&String, &String> = items
            .iter()
            .filter_map(|s| b.names.get_key_value(&s.symbol))
            .collect();
        return Json(serde_json::json!({
            "market": code,
            "markets": list,
            "suffix": "",
            "currency": b.currency,
            "as_of": b.as_of,
            "days_of_history": b.items.iter().map(|s| s.n_days).max().unwrap_or(0),
            "n_listings": b.items.len(),
            "n_consider": consider,
            "n_avoid": b.items.len() - consider,
            "note": if b.refreshed.is_none() {
                format!("{name}: the {index} are being fetched (one a second); {} so far, and the list fills in as they arrive.", b.items.len())
            } else if view == "penny" {
                penny_note(label)
            } else if view == "momentum" {
                US_MOMENTUM.to_string()
            } else if crate::boards::is_listing_board(code) {
                format!("{name}: {} {index} from Nasdaq Trader's daily symbol directory, screened on five years of Yahoo daily prices{}. Each row's lights are facts, not advice: the lean was tested on NSE, and on US shares it showed no edge. Shares that left the exchange are missing (Yahoo drops them).",
                    b.items.len() + b.failed.len(),
                    if b.failed.is_empty() { String::new() } else { format!(" ({} not answered by Yahoo this time)", b.failed.len()) })
            } else if *code == "fx" {
                format!("{name}: {index}, screened on five years of Yahoo daily prices for history and swings only: currency pairs report no trading volume. Each pair is priced in its second currency (USD/INR in rupees, EUR/USD in dollars). RBI lets residents trade forex only in the pairs on Indian exchanges; each row says whether it is one, and the rest are watch only.")
            } else if crate::boards::is_curated(code) {
                format!("{name}: {index}, screened on five years of Yahoo daily prices for history and swings only. Prices are in US dollars (front-month futures); each instrument's page shows its results in rupees. Each row says how a resident of India can hold it: gold and silver through ETFs on NSE, copper, aluminium, crude and gas as MCX futures, the rest watch only.")
            } else {
                format!("{name}: the {} members of the {index}, screened on five years of Yahoo daily prices{}. Index members are large and traded every day; traded value is shown in rupees at today's rate. Membership from Wikipedia, {}.",
                    crate::boards::members(file).len(),
                    if b.failed.is_empty() { String::new() } else { format!(" ({} not answered by Yahoo this time)", b.failed.len()) },
                    crate::boards::source(file).rsplit_once('(').map_or("", |(_, d)| d.trim_end_matches(')')))
            },
            "source": if crate::boards::is_curated(code) { "Yahoo Finance daily bars; list chosen from NSE's currency derivatives and RBI's rules" } else if crate::boards::is_listing_board(code) { "Yahoo Finance daily bars; members from Nasdaq Trader's symbol directory" } else { "Yahoo Finance daily bars; members from Wikipedia" },
            "names": names,
            // Each row's last month of closes. No Buy now / Avoid outside NSE (0.29): the lean was
            // tested on NSE and showed no edge in the US; the row's lights are in its reasons.
            "leans": items.iter().map(|s| (&s.symbol, serde_json::json!({"action": null, "spark": b.sparks.get(&s.symbol)}))).collect::<HashMap<_, _>>(),
            "lean_tested": false,
            "penny": (view == "penny").then_some(&penny),
            "items": items,
        }));
    }
    drop(boards);
    // BSE: the same companies' BSE listings (BSE's own files can't be fetched under its terms).
    let (suffix, market_note) = if market == "bse" {
        (
            ".BO",
            Some(
                "BSE listings of the shares NSE trades: the same companies, opened on BSE. The screen's figures come from NSE, where most of their trading happens; BSE's own daily file isn't fetched because its terms couldn't be confirmed.",
            ),
        )
    } else {
        (".NS", None)
    };
    // While NSE trades, each row's lean sees today's live price (0.29): the same rule as on the
    // closes, with today's price as the latest one. Only a tick newer than the file's last day.
    let last_day = store.days.last().copied();
    let ist = chrono::FixedOffset::east_opt(19_800).expect("IST");
    let live = |sym: &str| {
        state
            .stream
            .last(&format!("{sym}{suffix}"))
            .filter(|t| last_day.is_none_or(|d| t.tick_time.with_timezone(&ist).date_naive() > d))
            .map(|t| (t.price, t.tick_time))
    };
    let penny = penny_checks(&state, "NSE", ".NS");
    let market_today = market_today(
        store,
        state.stream.last("^NSEI").map(|t| (t.price, t.tick_time)),
        last_day,
        ist,
    );
    if view == "penny" {
        let mut m: Vec<&Screened> = screened
            .iter()
            .filter(|s| !s.etf && penny.contains_key(&s.symbol))
            .filter(|s| {
                needle.as_ref().is_none_or(|n| {
                    s.symbol.contains(n.as_str())
                        || store
                            .names
                            .get(&s.symbol)
                            .is_some_and(|x| x.to_ascii_uppercase().contains(n.as_str()))
                })
            })
            .collect();
        sort_penny(&mut m, &penny);
        return Json(serde_json::json!({
            "as_of": store.days.iter().max(),
            "days_of_history": store.days.len(),
            "n_listings": screened.len(),
            "n_consider": m.len(),
            "n_avoid": 0,
            "note": penny_note("NSE"),
            "source": "NSE bhavcopy (nsearchives); company statements from Yahoo",
            "market": market,
            "markets": list,
            "suffix": suffix,
            "currency": "INR",
            "market_today": market_today,
            "names": names_of(&store.names, &m),
            "leans": leans_of(&store.series, &m, &overlay, last_day, &live),
            "penny": penny,
            "items": m,
        }));
    }
    if view == "five_star" {
        // The partner's 5-Star Setup: liquid stocks whose checklist holds at the latest close
        // and that sit within 5% of the base's high (or have broken it). No call: the study
        // found no edge (five_star.json).
        // Rows that pass, then (0.23) "almost there": one item short, saying which.
        let mut m: Vec<(Screened, f64, bool)> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf)
            .filter(|s| {
                needle.as_ref().is_none_or(|n| {
                    s.symbol.contains(n.as_str())
                        || store
                            .names
                            .get(&s.symbol)
                            .is_some_and(|x| x.to_ascii_uppercase().contains(n.as_str()))
                })
            })
            .filter_map(|s| {
                let c = store.five_star(&s.symbol)?;
                let missing = c.missing();
                (missing.len() <= 1 && c.from_resistance >= -WATCH_NEAR).then(|| {
                    let mut row = s.clone();
                    row.reasons = vec![format!(
                        "{}{} weeks under its high of {:.2}, now {:.1}% {} it; fell {:.0}% at most; last two weeks {:.2} times the base's daily move; {:.1} times the volume on up days.",
                        missing.first().map_or(String::new(), |m| format!("Almost there: lacks {m}. ")),
                        (c.base_days as f64 / 5.0).round(),
                        c.resistance,
                        c.from_resistance.abs() * 100.0,
                        if c.from_resistance > 0.0 { "above" } else { "below" },
                        c.depth * 100.0,
                        c.tightness,
                        c.volume_ratio
                    )];
                    (row, c.from_resistance, c.passes)
                })
            })
            .collect();
        // Full matches first; within each, breakouts first, then the nearest to breaking out.
        m.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.total_cmp(&a.1)));
        let n_pass = m.iter().filter(|r| r.2).count();
        let n_almost = m.len() - n_pass;
        let m: Vec<&Screened> = m.iter().map(|(s, _, _)| s).collect();
        return Json(serde_json::json!({
            "as_of": store.days.iter().max(),
            "days_of_history": store.days.len(),
            "n_listings": screened.len(),
            "n_consider": screened.iter().filter(|s| s.verdict == Verdict::Consider).count(),
            "n_avoid": screened.iter().filter(|s| s.verdict == Verdict::Avoid).count(),
            // Few is normal: the study found 141 breakouts passing the whole checklist in 12 years.
            "note": format!(
                "{} today, and {n_almost} more one item short (listed after them, marked \"Almost there\"). Few is normal: the whole checklist is strict, and about 12 breakouts a year passed it across all of NSE since 2016, so most days show 0 to 3. {FIVE_STAR_NOTE}",
                match n_pass {
                    0 => "No stock matches".to_string(),
                    1 => "1 stock matches".to_string(),
                    n => format!("{n} stocks match"),
                }
            ),
            "source": "NSE bhavcopy (nsearchives)",
            "market": market,
            "markets": list,
            "suffix": suffix,
            "currency": "INR",
            "market_today": market_today,
            "names": names_of(&store.names, &m),
            // Sparklines, the action and the cost of ₹10 lakh, as on every other view.
            "leans": leans_of(&store.series, &m, &overlay, last_day, &live),
            "items": m,
        }));
    }
    if view == "momentum" {
        // The momentum lean: the strongest 12-1 month movers among stocks fit to consider.
        let mut m: Vec<&Screened> = screened
            .iter()
            .filter(|s| s.verdict == Verdict::Consider && !s.etf && s.momentum_12_1.is_some())
            .collect();
        m.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(0.0)
                .total_cmp(&a.momentum_12_1.unwrap_or(0.0))
        });
        m.truncate(gm_domain::analysis::screen::MOMENTUM_TOP);
        // The search box narrows the 30 as it does every other view (0.23).
        m.retain(|s| {
            needle.as_ref().is_none_or(|n| {
                s.symbol.contains(n.as_str())
                    || store
                        .names
                        .get(&s.symbol)
                        .is_some_and(|x| x.to_ascii_uppercase().contains(n.as_str()))
            })
        });
        return Json(serde_json::json!({
            "as_of": store.days.iter().max(),
            "days_of_history": store.days.len(),
            "n_listings": screened.len(),
            "n_consider": screened.iter().filter(|s| s.verdict == Verdict::Consider).count(),
            "n_avoid": screened.iter().filter(|s| s.verdict == Verdict::Avoid).count(),
            "note": gm_domain::analysis::screen::MOMENTUM_EVIDENCE,
            "source": "NSE bhavcopy (nsearchives)",
            "market": market,
            "markets": list,
            "suffix": suffix,
            "currency": "INR",
            "market_today": market_today,
            "names": names_of(&store.names, &m),
            // Sparklines, the action and the cost of ₹10 lakh, as on every other view.
            "leans": leans_of(&store.series, &m, &overlay, last_day, &live),
            "items": m,
        }));
    }
    let mut items: Vec<&Screened> = screened
        .iter()
        .filter(|s| match view {
            "avoid" => s.verdict == Verdict::Avoid,
            "all" => true,
            "buy_now" => {
                s.verdict == Verdict::Consider
                    && lean_of(s) == Some(gm_domain::analysis::lean::Action::BuyNow)
            }
            _ => s.verdict == Verdict::Consider,
        })
        .filter(|s| match kind {
            "etf" => s.etf,
            "stock" => !s.etf,
            _ => true,
        })
        .filter(|s| {
            needle.as_ref().is_none_or(|n| {
                s.symbol.contains(n.as_str())
                    || store
                        .names
                        .get(&s.symbol)
                        .is_some_and(|x| x.to_ascii_uppercase().contains(n.as_str()))
            })
        })
        .collect();
    match q.sort.as_deref() {
        // Buy now is ranked by the past year's rise (skipping the last month): the one ranking
        // the NSE study backs (MOMENTUM_EVIDENCE).
        None if view == "buy_now" => items.sort_by(|a, b| {
            b.momentum_12_1
                .unwrap_or(f64::MIN)
                .total_cmp(&a.momentum_12_1.unwrap_or(f64::MIN))
        }),
        by => sort_rows(&mut items, by, q.dir.as_deref(), &store.names),
    }
    items.truncate(q.limit.unwrap_or(200).min(2000));
    let consider = screened
        .iter()
        .filter(|s| s.verdict == Verdict::Consider)
        .count();
    let avoid_for = |why: &str| {
        screened
            .iter()
            .filter(|s| s.verdict == Verdict::Avoid && s.reasons.iter().any(|r| r.starts_with(why)))
            .count()
    };
    Json(serde_json::json!({
        "as_of": store.days.iter().max(),
        "days_of_history": store.days.len(),
        "n_listings": screened.len(),
        "n_consider": consider,
        "n_avoid": screened.len() - consider,
        // Why the Avoid list is long, by reason (a listing can have more than one; 0.23).
        "avoid_reasons": {
            "thin": avoid_for("Hard to sell"),
            "new": avoid_for("Only "),
            "jumpy": avoid_for("Very jumpy"),
        },
        "source": "NSE bhavcopy (nsearchives)",
        "market": market,
        "markets": list,
        "suffix": suffix,
        "currency": "INR",
        "market_today": market_today,
        "note": market_note.map(str::to_string).or_else(structure_note),
        "names": names_of(&store.names, &items),
        "leans": leans_of(&store.series, &items, &overlay, last_day, &live),
        "items": items,
    }))
}

/// Today's penny check for a board (from `penny::build`): symbol as the board lists it → whether
/// it passes the potential rule and, if not, why.
fn penny_checks(state: &AppState, label: &str, suffix: &str) -> HashMap<String, serde_json::Value> {
    let live = state.penny.read().expect("penny lock");
    live.as_ref()
        .and_then(|v| v["markets"][label].as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|r| {
            let sym = r["symbol"].as_str()?.trim_end_matches(suffix).to_string();
            Some((sym, serde_json::json!({"passes": r["passes"], "why_not": r["why_not"], "business": r["business"]})))
        })
        .collect()
}

/// Passing first, then by traded value.
fn sort_penny(items: &mut [&Screened], checks: &HashMap<String, serde_json::Value>) {
    let passes = |s: &Screened| checks.get(&s.symbol).is_some_and(|c| c["passes"] == true);
    items.sort_by(|a, b| {
        passes(b)
            .cmp(&passes(a))
            .then(b.median_value.total_cmp(&a.median_value))
    });
}

/// The penny tab's note: what a penny share is here, the rule, and the base rates.
fn penny_note(label: &str) -> String {
    let line = if label == "NSE" {
        "under ₹50, traded ₹10 lakh or more on a typical day"
    } else {
        "under $5, traded $100,000 or more on a typical day"
    };
    format!(
        "Penny shares on {label}: {line}. Rows passing the potential rule come first: sales up 20% or more on the year before, profitable over the last year (a turnaround counts), debt at most equity, cash coming in from the business, and the safer list's price, swing and fall limits. Each other row says why not. Not proven: the rule was written before its test, and one test of about two years is not proof. On NSE 2016–23, of shares under ₹10, 4% reached 10 times their price within 3 years and 37% were wiped out: if at all, a basket, with money you could lose."
    )
}

/// The momentum list outside NSE (0.29), with the US test (`bin/lean_study --market us`).
const US_MOMENTUM: &str = "The 30 that rose most over the past year (leaving out the last month), among those that pass the safety checks. A list, not a proven edge outside India: on today's S&P 500 since 2017 the top tenth by this measure beat the average share by 0.82% a month, positive in both halves but within chance (t 1.7, short of 2). On NSE the same list passed (+0.70% a month, t 2.9).";

/// NIFTY 50 now, for Explore's header (0.29): today's move and where it stands against its
/// 200-day average. A falling market does not change the leans: on NSE since 2016, Buy now months
/// with NIFTY under its 200-day average still averaged +2.69% after costs (t 1.3), though fewer
/// rose (45% against 52%); see `bin/lean_study`'s market_state table.
fn market_today(
    store: &Store,
    tick: Option<(f64, chrono::DateTime<chrono::Utc>)>,
    last_day: Option<NaiveDate>,
    ist: chrono::FixedOffset,
) -> Option<serde_json::Value> {
    let mut closes: Vec<f64> = store
        .indices
        .values()
        .map(|v| v[0])
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    let prev = *closes.last()?;
    let live =
        tick.filter(|(_, at)| last_day.is_none_or(|d| at.with_timezone(&ist).date_naive() > d));
    if let Some((p, _)) = live {
        closes.push(p);
    }
    let now = *closes.last()?;
    let avg =
        (closes.len() >= 200).then(|| closes[closes.len() - 200..].iter().sum::<f64>() / 200.0)?;
    let today = live.map(|(p, _)| p / prev - 1.0);
    Some(serde_json::json!({
        "nifty": now, "today": today, "over_average": now / avg - 1.0, "live": live.is_some(),
        "words": format!(
            "NIFTY 50 {}{:.1}% {} its 200-day average. A falling market doesn't change the leans: on NSE since 2016, Buy now months with NIFTY under its average still averaged +2.7% after costs, though fewer rose (45% against 52%).",
            today.map_or(String::new(), |t| format!("{} {:.1}% today, ", if t < 0.0 { "down" } else { "up" }, t.abs() * 100.0)),
            (now / avg - 1.0).abs() * 100.0,
            if now >= avg { "above" } else { "under" },
        ),
    }))
}

/// Split-adjusted closes: walked back from the last close through the stored returns.
pub(crate) fn closes_of(pts: &[Point]) -> Vec<f64> {
    let last = pts.last().map_or(f64::NAN, |p| f64::from(p.1));
    let mut closes = vec![last; pts.len()];
    for i in (0..pts.len().saturating_sub(1)).rev() {
        closes[i] = closes[i + 1] / f64::from(pts[i + 1].2).exp();
    }
    closes
}

/// When to sell (0.23): below the lean's stop (the 200-day average, or 4% under the price,
/// whichever is closer), and otherwise once the month the lean was measured over ends, counted
/// in weekdays from the last close.
pub(crate) fn exit_of(
    closes: &[f64],
    l: Option<&gm_domain::analysis::lean::Lean>,
    last_day: Option<NaiveDate>,
) -> serde_json::Value {
    use gm_domain::analysis::lean::{HORIZON, stop_for};
    match (l, closes.last()) {
        (Some(l), Some(&entry)) => serde_json::json!({
            "stop": stop_for(entry, l.flip_level),
            "sell_by": last_day.map(|d| crate::plan::sell_by(d, HORIZON)),
        }),
        _ => serde_json::Value::Null,
    }
}

/// A listing's lean today with news applied (0.22): what Plan offers and shows.
pub(crate) fn lean_now(
    pts: &[Point],
    news: Option<&crate::news_move::NewsLean>,
    last_day: Option<NaiveDate>,
) -> serde_json::Value {
    let closes = closes_of(pts);
    let l = gm_domain::analysis::lean::lean(&closes, None, None);
    serde_json::json!({
        "exit": exit_of(&closes, l.as_ref(), last_day),
        "action": news.map(|n| n.action).or(l.as_ref().map(|l| l.action)),
        "news_driven": news.is_some(),
        "driver": news.and_then(|n| n.driver.as_ref()),
        "headline": l.as_ref().map(|l| l.headline.as_str()),
        "spark": &closes[closes.len().saturating_sub(crate::lean::SPARK_DAYS)..],
    })
}

/// Per listed item (0.20, #276): its lean, a sparkline and how far a ₹10 lakh order moves its
/// price, from the store's own closes (chained from NSE's split-adjusted returns).
/// Today's live price and its time for a listed symbol, when there is one newer than the file.
type LivePrice<'a> = dyn Fn(&str) -> Option<(f64, chrono::DateTime<chrono::Utc>)> + 'a;

fn leans_of<'a>(
    series: &'a HashMap<String, Vec<Point>>,
    items: &[&Screened],
    news: &HashMap<String, crate::news_move::NewsLean>,
    last_day: Option<NaiveDate>,
    live: &LivePrice<'_>,
) -> HashMap<&'a String, serde_json::Value> {
    use gm_domain::analysis::{impact, lean};
    items
        .iter()
        .filter_map(|s| series.get_key_value(&s.symbol))
        .map(|(sym, pts)| {
            let mut closes = closes_of(pts);
            let now = live(sym.as_str());
            if let Some((price, _)) = now {
                closes.push(price);
            }
            let year = &pts[pts.len().saturating_sub(250)..];
            let r: Vec<f64> = year.iter().map(|p| f64::from(p.2)).collect();
            let m = r.iter().sum::<f64>() / r.len().max(1) as f64;
            let sd =
                (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / r.len().max(2) as f64).sqrt();
            let mut v: Vec<f64> = year
                .iter()
                .map(|p| f64::from(p.3))
                .filter(|v| *v > 0.0)
                .collect();
            v.sort_by(f64::total_cmp);
            let l = lean::lean(&closes, None, None);
            let n = news.get(sym.as_str());
            (
                sym,
                serde_json::json!({
                    "action": n.map(|n| n.action).or(l.as_ref().map(|l| l.action)),
                    "news_driven": n.is_some(),
                    "driver": n.and_then(|n| n.driver.as_ref()),
                    "headline": l.as_ref().map(|l| l.headline.as_str()),
                    "spark": &closes[closes.len().saturating_sub(crate::lean::SPARK_DAYS)..],
                    "impact_10l": v.get(v.len() / 2).and_then(|d| impact::impact(1e6, *d, sd)),
                    "exit": exit_of(&closes, l.as_ref(), last_day),
                    // Set when today's live price is in the lean and the sparkline.
                    "live_at": now.map(|(_, at)| at),
                }),
            )
        })
        .collect()
}

/// The NSE-wide physics study (`bin/physics`), quoted where it applies.
const PHYSICS: &str = include_str!("physics.json");

/// How NSE's shares move together, from the random-matrix study (0.19, #265).
fn structure_note() -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(PHYSICS).ok()?;
    let s = &v["random_matrices"]["spectrum"];
    let rv = &v["random_matrices"]["realised_vol"];
    Some(format!(
        "Why to own several shares, not one: NSE's shares mostly rise and fall together (the whole market moving as one is {:.0}% of their daily ups and downs; {} most-traded shares studied). Mixing them carefully cut the swings from {:.0}% a year to {:.0}% (checked on {} later quarters).",
        s["market_share"].as_f64()? * 100.0,
        s["n"],
        rv["raw"].as_f64()? * 100.0,
        rv["clipped"].as_f64()? * 100.0,
        v["random_matrices"]["windows"]
    ))
}

fn names_of<'a>(
    names: &'a HashMap<String, String>,
    items: &[&Screened],
) -> HashMap<&'a String, &'a String> {
    items
        .iter()
        .filter_map(|s| names.get_key_value(&s.symbol))
        .collect()
}

#[cfg(test)]
mod tests {
    /// 0.29: in the session, a row's lean is the same rule with today's live price as the
    /// latest close. A steady riser isn't Avoid; with a live price 20% down it is, and its spark
    /// ends at the live price.
    #[test]
    fn a_live_price_reaches_the_lean_and_the_sparkline() {
        use gm_domain::analysis::lean::Action;
        let mut close = 100.0_f64;
        let pts: Vec<super::Point> = (0..320)
            .map(|k| {
                // Up 0.1% a day with a small wobble, so it is rising and calm.
                let r: f64 = 0.001 + if k % 2 == 0 { 0.002 } else { -0.002 };
                close *= r.exp();
                super::Point(k, close as f32, r as f32, 5e7)
            })
            .collect();
        let rets: Vec<f64> = pts.iter().map(|p| f64::from(p.2)).collect();
        let vals: Vec<f64> = pts.iter().map(|p| f64::from(p.3)).collect();
        let s = gm_domain::analysis::screen::screen("ABC", &rets, &vals, close);
        let series = std::collections::HashMap::from([("ABC".to_string(), pts)]);
        let news = std::collections::HashMap::new();
        let none = |_: &str| None;
        let calm = super::leans_of(&series, &[&s], &news, None, &none);
        let row = &calm[&"ABC".to_string()];
        assert_ne!(row["action"], serde_json::json!(Action::Avoid), "{row}");
        assert!(row["live_at"].is_null());
        let at = chrono::Utc::now();
        let fall = move |_: &str| Some((close * 0.8, at));
        let live = super::leans_of(&series, &[&s], &news, None, &fall);
        let row = &live[&"ABC".to_string()];
        assert_eq!(row["action"], serde_json::json!(Action::Avoid), "{row}");
        assert!(!row["live_at"].is_null());
        let spark = row["spark"].as_array().unwrap();
        assert!((spark.last().unwrap().as_f64().unwrap() - close * 0.8).abs() < 1e-6);
    }

    use super::*;
    use gm_integrations::bhavcopy::Row;

    fn row(sym: &str, close: f64, prev: f64, vol: f64) -> Row {
        Row {
            symbol: sym.into(),
            open: prev,
            high: close,
            low: prev,
            close,
            prev_close: prev,
            volume: vol,
            name: None,
        }
    }

    /// A 1:5 split whose previous close NSE didn't adjust is not an 80% fall (0.27).
    #[test]
    fn an_unadjusted_split_is_not_a_fall() {
        let mut s = Store::default();
        for (k, (c, p)) in [(100.0, 99.0), (102.0, 100.0), (20.6, 102.0), (21.0, 20.6)]
            .into_iter()
            .enumerate()
        {
            s.add(
                NaiveDate::from_ymd_opt(2026, 11, 23 + k as u32).unwrap(),
                &[row("AAA", c, p, 1e6)],
            );
        }
        let closes = closes_of(&s.series["AAA"]);
        // Rescaled to the new share count: no day falls more than a few percent.
        assert!(
            closes.windows(2).all(|w| (w[1] / w[0] - 1.0).abs() < 0.05),
            "{closes:?}"
        );
        assert!(
            (closes[3] - 21.0).abs() < 1e-3 && (closes[1] - 20.6).abs() < 1e-3,
            "{closes:?}"
        );
        // A saved store from before is cleaned when read.
        s.series.get_mut("AAA").unwrap()[2].2 = (20.6f32 / 102.0).ln();
        s.clean_moves();
        assert_eq!(s.series["AAA"][2].2, 0.0);
    }

    #[test]
    fn a_saved_store_reads_back_including_days_without_delivery() {
        use gm_integrations::bhavcopy::FullRow;
        let mut s = Store::default();
        let day = NaiveDate::from_ymd_opt(2026, 11, 27).unwrap();
        s.add(day, &[row("AAA", 101.0, 100.0, 1e6)]);
        let full = |d: Option<f64>| FullRow {
            symbol: "AAA".into(),
            open: 100.5,
            high: 101.0,
            low: 100.0,
            close: 101.0,
            prev_close: 100.0,
            delivery_pct: d,
        };
        s.add_full(day, &[full(None)]);
        let back: Store = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(back.days, [day]);
        let e = back.extra["AAA"][0];
        assert_eq!((e.1, e.2, e.3, e.4), (100.5, 101.0, 100.0, None));
        assert!(back.full_days.contains(&day));
    }

    #[test]
    fn days_add_up_trim_to_the_newest_and_holidays_are_remembered() {
        let mut s = Store::default();
        let d0 = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        for i in 0..(KEEP_DAYS as u64 + 10) {
            let day = d0 - chrono::Days::new(i);
            s.add(day, &[row("AAA", 100.0 + i as f64, 100.0, 1e6)]);
        }
        s.add(NaiveDate::from_ymd_opt(2026, 11, 3).unwrap(), &[]);
        s.tidy();
        assert_eq!(s.days.len(), KEEP_DAYS);
        assert_eq!(s.days.last(), Some(&d0));
        assert!(s.days.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(s.series["AAA"].len(), KEEP_DAYS);
        assert!(
            s.holidays
                .contains(&NaiveDate::from_ymd_opt(2026, 11, 3).unwrap())
        );
        let todo = missing(&s, NaiveDate::from_ymd_opt(2026, 11, 4).unwrap(), false);
        assert!(
            !todo.contains(&NaiveDate::from_ymd_opt(2026, 11, 3).unwrap()) && !todo.contains(&d0)
        );
        // Sunday 8 Nov 2026 was Diwali's Muhurat session: weekends are asked for too.
        let sunday = NaiveDate::from_ymd_opt(2026, 11, 8).unwrap();
        assert!(
            missing(
                &Store::default(),
                NaiveDate::from_ymd_opt(2026, 11, 10).unwrap(),
                false
            )
            .contains(&sunday)
        );
        let screened = s.screen();
        assert_eq!(screened.len(), 1);
        assert_eq!(screened[0].symbol, "AAA");
    }

    #[test]
    fn a_column_sorts_the_whole_list_highest_first() {
        let row = |sym: &str, year: f64| {
            let mut x = gm_domain::analysis::screen::screen(sym, &[0.01; 300], &[1e8; 301], 100.0);
            x.return_1y = year;
            x
        };
        let (a, b, c) = (row("A", 0.1), row("B", 0.5), row("C", -0.2));
        let none = HashMap::new();
        let order = |rows: &[&Screened]| rows.iter().map(|s| s.symbol.clone()).collect::<Vec<_>>();
        let mut rows = vec![&a, &b, &c];
        sort_rows(&mut rows, Some("1y"), None, &none);
        assert_eq!(order(&rows), ["B", "A", "C"]);
        // The other way round.
        sort_rows(&mut rows, Some("1y"), Some("asc"), &none);
        assert_eq!(order(&rows), ["C", "A", "B"]);
        // An unknown column keeps the list's order.
        let mut rows = vec![&a, &b, &c];
        sort_rows(&mut rows, Some("nonsense"), None, &none);
        assert_eq!(rows[0].symbol, "A");
    }

    /// 0.33: Buy now first, then Wait, Avoid and none, ties by amount traded; names A–Z by the
    /// company's name; the fall from the high furthest first, missing last both ways.
    #[test]
    fn explore_sorts_by_lean_name_and_fall_from_the_high() {
        use gm_domain::analysis::lean::Action;
        let row = |sym: &str, lean: Option<Action>, value: f64, high: Option<f64>| {
            let mut x = gm_domain::analysis::screen::screen(sym, &[0.01; 300], &[1e8; 301], 100.0);
            x.lean = lean;
            x.median_value = value;
            x.from_high_2y = high;
            x
        };
        let w = row("W", Some(Action::Wait), 5e8, Some(-0.1));
        let b1 = row("B1", Some(Action::BuyNow), 1e8, Some(-0.3));
        let b2 = row("B2", Some(Action::BuyNow), 9e8, None);
        let av = row("AV", Some(Action::Avoid), 7e8, Some(-0.5));
        let n = row("N", None, 8e8, Some(-0.05));
        let order = |rows: &[&Screened]| rows.iter().map(|s| s.symbol.clone()).collect::<Vec<_>>();
        let names = HashMap::from([
            ("W".to_string(), "Zeta Ltd".to_string()),
            ("B1".to_string(), "alpha Ltd".to_string()),
        ]);
        let mut rows = vec![&w, &b1, &b2, &av, &n];
        sort_rows(&mut rows, Some("lean"), None, &names);
        assert_eq!(order(&rows), ["B2", "B1", "W", "AV", "N"]);
        sort_rows(&mut rows, Some("lean"), Some("asc"), &names);
        assert_eq!(order(&rows), ["AV", "W", "B2", "B1", "N"]);
        sort_rows(&mut rows, Some("name"), None, &names);
        assert_eq!(order(&rows), ["B1", "AV", "B2", "N", "W"]);
        sort_rows(&mut rows, Some("from_high"), None, &names);
        assert_eq!(order(&rows), ["AV", "B1", "W", "N", "B2"]);
        sort_rows(&mut rows, Some("from_high"), Some("desc"), &names);
        assert_eq!(order(&rows), ["N", "W", "B1", "AV", "B2"]);
    }

    #[test]
    fn the_screen_carries_each_listing_s_lean() {
        // Two years of a wavy rise: enough days for a lean.
        let mut close = 100.0_f32;
        let pts: Vec<Point> = (0..KEEP_DAYS as u32)
            .map(|t| {
                let r = 0.002 + 0.01 * (t as f32 * 1.7).sin();
                close *= r.exp();
                Point(t, close, r, 1e9)
            })
            .collect();
        let s = Store {
            days: vec![NaiveDate::from_ymd_opt(2026, 11, 2).unwrap(); KEEP_DAYS],
            series: HashMap::from([("UP".to_string(), pts.clone())]),
            ..Store::default()
        };
        let screened = s.screen();
        let want = gm_domain::analysis::lean::lean(&closes_of(&pts), None, None).map(|l| l.action);
        assert!(want.is_some());
        assert_eq!(screened[0].lean, want);
        // The closes walked back from the last one match the stored ones.
        let c = closes_of(&pts);
        assert!(
            (c[0] / f64::from(pts[0].1) - 1.0).abs() < 1e-4,
            "{} vs {}",
            c[0],
            pts[0].1
        );
    }

    #[test]
    fn a_split_is_not_a_fall_in_the_bars() {
        let mut s = Store::default();
        let d0 = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        // 200 on day 0, 202 on day 1, then a 1:2 split: 101 against an adjusted previous close of 101.
        s.add(d0, &[row("AAA", 200.0, 200.0, 1e6)]);
        s.add(d0 + chrono::Days::new(1), &[row("AAA", 202.0, 200.0, 1e6)]);
        s.add(d0 + chrono::Days::new(2), &[row("AAA", 101.0, 101.0, 2e6)]);
        let b = s.ohlcv("AAA");
        let closes: Vec<f64> = b
            .iter()
            .map(|x| (x.close * 100.0).round() / 100.0)
            .collect();
        assert_eq!(closes, [100.0, 101.0, 101.0]);
        // Volume in today's shares: the 1e6 shares before the split are 2e6 now.
        assert!((b[0].volume - 2e6).abs() < 1.0, "{}", b[0].volume);
        assert!(s.ohlcv("NONE").is_empty());
    }
}
