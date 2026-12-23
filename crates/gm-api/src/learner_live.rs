//! The self-learner's shadow run (CHART-TO-QUANT §27, Experimental): §26-E's model on the same
//! 100 NSE shares at the same half-hour marks, live. Never a call: it failed §26-E and §27.
//!
//! - **Same model, rebuilt from data:** at each mark, every share's learner is replayed through
//!   the replay engine over its warm-up (the last 60 sessions of Upstox minutes) and today's
//!   Yahoo minutes. So the live model is exactly the tested one, and no model state needs
//!   saving: the record holds the predictions.
//! - **The record:** every prediction scored 30 minutes later goes to `learner.jsonl` on the data
//!   volume; the live scorecard and the drift alarm are rebuilt from it.
//! - **The remedy (§27):** stale or gappy bars skip the share at that mark; a blown-up model resets
//!   (`Rls::guard`, counted); the CUSUM or the hit-rate rule pauses it (it keeps predicting and
//!   being scored, but nothing is shown); `GM_LEARNER_OFF=1` turns it off.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, RwLock};

use axum::{Json, extract::State};
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use gm_domain::analysis::learner::{
    IST, Learner, MARKS, SQUARE_OFF_BAR, Scored, Watch, day_of, minute_of,
};
use gm_domain::analysis::replay::{self, Candle};
use gm_domain::analysis::scorecard::{self, Row};
use gm_integrations::yahoo::IntradayPoint;
use serde_json::{Value, json};

use crate::AppState;

pub(crate) type Shared = Arc<RwLock<Live>>;

#[derive(Default, Clone)]
pub(crate) struct Live {
    pub at: Option<DateTime<Utc>>,
    /// The latest mark's predictions, one per share.
    pub today: Vec<Value>,
    /// Shares skipped at the latest mark, with why.
    pub skipped: Vec<Value>,
    pub resets: usize,
    /// The last mark run (IST day, minute), so each runs once.
    pub done: Option<(i64, u32)>,
    /// Warm-up minutes per share for an IST day, and where they came from.
    pub warm: HashMap<String, Arc<Vec<Candle>>>,
    pub warm_volume: HashMap<String, Arc<Vec<f64>>>,
    pub warm_day: Option<i64>,
    pub warm_note: String,
    /// (symbol, prediction time) already in the record.
    pub recorded: HashSet<(String, i64)>,
}

const RECORD: &str = "learner.jsonl";
/// The study (`bin/s26 learner`): the backtest scorecard, heat maps and the drift constants.
const STUDY: &str = include_str!("learner.json");
/// λ as §26-E chose it on 2022 and §27 froze it.
const LAMBDA: f64 = 0.995;
/// Sessions of Upstox minutes the model is warmed on (§27).
const WARM_SESSIONS: usize = 60;
/// A share's latest minute older than this at a mark is stale (§27).
const STALE_SECS: i64 = 300;
/// Fewer than this share of the session's minutes so far is a gappy feed (§27's "a gap").
const MIN_COVERAGE: f64 = 0.9;
const EVERY: std::time::Duration = std::time::Duration::from_secs(60);

pub const WARNING: &str = "Not a proven edge. This self-learner failed its tests: on 956,003 predictions over 2023–26 it called the next 30 minutes right 50.4% of the time, less than always guessing \"not up\" (53.2%), and its trades lost 0.115% each after costs. It runs here only so its live record can be checked. The app never trades on it.";

fn study() -> &'static Value {
    static S: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    S.get_or_init(|| serde_json::from_str(STUDY).unwrap_or_default())
}

/// The 100 shares it was tested on, as NSE symbols.
pub(crate) fn shares() -> Vec<String> {
    let mut v: Vec<String> = study()["heat_share_year"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["row"].as_str().map(String::from))
        .collect();
    v.sort();
    v.dedup();
    v
}

fn off() -> bool {
    std::env::var("GM_LEARNER_OFF").is_ok_and(|v| v.trim() == "1")
}

fn hhmm(m: u32) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// The recorded predictions, oldest first.
fn recorded_rows(state: &AppState) -> Vec<Value> {
    let Some(dir) = &state.data_dir else {
        return Vec::new();
    };
    let mut v: Vec<Value> = std::fs::read_to_string(dir.join(RECORD))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    v.sort_by_key(|r| r["t"].as_i64().unwrap_or(0));
    v
}

fn year_of(t: i64) -> i32 {
    chrono::FixedOffset::east_opt(IST as i32)
        .and_then(|tz| tz.timestamp_opt(t, 0).single())
        .map_or(0, |d| d.year())
}

/// The live scorecard and the drift alarm, rebuilt from the record.
pub(crate) fn live_record(state: &AppState) -> (Vec<Row>, Watch) {
    let drift = &study()["drift"];
    let mut watch = Watch::new(
        drift["k"].as_f64().unwrap_or(0.0),
        drift["h"].as_f64().unwrap_or(f64::INFINITY),
    );
    let base = study()["pooled"]["up"]["rate"].as_f64().unwrap_or(0.5);
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let names = shares();
    let clip = |p: f64| p.clamp(scorecard::LOG_LOSS_EPS, 1.0 - scorecard::LOG_LOSS_EPS);
    let ll = |p: f64, up: bool| {
        -(if up {
            clip(p).ln()
        } else {
            (1.0 - clip(p)).ln()
        })
    };
    let mut rows = Vec::new();
    let mut last_day = None;
    for r in recorded_rows(state) {
        let (Some(t), Some(pred), Some(ret)) =
            (r["t"].as_i64(), r["pred"].as_f64(), r["ret"].as_f64())
        else {
            continue;
        };
        let day = day_of(t);
        // At each new session, the hit-rate rule on the sessions before it.
        if last_day.is_some_and(|d| d != day)
            && let Some(c) = scorecard::card(&rows, 27)
        {
            watch.judge(day, c.hit.high, c.majority);
        }
        last_day = Some(day);
        let row = Row {
            day,
            year: year_of(t),
            mark: r["mark"].as_u64().unwrap_or(0) as u32,
            share: names
                .iter()
                .position(|n| Some(n.as_str()) == r["symbol"].as_str())
                .unwrap_or(0),
            pred,
            p_up: r["p_up"].as_f64(),
            ret,
            cost,
        };
        if let Some(p) = row.p_up {
            watch.add(day, ll(p, row.up()) - ll(base, row.up()));
        }
        rows.push(row);
    }
    (rows, watch)
}

/// The warm-up: the last `WARM_SESSIONS` sessions before `today`, regular-session minutes only.
fn warm_candles(
    mut minutes: Vec<gm_integrations::upstox::Minute>,
    today: i64,
) -> (Vec<Candle>, Vec<f64>) {
    minutes.retain(|m| {
        day_of(m.t) < today
            && (555..930).contains(&minute_of(m.t))
            && m.close > 0.0
            && m.high >= m.low
    });
    minutes.sort_by_key(|m| m.t);
    minutes.dedup_by_key(|m| m.t);
    let mut days: Vec<i64> = minutes.iter().map(|m| day_of(m.t)).collect();
    days.dedup();
    let from = days
        .iter()
        .rev()
        .nth(WARM_SESSIONS - 1)
        .copied()
        .unwrap_or(i64::MIN);
    minutes
        .iter()
        .filter(|m| day_of(m.t) >= from)
        .map(|m| {
            (
                Candle {
                    t: m.t,
                    end: m.t + 60,
                    open: m.open,
                    high: m.high,
                    low: m.low,
                    close: m.close,
                },
                m.volume,
            )
        })
        .unzip()
}

/// Warm-up minutes per share from Upstox (the last `WARM_SESSIONS` sessions before today).
async fn warm(state: &AppState, today: i64) {
    let names = shares();
    let Some(up) = gm_integrations::upstox::Upstox::from_env() else {
        let mut live = state.learner.write().expect("learner lock");
        live.warm_day = Some(today);
        live.warm_note = "No Upstox token: the model starts cold each day.".into();
        return;
    };
    let keys = match instrument_keys().await {
        Ok(k) => k,
        Err(e) => {
            state.learner.write().expect("learner lock").warm_note =
                format!("Upstox's instrument list didn't load ({e}); starting cold.");
            return;
        }
    };
    let to = NaiveDate::from_num_days_from_ce_opt((today + 719_163 - 1) as i32).unwrap_or_default();
    let mut got = 0;
    for name in &names {
        let Some(key) = keys.get(name) else { continue };
        let mut minutes = Vec::new();
        // Three months back in month-long calls (Upstox's limit for 1-minute bars).
        for k in (0..3).rev() {
            let end = to - chrono::Days::new(31 * k);
            let start = end - chrono::Days::new(30);
            if let Ok(m) = up.minutes(key, 1, start, end).await {
                minutes.extend(m);
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        }
        let (c, v) = warm_candles(minutes, today);
        if !c.is_empty() {
            got += 1;
        }
        let mut live = state.learner.write().expect("learner lock");
        live.warm.insert(name.clone(), Arc::new(c));
        live.warm_volume.insert(name.clone(), Arc::new(v));
    }
    let mut live = state.learner.write().expect("learner lock");
    live.warm_day = Some(today);
    live.warm_note = format!(
        "Warmed on up to {WARM_SESSIONS} sessions of Upstox minutes for {got} of {} shares.",
        names.len()
    );
}

pub(crate) async fn instrument_keys() -> anyhow::Result<HashMap<String, String>> {
    // The CDN answers a client without a user agent with an HTML error page.
    let bytes = reqwest::Client::new()
        .get(gm_integrations::upstox::INSTRUMENTS)
        .header("user-agent", "Mozilla/5.0")
        .send()
        .await?
        .bytes()
        .await?;
    Ok(gm_integrations::upstox::instrument_keys_gz(&bytes)?)
}

/// What one share's learner gives at a mark: today's scored predictions, the prediction just
/// made (time, mark, prediction, P(up)), and how often its guard reset it.
type MarkOut = (Vec<Scored>, Option<(i64, u32, f64, Option<f64>)>, usize);

/// One share at a mark, from its warm-up and today's minutes (pure: `now` is passed in). Stale or
/// gappy minutes skip it, with why (§27's first guard).
fn mark_share(
    warm_c: &[Candle],
    warm_v: &[f64],
    points: &[IntradayPoint],
    now: i64,
) -> Result<MarkOut, String> {
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    // As `bin/s26 learner` ran it.
    let level = replay::Level {
        risk_share: 0.005,
        day_loss: 1.0,
        leverage: 1.0,
    };
    let today = day_of(now);
    let session_start = today * 86_400 - IST + 555 * 60;
    // Finished minutes of today's session only.
    let pts: Vec<_> = points
        .iter()
        .filter(|p| day_of(p.t) == today && p.t + 60 <= now && (555..930).contains(&minute_of(p.t)))
        .filter(|p| p.close > 0.0 && p.high >= p.low)
        .collect();
    let expected = ((now - session_start) / 60).clamp(1, 375) as f64;
    let last = pts.last().ok_or("no minutes today")?;
    if now - (last.t + 60) > STALE_SECS {
        return Err(format!(
            "its latest minute is {} minutes old",
            (now - last.t - 60) / 60
        ));
    }
    if (pts.len() as f64) < MIN_COVERAGE * expected {
        return Err(format!(
            "only {} of {} minutes so far",
            pts.len(),
            expected as usize
        ));
    }
    let mut c: Vec<Candle> = warm_c.to_vec();
    let mut v: Vec<f64> = warm_v.to_vec();
    for p in &pts {
        c.push(Candle {
            t: p.t,
            end: p.t + 60,
            open: p.open,
            high: p.high,
            low: p.low,
            close: p.close,
        });
        v.push(p.volume as f64);
    }
    // A copy of the last minute after it, so the engine asks for the decision at the mark's own
    // bar (it never asks at the final bar).
    if let Some(l) = c.last().copied() {
        c.push(Candle {
            t: l.t + 60,
            end: l.end + 60,
            ..l
        });
        v.push(*v.last().unwrap_or(&0.0));
    }
    let mut l = Learner::new(&v, LAMBDA, cost);
    replay::run(&c, &mut l, cost, level);
    let scored = l
        .scored
        .iter()
        .filter(|s| day_of(s.t) == today)
        .copied()
        .collect();
    let pending = l.pending().filter(|p| day_of(p.0) == today);
    Ok((scored, pending, l.resets))
}

/// One mark: every share's learner replayed to now; new scored predictions recorded.
async fn run_mark(state: &AppState, now: i64, mark: u32) {
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let (mut predictions, mut skipped, mut lines, mut resets) =
        (Vec::new(), Vec::new(), String::new(), 0);
    for name in shares() {
        let sym = format!("{name}.NS");
        let (warm_c, warm_v) = {
            let live = state.learner.read().expect("learner lock");
            (
                live.warm.get(&name).cloned().unwrap_or_default(),
                live.warm_volume.get(&name).cloned().unwrap_or_default(),
            )
        };
        let got = match state.yahoo.intraday(&sym, "1d").await {
            Ok(d) => mark_share(&warm_c, &warm_v, &d.points, now),
            Err(e) => Err(format!("no minutes from Yahoo: {e}")),
        };
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let (scored, pending, r) = match got {
            Ok(x) => x,
            Err(why) => {
                skipped.push(json!({"symbol": sym, "why": why}));
                continue;
            }
        };
        resets += r;
        for s in scored {
            lines += &format!(
                "{}\n",
                json!({"symbol": name, "t": s.t, "mark": s.mark, "pred": s.pred, "p_up": s.p_up, "ret": s.ret, "traded": s.traded})
            );
        }
        if let Some((_, m, pred, p_up)) = pending {
            let call = if pred.abs() <= cost {
                "no trade"
            } else if pred > 0.0 {
                "up"
            } else {
                "down"
            };
            predictions.push(json!({"symbol": sym, "mark": hhmm(m), "until": hhmm(m + 30), "pred": pred, "p_up": p_up, "call": call}));
        }
    }
    let today = day_of(now);
    let mut live = state.learner.write().expect("learner lock");
    if let Some(dir) = &state.data_dir {
        let fresh: String = lines
            .lines()
            .filter(|l| {
                let v: Value = serde_json::from_str(l).unwrap_or_default();
                let key = (
                    v["symbol"].as_str().unwrap_or("").to_string(),
                    v["t"].as_i64().unwrap_or(0),
                );
                live.recorded.insert(key)
            })
            .map(|l| format!("{l}\n"))
            .collect();
        if !fresh.is_empty() {
            use std::io::Write as _;
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(RECORD))
            {
                let _ = f.write_all(fresh.as_bytes());
            }
        }
    }
    live.at = Some(Utc::now());
    live.today = predictions;
    live.skipped = skipped;
    live.resets += resets;
    live.done = Some((today, mark));
}

pub(crate) fn spawn(state: AppState) {
    if off() {
        return;
    }
    for r in recorded_rows(&state) {
        if let (Some(s), Some(t)) = (r["symbol"].as_str(), r["t"].as_i64()) {
            state
                .learner
                .write()
                .expect("learner lock")
                .recorded
                .insert((s.to_string(), t));
        }
    }
    tokio::spawn(async move {
        loop {
            let now = Utc::now().timestamp();
            let (today, minute) = (day_of(now), minute_of(now));
            // Warm once a day before the first mark; marks run at 09:45 … 14:45 and 15:15.
            let warm_day = state.learner.read().expect("learner lock").warm_day;
            if warm_day != Some(today) && (540..585).contains(&minute) {
                warm(&state, today).await;
            }
            let due = MARKS
                .iter()
                .chain(std::iter::once(&(SQUARE_OFF_BAR + 1)))
                .copied()
                .filter(|m| *m <= minute && minute < m + 10)
                .max();
            let done = state.learner.read().expect("learner lock").done;
            if let Some(m) = due
                && done != Some((today, m))
                && open_today(&state).await
            {
                if warm_day != Some(today) {
                    warm(&state, today).await;
                }
                run_mark(&state, now, m).await;
            }
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// NSE is trading today: Yahoo's own session for RELIANCE (holidays show yesterday's session).
pub(crate) async fn open_today(state: &AppState) -> bool {
    let now = Utc::now().timestamp();
    state
        .yahoo
        .intraday("RELIANCE.NS", "1d")
        .await
        .ok()
        .and_then(|d| d.session_start)
        .is_some_and(|s| day_of(s) == day_of(now))
}

/// `GET /api/v1/learner`: the shadow run, its live scorecard and the study.
pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let live = state.learner.read().expect("learner lock").clone();
    let (rows, watch) = live_record(&state);
    let sessions = watch.sessions();
    let card = scorecard::card(&rows, 27);
    let status = if off() {
        "off"
    } else if watch.paused() {
        "paused"
    } else if live.at.is_none() {
        "waiting"
    } else {
        "live"
    };
    let s = study();
    let names = shares();
    let since = watch.paused_since.map(|d| {
        NaiveDate::from_num_days_from_ce_opt((d + 719_163) as i32)
            .map_or(String::new(), |d| d.to_string())
    });
    Json(json!({
        "model": "§26-E: recursive least squares with forgetting (λ 0.995, chosen on 2022), predicting the next 30 minutes from the last 30 minutes, the day so far and the distance from VWAP; one model per share; trades only when the prediction beats the 0.126% cost.",
        "warning": WARNING,
        "status": status,
        "reason": watch.reason,
        "paused_since": since,
        "at": live.at,
        "shares": names.len(),
        "today": if status == "live" { live.today.clone() } else { Vec::new() },
        "skipped": live.skipped,
        "warm": live.warm_note,
        "resets": live.resets,
        "watch": {"cusum": watch.cusum, "k": watch.k, "h": watch.h},
        "live": card.map(|c| json!({"sessions": sessions, "predictions": rows.len(), "card": c})),
        "backtest": {
            "all": s["pooled"], "by_year": s["by_year"], "resets": s["resets"],
            "heat_mark_year": s["heat_mark_year"], "heat_strength_mark": s["heat_strength_mark"],
            "heat_share_year": s["heat_share_year"], "drift": s["drift"],
            "edge": s["edge"], "bar": s["bar"],
        },
    }))
}

/// For "Is it working?": when it last ran and what it holds.
pub(crate) fn health(state: &AppState) -> (Option<DateTime<Utc>>, String) {
    if off() {
        return (None, "Turned off (GM_LEARNER_OFF=1).".into());
    }
    let live = state.learner.read().expect("learner lock").clone();
    let (rows, watch) = live_record(state);
    let mut by: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &live.skipped {
        *by.entry(if s["why"].as_str().unwrap_or("").contains("old") {
            "stale"
        } else {
            "other"
        })
        .or_default() += 1;
    }
    (
        live.at,
        format!(
            "{} predictions recorded over {} sessions; {}{} at the last mark ({} skipped). {}",
            rows.len(),
            watch.sessions(),
            if watch.paused() { "paused: " } else { "" },
            watch
                .reason
                .clone()
                .unwrap_or_else(|| format!("{} predictions", live.today.len())),
            live.skipped.len(),
            live.warm_note
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 22 Dec 2026, `h:m` IST, as Unix seconds.
    fn at(h: i64, m: i64) -> i64 {
        let ymd = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let day = (ymd(2026, 12, 22) - ymd(1970, 1, 1)).num_days();
        day * 86_400 - IST + (h * 60 + m) * 60
    }

    /// A made-up session from 09:15 to `to` (exclusive) with a seeded walk, skipping minutes `skip`.
    fn session(to: i64, skip: impl Fn(i64) -> bool) -> Vec<IntradayPoint> {
        let mut x = 100.0_f64;
        let mut seed = 7_u64;
        (at(9, 15)..to)
            .step_by(60)
            .filter(|t| !skip(*t))
            .map(|t| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let step = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.002;
                let open = x;
                x *= 1.0 + step;
                IntradayPoint {
                    t,
                    open,
                    high: open.max(x) * 1.0005,
                    low: open.min(x) * 0.9995,
                    close: x,
                    volume: 1_000,
                }
            })
            .collect()
    }

    /// §27's first guard and the mark itself: a full feed predicts at 14:45 and scores 10:15 to
    /// 14:15; a stale feed or a gappy one is skipped with why.
    #[test]
    fn a_mark_predicts_from_a_good_feed_and_skips_a_stale_or_gappy_one() {
        let now = at(14, 45) + 30;
        let (scored, pending, resets) =
            mark_share(&[], &[], &session(at(14, 45), |_| false), now).unwrap();
        let marks: Vec<u32> = scored.iter().map(|s| s.mark).collect();
        assert_eq!(
            marks,
            vec![615, 645, 675, 705, 735, 765, 795, 825, 855],
            "{scored:?}"
        );
        let (t, mark, pred, _) = pending.expect("a prediction at 14:45");
        assert_eq!((mark, t), (885, at(14, 44)));
        assert!(pred.is_finite());
        assert_eq!(resets, 0);
        // Minutes still being formed are never used.
        let later = mark_share(&[], &[], &session(at(14, 50), |_| false), now).unwrap();
        assert_eq!(later.1.map(|p| p.1), Some(885));
        // The feed stopped at 14:30.
        let stale = mark_share(&[], &[], &session(at(14, 30), |_| false), now).unwrap_err();
        assert!(stale.contains("minutes old"), "{stale}");
        // Every fifth minute missing.
        let gappy =
            mark_share(&[], &[], &session(at(14, 45), |t| (t / 60) % 5 == 0), now).unwrap_err();
        assert!(gappy.contains("only"), "{gappy}");
        // Nothing today (a holiday's feed shows yesterday).
        assert_eq!(
            mark_share(&[], &[], &session(at(14, 45), |_| false), now + 86_400).unwrap_err(),
            "no minutes today"
        );
    }

    /// Today's real minutes from Yahoo, replayed at 14:45 and 15:15: a prediction, then it is
    /// scored. Run after an NSE session: `cargo test -p gm-api live_learner -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_learner_marks_on_todays_minutes() {
        let y = gm_integrations::yahoo::YahooClient::new("https://query1.finance.yahoo.com");
        let d = y.intraday("RELIANCE.NS", "1d").await.unwrap();
        let start = d.session_start.expect("a session");
        let day0 = start - (start + IST).rem_euclid(86_400);
        let t = |h: i64, m: i64| day0 + (h * 60 + m) * 60 + 30;
        let (scored, pending, _) = mark_share(&[], &[], &d.points, t(14, 45)).unwrap();
        let (_, mark, pred, p_up) = pending.unwrap();
        println!(
            "14:45: {} scored, prediction {pred:+.5} (P(up) {p_up:?})",
            scored.len()
        );
        assert_eq!(mark, 885);
        let (scored, pending, _) = mark_share(&[], &[], &d.points, t(15, 15)).unwrap();
        let last = scored.last().unwrap();
        println!("15:15: the 14:45 prediction scored: {last:?}");
        assert_eq!((last.mark, last.pred), (885, pred));
        assert!(pending.is_none(), "no prediction at the square-off");
    }

    /// The warm-up from Upstox, then today's 14:45 mark: with 60 sessions behind it the model
    /// has its errors, so P(up) is given. Needs `GM_UPSTOX_TOKEN`; run after an NSE session.
    #[tokio::test]
    #[ignore]
    async fn live_learner_warms_on_upstox_and_gives_a_chance() {
        let up = gm_integrations::upstox::Upstox::from_env().expect("GM_UPSTOX_TOKEN");
        let keys = instrument_keys().await.unwrap();
        let y = gm_integrations::yahoo::YahooClient::new("https://query1.finance.yahoo.com");
        let d = y.intraday("RELIANCE.NS", "1d").await.unwrap();
        let start = d.session_start.expect("a session");
        let today = day_of(start);
        let to = NaiveDate::from_num_days_from_ce_opt((today + 719_163 - 1) as i32).unwrap();
        let mut minutes = Vec::new();
        for k in (0..3).rev() {
            let end = to - chrono::Days::new(31 * k);
            minutes.extend(
                up.minutes(&keys["RELIANCE"], 1, end - chrono::Days::new(30), end)
                    .await
                    .unwrap(),
            );
        }
        let (c, v) = warm_candles(minutes, today);
        let mut days: Vec<i64> = c.iter().map(|c| day_of(c.t)).collect();
        days.dedup();
        println!(
            "warm-up: {} minutes over {} sessions, last {:?}",
            c.len(),
            days.len(),
            days.last()
        );
        assert_eq!(days.len(), WARM_SESSIONS);
        assert!(days.last().is_some_and(|d| *d < today));
        let now = today * 86_400 - IST + 885 * 60 + 30;
        let (scored, pending, resets) = mark_share(&c, &v, &d.points, now).unwrap();
        let (_, mark, pred, p_up) = pending.unwrap();
        println!(
            "14:45 warmed: {} scored today, prediction {pred:+.5}, P(up) {p_up:?}, resets {resets}",
            scored.len()
        );
        assert_eq!(mark, 885);
        assert!(p_up.is_some_and(|p| (0.0..=1.0).contains(&p)));
        assert_eq!(resets, 0);
    }

    #[test]
    fn it_runs_on_the_hundred_tested_shares_and_says_it_failed() {
        let s = shares();
        assert_eq!(s.len(), 100, "{s:?}");
        assert!(s.iter().any(|n| n == "RELIANCE"));
        assert_eq!(study()["edge"], false);
        assert!(WARNING.contains("Not a proven edge") && WARNING.contains("50.4%"));
    }
}
