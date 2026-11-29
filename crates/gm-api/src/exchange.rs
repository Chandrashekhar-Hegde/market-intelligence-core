//! Every NSE stock and ETF, from NSE's own daily files: the last two years of closes and traded
//! values, kept on the data volume and topped up each evening, and the screen built on them
//! (`/api/v1/universe`). One file a day covers the whole exchange.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
};
use chrono::{Datelike, NaiveDate};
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
}

impl Store {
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
            let ret = (r.close / r.prev_close).ln();
            self.series.entry(r.symbol.clone()).or_default().push(Point(
                idx,
                r.close as f32,
                ret as f32,
                (r.close * r.volume) as f32,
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
        let series = &self.series;
        self.names.retain(|s, _| series.contains_key(s));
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
                screen(sym, &returns, &values, p.last().map_or(0.0, |x| x.1 as f64))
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
        .filter(|d| d.weekday().num_days_from_monday() < 5 && !have.contains(d))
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
    if let Some(dir) = &state.data_dir
        && let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT))
        && let Ok(store) = serde_json::from_slice::<Store>(&bytes)
    {
        let screened = store.screen();
        *state.exchange.write().expect("exchange lock") = (store, screened);
    }
}

pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        let http = gm_integrations::bhavcopy::client();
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
            tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        }
    });
}

fn refresh(state: &AppState) {
    let mut guard = state.exchange.write().expect("exchange lock");
    guard.0.tidy();
    guard.1 = guard.0.screen();
    save(state, &guard.0);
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
    /// Part of a symbol.
    q: Option<String>,
    limit: Option<usize>,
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
        let fits = |s: &Screened| match view {
            "avoid" => s.verdict == Verdict::Avoid,
            "all" => true,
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
        let items: Vec<&Screened> = b
            .items
            .iter()
            .filter(|s| fits(s) && matches(s))
            .take(q.limit.unwrap_or(200).min(2000))
            .collect();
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
                format!("{name}: the {index} members are being fetched (one a second); this list fills in within the hour.")
            } else {
                format!("{name}: the {} members of the {index}, screened on five years of Yahoo daily prices{}. Index members are large and traded every day; traded value is shown in rupees at today's rate. Membership from Wikipedia, {}.",
                    crate::boards::members(file).len(),
                    if b.failed.is_empty() { String::new() } else { format!(" ({} not answered by Yahoo this time)", b.failed.len()) },
                    crate::boards::source(file).rsplit_once('(').map_or("", |(_, d)| d.trim_end_matches(')')))
            },
            "source": "Yahoo Finance daily bars; members from Wikipedia",
            "names": names,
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
            "names": names_of(&store.names, &m),
            "items": m,
        }));
    }
    let items: Vec<&Screened> = screened
        .iter()
        .filter(|s| match view {
            "avoid" => s.verdict == Verdict::Avoid,
            "all" => true,
            _ => s.verdict == Verdict::Consider,
        })
        .filter(|s| match kind {
            "etf" => s.etf,
            "stock" => !s.etf,
            _ => true,
        })
        .filter(|s| {
            needle
                .as_ref()
                .is_none_or(|n| s.symbol.contains(n.as_str()))
        })
        .take(q.limit.unwrap_or(200).min(2000))
        .collect();
    let consider = screened
        .iter()
        .filter(|s| s.verdict == Verdict::Consider)
        .count();
    Json(serde_json::json!({
        "as_of": store.days.iter().max(),
        "days_of_history": store.days.len(),
        "n_listings": screened.len(),
        "n_consider": consider,
        "n_avoid": screened.len() - consider,
        "source": "NSE bhavcopy (nsearchives)",
        "market": market,
        "markets": list,
        "suffix": suffix,
        "currency": "INR",
        "note": market_note,
        "names": names_of(&store.names, &items),
        "items": items,
    }))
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
        let screened = s.screen();
        assert_eq!(screened.len(), 1);
        assert_eq!(screened[0].symbol, "AAA");
    }
}
