//! The daily list: every instrument in the universe (NIFTY 50, gold, silver, the rupee, US and
//! AI names, and the user's watchlist) with its call, its chances and the evidence for both.
//! Research signals for a private beta, not registered advice (owner decision, 27 Nov 2026).
//! Each entry is computed like `/analyze` (10 years, no benchmark) and cached for 30 minutes;
//! a background pass keeps the universe warm. Company news comes from the desk's feeds, so the
//! list makes no per-company news searches.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Query, State},
};
use futures_util::StreamExt;
use gm_domain::analysis::{
    AnalysisInput, DEFAULT_HORIZONS, analyze,
    news_reader::NewsVote,
    signals::{
        NewsInput, RulePrior, advise_with_news, apply_priors, average_correlation, panel_priors,
    },
};
use gm_integrations::universe::{NIFTY50, OTHER_ASSETS, companies_named};
use serde::Deserialize;

use super::{
    ApiError, AppState, is_single_stock, read_stories, trading_signals, validate_symbol, vote_on,
};

pub const TTL: Duration = Duration::from_secs(30 * 60);
/// Instruments computed at once: the maths is CPU-bound and Yahoo dislikes bursts.
const PARALLEL: usize = 4;
/// The list's heavy maths runs one item at a time; fetching still overlaps (`PARALLEL`).
static BACKGROUND_CPU: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
const MAX_EXTRA: usize = 20;
const PATHS: usize = 1_000;

/// Per symbol: when it was computed (wall clock, so it survives a restart via `today.json`).
pub type Cache = Arc<Mutex<HashMap<String, (std::time::SystemTime, serde_json::Value)>>>;
/// A request is answered from an entry up to this old; the warmer keeps them within `TTL`.
pub const STALE_OK: Duration = Duration::from_secs(24 * 3600);
const SNAPSHOT: &str = "today.json";
pub type Priors = Arc<Mutex<Option<(Instant, Arc<Vec<((String, usize), RulePrior)>>)>>>;

/// Panel priors are rebuilt this often: the daily bars change once a day.
const PRIORS_TTL: Duration = Duration::from_secs(12 * 3600);

/// Grade a NIFTY 50 stock's rules against the panel (empirical Bayes); others keep the strict
/// test, having no panel to be judged with.
pub fn grade(state: &AppState, symbol: &str, signals: &mut gm_domain::analysis::signals::Signals) {
    if !NIFTY50.iter().any(|(s, _)| *s == symbol) {
        return;
    }
    let priors = state
        .rule_priors
        .lock()
        .expect("priors lock")
        .as_ref()
        .map(|(_, p)| Arc::clone(p));
    if let Some(priors) = priors {
        apply_priors(signals, &priors);
    }
}

/// Rebuild the NIFTY 50 rule priors when they are missing or a day old.
async fn refresh_priors(state: &AppState) {
    let fresh = state
        .rule_priors
        .lock()
        .expect("priors lock")
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < PRIORS_TTL);
    if fresh {
        return;
    }
    let symbols: Vec<String> = NIFTY50.iter().map(|(s, _)| s.to_string()).collect();
    let charts: Vec<_> = futures_util::stream::iter(symbols)
        // Yahoo, or NSE's own files for an Indian listing when Yahoo fails (0.28).
        .map(|symbol| async move {
            crate::chart_or_nse(state, &symbol, "10y")
                .await
                .ok()
                .map(|(c, _)| c)
        })
        .buffer_unordered(PARALLEL)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    // Average correlation of the stocks' daily returns over the last 500 days they all traded.
    let common: std::collections::BTreeSet<chrono::NaiveDate> = charts
        .iter()
        .map(|c| {
            c.bars
                .iter()
                .rev()
                .take(500)
                .map(|b| b.date)
                .collect::<std::collections::BTreeSet<_>>()
        })
        .reduce(|a, b| a.intersection(&b).copied().collect())
        .unwrap_or_default();
    let series: Vec<Vec<f64>> = charts
        .iter()
        .map(|c| {
            let closes: Vec<f64> = c
                .bars
                .iter()
                .filter(|b| common.contains(&b.date))
                .map(|b| b.adjusted_close())
                .collect();
            closes.windows(2).map(|w| (w[1] / w[0]).ln()).collect()
        })
        .collect();
    let rho = average_correlation(&series);
    let panel: Vec<_> = futures_util::stream::iter(charts)
        .map(|chart| async move {
            tokio::task::spawn_blocking(move || trading_signals(&chart))
                .await
                .ok()
                .flatten()
        })
        .buffer_unordered(PARALLEL)
        .filter_map(|x| async move { x.map(|(s, _)| s) })
        .collect()
        .await;
    let priors = panel_priors(&panel.iter().collect::<Vec<_>>(), rho);
    tracing::info!(
        stocks = panel.len(),
        rho,
        rules = priors.len(),
        "trading-rule panel priors rebuilt"
    );
    *state.rule_priors.lock().expect("priors lock") = Some((Instant::now(), Arc::new(priors)));
}

#[derive(Debug, Deserialize)]
pub struct TodayQuery {
    /// Comma-separated watchlist symbols to include besides the universe.
    extra: Option<String>,
}

pub(crate) fn universe() -> Vec<(String, String)> {
    NIFTY50
        .iter()
        .map(|(s, _)| (s.to_string(), "NIFTY 50".to_string()))
        .chain(
            OTHER_ASSETS
                .iter()
                .map(|(s, g)| (s.to_string(), g.to_string())),
        )
        .collect()
}

/// Per NIFTY 50 company: its news vote, the headlines behind it, and the strongest story.
pub(crate) type CompanyNews =
    HashMap<String, (NewsVote, Vec<String>, Option<gm_integrations::news::Story>)>;

/// Today's news vote per NIFTY 50 company, from the desk's headlines that name it.
pub(crate) async fn company_news(state: &AppState) -> CompanyNews {
    let (_, stories, _) = crate::desk_snapshot(state).await;
    let mut by_symbol: HashMap<String, Vec<gm_integrations::news::Story>> = HashMap::new();
    for story in stories {
        for symbol in companies_named(&story.title) {
            by_symbol
                .entry(symbol.to_string())
                .or_default()
                .push(story.clone());
        }
    }
    let mut out = HashMap::new();
    for (symbol, stories) in by_symbol {
        // read_stories never waits on the model, so this loop stays fast.
        let readings = read_stories(state, &stories).await;
        let (vote, headlines) = vote_on(state, &stories, &readings);
        let story = vote.drivers.first().and_then(|&i| stories.get(i)).cloned();
        out.insert(symbol, (vote, headlines, story));
    }
    out
}

async fn entry(
    state: &AppState,
    symbol: &str,
    group: &str,
    news: &CompanyNews,
) -> Result<serde_json::Value, String> {
    let chart = state
        .yahoo
        .chart(symbol, "10y")
        .await
        .map_err(|e| e.to_string())?;
    let meta = chart.meta.clone();
    let prices: Vec<_> = chart
        .bars
        .iter()
        .map(|b| (b.date, b.adjusted_close()))
        .collect();
    let sym = meta.symbol.clone();
    // A single stock's long-run growth is its home index's (see long_run.rs).
    let index = match is_single_stock(meta.instrument_type.as_deref(), meta.name.as_deref())
        .then(|| {
            gm_integrations::markets::default_benchmark(
                &meta.symbol,
                meta.instrument_type.as_deref(),
                meta.currency.as_deref(),
            )
        })
        .flatten()
    {
        Some((bench, _)) => state.yahoo.chart(bench, "10y").await.ok().map(|c| {
            let closes: Vec<_> = c
                .bars
                .iter()
                .map(|b| (b.date, b.adjusted_close()))
                .collect();
            (bench.to_string(), closes)
        }),
        None => None,
    };
    // One background analysis at a time, so the list's refresh leaves the other cores to
    // people's requests (#239: 7.8 s warm analyses in market hours while it ran four at once).
    let _cpu = BACKGROUND_CPU.acquire().await.ok();
    let report = tokio::task::spawn_blocking(move || {
        analyze(&AnalysisInput {
            symbol: &sym,
            prices: &prices,
            benchmark: None,
            horizons: &DEFAULT_HORIZONS,
            n_paths: PATHS,
            seed: 42,
            long_run_drift_from: index.as_ref().map(|(s, p)| (s.as_str(), p.as_slice())),
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    let long = Arc::clone(&chart);
    let mut signals = tokio::task::spawn_blocking(move || trading_signals(&long))
        .await
        .ok()
        .flatten();
    if let Some((s, _)) = signals.as_mut() {
        grade(state, &meta.symbol, s);
    }
    let single = is_single_stock(meta.instrument_type.as_deref(), meta.name.as_deref());
    let vote = single.then(|| news.get(&meta.symbol)).flatten();
    let advice = signals.as_ref().map(|(signals, every_day)| {
        let input = vote.map(|(vote, headlines, _)| NewsInput { vote, headlines });
        advise_with_news(signals, *every_day, input.as_ref())
    });
    let news_move = crate::news_move::for_share(
        &*crate::news_move::context(state).await,
        &meta.symbol,
        meta.name.as_deref().unwrap_or(&meta.symbol),
        &chart
            .bars
            .iter()
            .map(|b| (b.date, b.adjusted_close()))
            .collect::<Vec<_>>(),
        vote.map(|(v, _, story)| (v, story.as_ref())),
    );
    let lean = crate::lean::view(
        &meta.symbol,
        &chart.bars,
        single,
        Some(&news_move),
        advice.as_ref(),
    );
    crate::news_move::remember(state, &meta.symbol, &lean, news_move.stance);
    let lead = report
        .projections
        .iter()
        .find(|p| p.model == report.lead_model)
        .or(report.projections.first());
    let horizon = |h: usize| lead.and_then(|p| p.horizons.iter().find(|x| x.horizon_days == h));
    let check = report
        .validation
        .as_ref()
        .and_then(|v| v.chance_of_gain.iter().find(|c| c.horizon_days == 63));
    let closes: Vec<f64> = chart.bars.iter().map(|b| b.adjusted_close()).collect();
    let back = |n: usize| {
        let last = *closes.last()?;
        let then = *closes.get(closes.len().checked_sub(n + 1)?)?;
        Some(last / then - 1.0)
    };
    let year = (report.periods_per_year.round() as usize).max(1);
    // 3 and 5 years only, rounded: enough for the page to compare with any deposit rate.
    let round = |v: &[f64]| {
        v.iter()
            .map(|x| (x * 1e4).round() / 1e4)
            .collect::<Vec<_>>()
    };
    let long_run: Vec<_> = report
        .long_run
        .iter()
        .flatten()
        .filter(|l| l.years >= 3)
        .map(|l| {
            serde_json::json!({
                "years": l.years,
                "resampled": round(&l.resampled),
                "historical": round(&l.historical),
                "n_windows": l.n_windows,
                "n_independent": l.n_independent,
                "worst": l.worst,
                "block_length": l.block_length,
                "drift_annual": l.drift_annual,
                "drift_se_annual": l.drift_se_annual,
                "drift_from": l.drift_from,
            })
        })
        .collect();
    // Today's swings against the usual ones: the measure the track record replays.
    let vol_ratio = (report.distribution.vol_annual > 0.0)
        .then(|| report.volatility.ewma_annual / report.distribution.vol_annual);
    let es95 = report
        .risk
        .var_es
        .iter()
        .find(|v| v.method == "historical" && (v.confidence - 0.95).abs() < 1e-9)
        .map(|v| v.es);
    let plain = gm_domain::analysis::plain::plain(
        &report,
        advice.as_ref(),
        gm_domain::analysis::DEPOSIT_RATE,
        crate::plain_kind(meta.instrument_type.as_deref(), meta.name.as_deref()),
    );
    Ok(serde_json::json!({
        "symbol": meta.symbol,
        "name": meta.name,
        "group": group,
        "action": plain.action,
        "headline": plain.headline,
        "answers": plain.answers,
        "currency": meta.currency,
        "instrument_type": meta.instrument_type,
        "last_price": meta.last_price.unwrap_or(report.last_price),
        "change_pct": meta.change_pct,
        "last_date": report.last_date,
        "return_1y": back(year),
        "vol_annual": report.distribution.vol_annual,
        // A usual open-to-close move, for today's likely close and its chance of closing up,
        // worked out live by the app on every tick (0.26).
        "sigma_oc": gm_domain::analysis::close_range::open_to_close_vol(
            &chart.bars.iter().map(|b| (b.open, b.close)).collect::<Vec<_>>()
        ),
        "lead_model": report.lead_model,
        "prob_gain_1m": horizon(21).map(|h| h.prob_gain),
        "prob_gain_3m": horizon(63).map(|h| h.prob_gain),
        "prob_loss_10pct_3m": horizon(63).map(|h| h.prob_loss_over_10pct),
        "range_3m": horizon(63).map(|h| [h.return_quantiles[0], h.return_quantiles[4]]),
        "chance_check_3m": check,
        "long_run": long_run,
        "single_stock": single,
        "vol_ratio": vol_ratio,
        "es95": es95,
        "lean": lean,
        "news_move": news_move,
        "spark": crate::lean::spark(&chart.bars),
        "advice": advice,
        "news_vote": vote.map(|(v, _, _)| v),
    }))
}

fn age(at: std::time::SystemTime) -> Duration {
    at.elapsed().unwrap_or(Duration::MAX)
}

/// Cached entry if younger than `max_age`, or a fresh one (errors are returned as an entry with
/// `error`, not cached).
async fn cached_entry(
    state: &AppState,
    symbol: &str,
    group: &str,
    news: &CompanyNews,
    max_age: Duration,
) -> serde_json::Value {
    if let Some((at, value)) = state.today.lock().expect("today lock").get(symbol)
        && age(*at) < max_age
    {
        return value.clone();
    }
    match entry(state, symbol, group, news).await {
        Ok(mut value) => {
            // Each answer carries when it was worked out, so a kept one can say so (#241).
            value["analysed_at"] = serde_json::json!(chrono::Utc::now());
            state.today.lock().expect("today lock").insert(
                symbol.to_string(),
                (std::time::SystemTime::now(), value.clone()),
            );
            value
        }
        // A failed refresh keeps the last answer, which carries its own `as_of` (#241).
        Err(error) => state
            .today
            .lock()
            .expect("today lock")
            .get(symbol)
            .map_or_else(
                || serde_json::json!({ "symbol": symbol, "group": group, "error": error }),
                |(_, old)| {
                    tracing::warn!(symbol, %error, "today refresh failed; keeping the last answer");
                    old.clone()
                },
            ),
    }
}

/// Drops answers for instruments no longer on the list: nothing refreshes them, so they only
/// made the health page report a days-old "oldest analysis" (#241).
fn prune(
    cache: &mut HashMap<String, (std::time::SystemTime, serde_json::Value)>,
    list: &[(String, String)],
) {
    let keep: std::collections::HashSet<&str> = list.iter().map(|(s, _)| s.as_str()).collect();
    cache.retain(|s, (at, _)| keep.contains(s.as_str()) || age(*at) < TTL);
}

/// Entries for `list`, recomputing those older than `max_age`. When none needs recomputing the
/// answer comes straight from the cache, without fetching news or priors.
pub(crate) async fn scan(
    state: &AppState,
    list: Vec<(String, String)>,
    max_age: Duration,
) -> Vec<serde_json::Value> {
    let all_fresh = {
        let cache = state.today.lock().expect("today lock");
        list.iter()
            .all(|(s, _)| cache.get(s).is_some_and(|(at, _)| age(*at) < max_age))
    };
    if all_fresh {
        let cache = state.today.lock().expect("today lock");
        return list.iter().map(|(s, _)| cache[s].1.clone()).collect();
    }
    refresh_priors(state).await;
    let news = company_news(state).await;
    let news = &news;
    futures_util::stream::iter(list)
        .map(|(symbol, group)| async move {
            cached_entry(state, &symbol, &group, news, max_age).await
        })
        .buffered(PARALLEL)
        .collect()
        .await
}

/// Writes the cache to the data volume, so a restart answers at once instead of rescanning.
fn save_snapshot(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let snapshot: HashMap<String, (u64, serde_json::Value)> = state
        .today
        .lock()
        .expect("today lock")
        .iter()
        .map(|(s, (at, v))| {
            let secs = at
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            (s.clone(), (secs, v.clone()))
        })
        .collect();
    if let Err(error) = crate::write_atomic(
        &dir.join(SNAPSHOT),
        &serde_json::to_vec(&snapshot).unwrap_or_default(),
    ) {
        tracing::warn!(%error, "today snapshot not saved");
    }
}

/// Loads the last snapshot (entries keep their real age, so stale ones are refreshed first).
pub fn load_snapshot(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT)) else {
        return;
    };
    let Ok(snapshot) = serde_json::from_slice::<HashMap<String, (u64, serde_json::Value)>>(&bytes)
    else {
        return;
    };
    let mut cache = state.today.lock().expect("today lock");
    for (symbol, (secs, value)) in snapshot {
        cache.insert(
            symbol,
            (std::time::UNIX_EPOCH + Duration::from_secs(secs), value),
        );
    }
}

/// Keeps the universe warm: one pass at start-up, then one per cache period.
pub fn spawn_warmer(state: AppState) {
    tokio::spawn(async move {
        let mut brief_started = false;
        loop {
            let started = Instant::now();
            let list = universe();
            let items = scan(&state, list.clone(), TTL).await;
            prune(&mut state.today.lock().expect("today lock"), &list);
            save_snapshot(&state);
            let failed = items.iter().filter(|i| i.get("error").is_some()).count();
            tracing::info!(
                n = items.len(),
                failed,
                secs = started.elapsed().as_secs(),
                "today list refreshed"
            );
            // The brief is built from this scan: start its own loop once the list is warm.
            if !brief_started {
                brief_started = true;
                crate::brief::spawn(state.clone());
            }
            tokio::time::sleep(TTL.saturating_sub(Duration::from_secs(60))).await;
        }
    });
}

pub async fn today(
    State(state): State<AppState>,
    Query(query): Query<TodayQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut list = universe();
    let extra = query
        .extra
        .as_deref()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.trim().is_empty())
        .map(validate_symbol)
        .collect::<Result<Vec<_>, _>>()
        .map_err(ApiError::provider)?;
    if extra.len() > MAX_EXTRA {
        return Err(ApiError::bad_request(format!(
            "extra lists at most {MAX_EXTRA} symbols"
        )));
    }
    for symbol in extra {
        if list.iter().all(|(s, _)| *s != symbol) {
            list.push((symbol, "Your watchlist".to_string()));
        }
    }
    let items = scan(&state, list, STALE_OK).await;
    Ok(Json(serde_json::json!({
        "as_of": chrono::Utc::now(),
        "items": items,
        "lean_record": crate::lean_record::score(&state),
        "notice": "Research signals from past data, for a private beta. Not SEBI-registered investment advice: the app advises, you decide.",
    })))
}

#[cfg(test)]
mod prune_tests {
    use super::*;

    #[test]
    fn answers_for_instruments_off_the_list_are_dropped_once_old() {
        let now = std::time::SystemTime::now();
        let old = now - Duration::from_secs(8 * 86_400);
        let mut cache = HashMap::from([
            ("^NSEI".to_string(), (old, serde_json::json!({}))),
            ("GONE.NS".to_string(), (old, serde_json::json!({}))),
            ("JUST.NS".to_string(), (now, serde_json::json!({}))),
        ]);
        prune(&mut cache, &[("^NSEI".to_string(), "India".to_string())]);
        let mut kept: Vec<_> = cache.keys().cloned().collect();
        kept.sort();
        // On the list: kept however old (a failed refresh keeps its dated answer).
        // Off the list: kept only while fresh (someone just asked for it).
        assert_eq!(kept, ["JUST.NS", "^NSEI"]);
    }
}
