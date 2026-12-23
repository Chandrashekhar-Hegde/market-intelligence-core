//! The opening-range breakout's forward record (CHART-TO-QUANT §28, Experimental): round 3's rule
//! (`analysis::flow`) run live on the same 100 NSE shares, scored on the stream's trades. On
//! 1-minute bars its sign depends on what happens inside the breakout minute; live trades settle
//! that. Never a call.
//!
//! - **09:20:** the share in play, from each share's warm-up (the learner's 60 sessions of Upstox
//!   minutes) and Yahoo's first five minutes today. Its level, and one trade per risk level.
//! - **Through the day:** each new streamed trade moves the trades. With no trade for two minutes
//!   (Yahoo streams some NSE shares not at all), Yahoo's 1-minute bars move them instead, on the
//!   bar's path. A late start catches up the same way.
//! - **15:14:** what is open is closed at the last price, and the day goes to `flow.jsonl` on the
//!   data volume.
//! - **Every one of the 100 shares** also gets its range and a Medium trade on the board
//!   (`board`), moved by real trades from Upstox's live feed. Each break of a range goes to
//!   `flow_breaks.jsonl` at 15:14 with whether the stop was touched inside the breakout minute:
//!   the one thing §28's minutes can't show.
//! - `GM_FLOW_OFF=1` turns it off.
use std::sync::{Arc, RwLock};

use axum::{Json, extract::State};
use chrono::{DateTime, NaiveDate, Utc};
use gm_domain::analysis::flow::{self, Pick, Ride, Setup};
use gm_domain::analysis::learner::{SQUARE_OFF_BAR, day_of, minute_of};
use gm_domain::analysis::replay::{AGGRESSIVE, Candle, Level, MEDIUM, SAFE};
use gm_integrations::{upstox, upstox_feed, yahoo::IntradayPoint};
use serde_json::{Value, json};

use crate::AppState;

const RECORD: &str = "flow.jsonl";
const BREAKS: &str = "flow_breaks.jsonl";
/// Upstox's feed reconnects after this long with no frame.
const FEED_SILENT: std::time::Duration = std::time::Duration::from_secs(60);
/// The loop's pace: about the stream's rate for an NSE share (1 trade a second).
const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// With no streamed trade for this long, Yahoo's minutes move the trades.
const QUIET_SECS: i64 = 120;
/// Yahoo fetches in flight at once in the 09:20 scan.
const SCAN_AT_ONCE: usize = 4;
/// The 09:20 scan starts at this second of the minute (Yahoo's intraday cache is 30 s).
const SCAN_FROM_SEC: i64 = 30;
const LEVELS: [(&str, Level); 3] = [
    ("Safe", SAFE),
    ("Medium", MEDIUM),
    ("Aggressive", AGGRESSIVE),
];

pub const WARNING: &str = "Not a proven edge. On 2022–26 minutes this rule gained in every year when the breakout minute is read on the usual bar path, and lost in every year when that minute is allowed to stop it at once; entered a minute later it was about zero. This record settles it on live trades. The app never trades on it.";

pub(crate) type Shared = Arc<RwLock<Live>>;

/// One share on the board: its opening range and one trade per risk level, moved by streamed
/// trades.
#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct Row {
    pub symbol: String,
    /// The 09:15–09:19 high and low.
    pub range: (f64, f64),
    /// Opening volume (09:16–09:19) as a multiple of its 14-session average.
    pub multiple: f64,
    pub pick: Option<Pick>,
    /// One trade per `LEVELS` entry (empty when not in play). They share the level, and the
    /// stop (10% of the ATR) unless that is inside a level's floor; size and target differ.
    pub rides: Vec<Ride>,
    /// Trade times (Unix seconds) of the Medium fill and exit, from streamed trades.
    pub entered_at: Option<i64>,
    pub exited_at: Option<i64>,
    pub last_tick: Option<i64>,
    pub price: Option<f64>,
}

impl Row {
    fn medium(&self) -> Option<Ride> {
        self.rides.get(1).copied()
    }

    /// A streamed trade: moves the trades and notes when Medium filled and when it ended. A fill
    /// on the first price seen (already past the level when the board was set) is not timed: the
    /// break happened before we were watching, so it can't be measured.
    fn tick(&mut self, price: f64, at: i64) {
        let seen = self.last_tick.is_some();
        self.price = Some(price);
        self.last_tick = Some(at);
        let Some((was_in, was_out)) = self.medium().map(|r| (r.entry.is_some(), r.exit.is_some()))
        else {
            return;
        };
        self.rides.iter_mut().for_each(|r| r.tick(price));
        let r = self.rides[1];
        if !was_in && r.entry.is_some() && seen {
            self.entered_at = Some(at);
        }
        if !was_out && r.exit.is_some() {
            self.exited_at = Some(at);
        }
    }

    /// Stopped inside the minute it filled: what §28's bars can't tell.
    fn same_minute_stop(&self) -> Option<bool> {
        let (r, e) = (self.medium()?, self.entered_at?);
        Some(
            r.exit.is_some_and(|(_, x)| x == flow::Exit::Stop)
                && self.exited_at.is_some_and(|x| x / 60 == e / 60),
        )
    }
}

#[derive(Default, Clone)]
pub(crate) struct Live {
    pub board: Vec<Row>,
    /// The board was set by 09:21: a later start can't see breaks before it, so its day is not
    /// logged in `flow_breaks.jsonl`.
    pub on_time: bool,
    /// Trades from Upstox's feed, and when the last one came.
    pub feed_ticks: usize,
    pub feed_at: Option<DateTime<Utc>>,
    pub day: Option<i64>,
    pub symbol: Option<String>,
    pub pick: Option<Pick>,
    pub atr: f64,
    pub rides: Vec<Ride>,
    /// The other shares in play, by opening-volume multiple.
    pub candidates: Vec<Value>,
    /// The last minute fed from bars, and the last streamed trade used.
    pub fed_minute: u32,
    pub last_tick: Option<DateTime<Utc>>,
    pub last_price: Option<f64>,
    pub ticks: usize,
    pub minutes: usize,
    pub closed: bool,
    pub note: String,
    pub at: Option<DateTime<Utc>>,
}

fn off() -> bool {
    std::env::var("GM_FLOW_OFF").is_ok_and(|v| v == "1")
}

/// Yahoo's points as candles, today's regular session up to (not including) `before` (IST
/// minute), with their volumes.
fn session(points: &[IntradayPoint], today: i64, before: u32) -> (Vec<Candle>, Vec<f64>) {
    points
        .iter()
        .filter(|p| day_of(p.t) == today && (555..before).contains(&minute_of(p.t)))
        .filter(|p| p.close > 0.0 && p.high >= p.low)
        .map(|p| {
            (
                Candle {
                    t: p.t,
                    end: p.t + 60,
                    open: p.open,
                    high: p.high,
                    low: p.low,
                    close: p.close,
                },
                p.volume as f64,
            )
        })
        .unzip()
}

/// One share at 09:20: its setup from the warm-up and today's first five minutes → the breakout,
/// if it is in play.
fn share_pick(
    warm_c: &[Candle],
    warm_v: &[f64],
    points: &[IntradayPoint],
    today: i64,
) -> Option<(Pick, Setup)> {
    let s = flow::setup(warm_c, warm_v)?;
    let (c, v) = session(points, today, flow::RANGE.end);
    flow::in_play(&c, &v, &s).map(|p| (p, s))
}

/// The board's row for one share at 09:20: its range and opening multiple, and its Medium
/// trade when it is in play. `None` without a full first five minutes or a warm-up.
fn board_row(
    sym: &str,
    warm_c: &[Candle],
    warm_v: &[f64],
    points: &[IntradayPoint],
    today: i64,
    now_minute: u32,
) -> Option<Row> {
    let s = flow::setup(warm_c, warm_v)?;
    let (c, v) = session(points, today, flow::RANGE.end);
    if c.len() != flow::RANGE.len() || s.open_volume <= 0.0 {
        return None;
    }
    let hi = c.iter().map(|k| k.high).fold(f64::MIN, f64::max);
    let lo = c.iter().map(|k| k.low).fold(f64::MAX, f64::min);
    let vol: f64 = c
        .iter()
        .zip(&v)
        .filter(|(k, _)| minute_of(k.t) >= flow::VOLUME_FROM)
        .map(|(_, v)| v)
        .sum();
    let pick = flow::in_play(&c, &v, &s);
    let mut row = Row {
        symbol: sym.to_string(),
        range: (hi, lo),
        multiple: vol / s.open_volume,
        pick,
        rides: pick
            .map(|p| {
                LEVELS
                    .iter()
                    .map(|(_, l)| Ride::new(&p, s.atr, l))
                    .collect()
            })
            .unwrap_or_default(),
        entered_at: None,
        exited_at: None,
        last_tick: None,
        price: c.last().map(|k| k.close),
    };
    // A late start catches up on the day's finished minutes (on the bar's path; such fills are
    // not timed, so they never count as measured).
    let (later, _) = session(points, today, now_minute.min(SQUARE_OFF_BAR + 1));
    for k in later.iter().filter(|k| minute_of(k.t) >= flow::RANGE.end) {
        row.rides.iter_mut().for_each(|r| r.minute(k));
        row.price = Some(k.close);
        row.last_tick = Some(k.end - 1);
    }
    Some(row)
}

fn points(m: Vec<upstox::Minute>) -> Vec<IntradayPoint> {
    m.into_iter()
        .map(|m| IntradayPoint {
            t: m.t,
            open: m.open,
            high: m.high,
            low: m.low,
            close: m.close,
            volume: m.volume as i64,
        })
        .collect()
}

/// Today's minutes for the 100 shares, a few at a time: Upstox's intraday candles, the same
/// source as the warm-up's average and as §28's 2022–26 test (Yahoo's opening volume differed by
/// up to 8% on thin shares on 23 Dec 2026); Yahoo's for any share Upstox didn't give the first
/// five minutes of.
async fn todays_minutes(state: &AppState, today: i64) -> Vec<(String, Vec<IntradayPoint>)> {
    use futures_util::StreamExt as _;
    let full =
        |p: &[IntradayPoint]| session(p, today, flow::RANGE.end).0.len() == flow::RANGE.len();
    let up = upstox::Upstox::from_env();
    let keys = match &up {
        Some(_) => crate::learner_live::instrument_keys()
            .await
            .unwrap_or_default(),
        None => Default::default(),
    };
    let (up, keys) = (&up, &keys);
    futures_util::stream::iter(crate::learner_live::shares())
        .map(|name| async move {
            let mut p = match (up, keys.get(&name)) {
                (Some(u), Some(k)) => u.today(k, 1).await.map(points).unwrap_or_default(),
                _ => Vec::new(),
            };
            if !full(&p) {
                p = state
                    .yahoo
                    .intraday(&format!("{name}.NS"), "1d")
                    .await
                    .map(|d| d.points.clone())
                    .unwrap_or_default();
            }
            (name, p)
        })
        .buffer_unordered(SCAN_AT_ONCE)
        .collect()
        .await
}

async fn choose(state: &AppState, today: i64) -> Result<(), String> {
    let mut found: Vec<(String, Pick, Setup)> = Vec::new();
    let mut board = Vec::new();
    let minutes = todays_minutes(state, today).await;
    let now_minute = minute_of(Utc::now().timestamp());
    for (name, points) in minutes {
        let (warm_c, warm_v) = {
            let l = state.learner.read().expect("learner lock");
            (
                l.warm.get(&name).cloned().unwrap_or_default(),
                l.warm_volume.get(&name).cloned().unwrap_or_default(),
            )
        };
        let sym = format!("{name}.NS");
        board.extend(board_row(
            &sym, &warm_c, &warm_v, &points, today, now_minute,
        ));
        if let Some((p, s)) = share_pick(&warm_c, &warm_v, &points, today) {
            found.push((sym, p, s));
        }
    }
    found.sort_by(|a, b| b.1.multiple.total_cmp(&a.1.multiple));
    board.sort_by(|a, b| b.multiple.total_cmp(&a.multiple));
    let mut live = state.flow.write().expect("flow lock");
    live.board = board;
    live.on_time = minute_of(Utc::now().timestamp()) <= flow::RANGE.end + 1;
    live.day = Some(today);
    live.at = Some(Utc::now());
    live.candidates = found
        .iter()
        .take(5)
        .map(|(s, p, _)| json!({"symbol": s, "long": p.long, "level": p.level, "multiple": p.multiple}))
        .collect();
    let Some((sym, pick, setup)) = found.into_iter().next() else {
        live.note =
            "No share was in play at 09:20 (opening volume at least its average and a move)."
                .into();
        return Err(live.note.clone());
    };
    live.rides = LEVELS
        .iter()
        .map(|(_, l)| Ride::new(&pick, setup.atr, l))
        .collect();
    live.symbol = Some(sym.clone());
    live.pick = Some(pick);
    live.atr = setup.atr;
    live.fed_minute = flow::RANGE.end - 1;
    live.note = format!(
        "{sym}: opening volume {:.1}× its average; waiting for a trade {} {:.2}.",
        pick.multiple,
        if pick.long { "above" } else { "below" },
        pick.level
    );
    Ok(())
}

/// The finished minutes still to feed: after the last minute fed, and after the minute of the
/// last streamed trade (that minute's bar holds prices from before the trade).
fn to_feed(c: &[Candle], fed_minute: u32, last_tick: Option<i64>) -> Vec<&Candle> {
    let after = last_tick.map_or(flow::RANGE.end, |t| minute_of(t) + 1);
    c.iter()
        .filter(|k| minute_of(k.t) > fed_minute && minute_of(k.t) >= after)
        .collect()
}

/// Feed Yahoo's finished minutes after the last one fed (and after the last streamed trade).
async fn feed_minutes(state: &AppState, now: i64) {
    let Some(sym) = state.flow.read().expect("flow lock").symbol.clone() else {
        return;
    };
    let Ok(d) = state.yahoo.intraday(&sym, "1d").await else {
        return;
    };
    let (c, _) = session(
        &d.points,
        day_of(now),
        minute_of(now).min(SQUARE_OFF_BAR + 1),
    );
    let mut live = state.flow.write().expect("flow lock");
    for k in to_feed(&c, live.fed_minute, live.last_tick.map(|t| t.timestamp())) {
        live.rides.iter_mut().for_each(|r| r.minute(k));
        live.fed_minute = minute_of(k.t);
        live.last_price = Some(k.close);
        live.minutes += 1;
    }
}

fn record(state: &AppState, live: &Live) {
    let Some(dir) = &state.data_dir else { return };
    let day = live
        .day
        .and_then(|d| NaiveDate::from_num_days_from_ce_opt((d + 719_163) as i32));
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let row = json!({
        "day": day.map(|d| d.to_string()),
        "symbol": live.symbol, "pick": live.pick, "atr": live.atr,
        "ticks": live.ticks, "minutes": live.minutes,
        "levels": LEVELS.iter().zip(&live.rides).map(|((n, _), r)| json!({"level": n, "ride": r, "result": r.result(cost)})).collect::<Vec<_>>(),
    });
    use std::io::Write as _;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(RECORD))
    {
        let _ = writeln!(f, "{row}");
    }
}

/// Each board share whose range broke today, with whether the stop came inside the breakout
/// minute (only fills from streamed trades are measured).
fn record_breaks(state: &AppState, live: &Live) {
    let Some(dir) = &state.data_dir else { return };
    if !live.on_time {
        return;
    }
    let day = live
        .day
        .and_then(|d| NaiveDate::from_num_days_from_ce_opt((d + 719_163) as i32));
    use std::io::Write as _;
    let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(BREAKS))
    else {
        return;
    };
    for r in live.board.iter().filter(|r| r.entered_at.is_some()) {
        let _ = writeln!(
            f,
            "{}",
            json!({"day": day.map(|d| d.to_string()), "row": r, "same_minute_stop": r.same_minute_stop(),
                   "result": r.medium().and_then(|x| x.result(gm_domain::asset::EQUITY_INTRADAY.rate))})
        );
    }
}

fn recorded(state: &AppState) -> Vec<Value> {
    let Some(dir) = &state.data_dir else {
        return Vec::new();
    };
    std::fs::read_to_string(dir.join(RECORD))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The pick's own trades: its streamed trades, or Yahoo's minutes when the stream is quiet.
async fn follow_pick(state: &AppState, sym: &str, today: i64, now: i64, last_bars: &mut i64) {
    crate::watch(state, sym);
    if let Some(t) = state.stream.last(sym) {
        let mut l = state.flow.write().expect("flow lock");
        let fresh = l.last_tick.is_none_or(|x| t.tick_time > x)
            && day_of(t.tick_time.timestamp()) == today
            && minute_of(t.tick_time.timestamp()) > l.fed_minute;
        if fresh {
            l.rides.iter_mut().for_each(|r| r.tick(t.price));
            l.last_tick = Some(t.tick_time);
            l.last_price = Some(t.price);
            l.ticks += 1;
        }
    }
    let quiet = state
        .flow
        .read()
        .expect("flow lock")
        .last_tick
        .is_none_or(|t| now - t.timestamp() > QUIET_SECS);
    if quiet && now - *last_bars >= 60 {
        feed_minutes(state, now).await;
        *last_bars = now;
    }
}

/// Upstox's live trades for the 100 shares, into the shared stream (so `/api/v1/live` and the
/// board both have them), from 09:00 to 15:34 on trading days. Without `GM_UPSTOX_TOKEN`, Yahoo's
/// stream alone.
fn spawn_feed(state: AppState) {
    let Some(token) = std::env::var("GM_UPSTOX_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    else {
        return;
    };
    tokio::spawn(async move {
        let mut names = std::collections::HashMap::new();
        loop {
            let m = minute_of(Utc::now().timestamp());
            if !(540..=SQUARE_OFF_BAR + 20).contains(&m)
                || !crate::learner_live::open_today(&state).await
            {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                continue;
            }
            if names.is_empty() {
                match crate::learner_live::instrument_keys().await {
                    Ok(k) => {
                        names = crate::learner_live::shares()
                            .into_iter()
                            .filter_map(|s| k.get(&s).map(|key| (key.clone(), format!("{s}.NS"))))
                            .collect();
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "upstox feed: no instrument keys");
                        tokio::time::sleep(std::time::Duration::from_secs(300)).await;
                        continue;
                    }
                }
            }
            let r = upstox_feed::session(upstox::BASE, &token, &names, FEED_SILENT, |t| {
                state.stream.offer(t);
                let mut l = state.flow.write().expect("flow lock");
                l.feed_ticks += 1;
                l.feed_at = Some(Utc::now());
            })
            .await;
            if let Err(e) = r {
                tracing::warn!(error = %e, "upstox feed");
            }
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        }
    });
}

pub(crate) fn spawn(state: AppState) {
    if off() {
        return;
    }
    spawn_feed(state.clone());
    tokio::spawn(async move {
        let mut last_bars = 0i64;
        loop {
            tokio::time::sleep(EVERY).await;
            let now = Utc::now().timestamp();
            let (today, m) = (day_of(now), minute_of(now));
            if !(flow::RANGE.end..=SQUARE_OFF_BAR + 1).contains(&m) {
                continue;
            }
            let (day, closed) = {
                let l = state.flow.read().expect("flow lock");
                (l.day, l.closed)
            };
            if day != Some(today) {
                // Wait for the learner's warm-up, and only on a trading day. Not before 09:20:30:
                // Yahoo's minutes are cached 30 s and its 09:19 bar settles a few seconds late.
                let warm = state.learner.read().expect("learner lock").warm_day;
                if (m == flow::RANGE.end && now % 60 < SCAN_FROM_SEC)
                    || warm != Some(today)
                    || m > SQUARE_OFF_BAR
                    || !crate::learner_live::open_today(&state).await
                {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    continue;
                }
                *state.flow.write().expect("flow lock") = Live::default();
                if choose(&state, today).await.is_ok() {
                    feed_minutes(&state, now).await; // a late start catches up
                    last_bars = now;
                }
                continue;
            }
            if closed {
                continue;
            }
            {
                let mut l = state.flow.write().expect("flow lock");
                for r in l.board.iter_mut() {
                    if let Some(t) = state.stream.last(&r.symbol) {
                        let at = t.tick_time.timestamp();
                        if r.last_tick.is_none_or(|x| at > x)
                            && day_of(at) == today
                            && minute_of(at) >= flow::RANGE.end
                        {
                            r.tick(t.price, at);
                        }
                    }
                }
            }
            let pick = state.flow.read().expect("flow lock").symbol.clone();
            if let Some(sym) = pick {
                follow_pick(&state, &sym, today, now, &mut last_bars).await;
            }
            if m > SQUARE_OFF_BAR {
                feed_minutes(&state, now).await;
                let mut l = state.flow.write().expect("flow lock");
                if let Some(p) = l.last_price {
                    l.rides.iter_mut().for_each(|r| r.close(p));
                }
                for r in l.board.iter_mut() {
                    if let Some(p) = r.price {
                        r.rides.iter_mut().for_each(|x| x.close(p));
                    }
                }
                l.closed = true;
                l.at = Some(Utc::now());
                let snapshot = l.clone();
                drop(l);
                record(&state, &snapshot);
                record_breaks(&state, &snapshot);
            }
        }
    });
}

/// A trade's result after costs: final once closed, else marked at `price` while open.
fn marked(r: &Ride, price: Option<f64>, cost: f64) -> Option<f64> {
    match (r.entry, r.exit, price) {
        (Some(e), None, Some(p)) => {
            Some(r.size * ((if r.long { p / e - 1.0 } else { 1.0 - p / e }) - cost))
        }
        _ => r.result(cost),
    }
}

/// Each level's trade as the app draws it.
fn level_json(name: &str, r: &Ride, price: Option<f64>, cost: f64) -> Value {
    let (stop, target) = r.planned();
    json!({"level": name, "entry": r.entry, "stop": stop, "target": target, "size": r.size,
           "exit": r.exit, "result": marked(r, price, cost)})
}

/// Each level's record: trades, mean, wins, days at +10%, and growth.
fn summary(rows: &[Value]) -> Vec<Value> {
    LEVELS
        .iter()
        .enumerate()
        .map(|(i, (name, l))| {
            let r: Vec<f64> = rows
                .iter()
                .filter_map(|row| row["levels"][i]["result"].as_f64())
                .collect();
            let n = r.len();
            let mean = if n > 0 {
                r.iter().sum::<f64>() / n as f64
            } else {
                0.0
            };
            let tens = r
                .iter()
                .filter(|x| {
                    **x >= flow::TARGET - l.leverage * gm_domain::asset::EQUITY_INTRADAY.rate - 1e-9
                })
                .count();
            json!({
                "level": name, "trades": n, "mean": mean,
                "wins": r.iter().filter(|x| **x > 0.0).count(), "tens": tens,
                "growth": r.iter().map(|x| 1.0 + x).product::<f64>(),
            })
        })
        .collect()
}

/// Where the day stands: closed once squared off or once every level's trade has exited.
fn status(l: &Live) -> &'static str {
    if l.day.is_none() {
        "waiting"
    } else if l.closed || l.rides.iter().all(|r| r.exit.is_some()) {
        "closed"
    } else if l.rides.iter().any(|r| r.entry.is_some()) {
        "in"
    } else {
        "watching"
    }
}

/// Every one of the 100 shares: its latest streamed trade, and its range and Medium trade once
/// 09:20 has set them. In play first (by opening multiple), then by the size of the day's move.
fn board(state: &AppState, l: &Live) -> Vec<Value> {
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let mut rows: Vec<(f64, f64, Value)> = crate::learner_live::shares()
        .into_iter()
        .map(|name| {
            let sym = format!("{name}.NS");
            let t = state.stream.last(&sym);
            let r = l.board.iter().find(|r| r.symbol == sym);
            let ride = r.and_then(Row::medium);
            let price = t.as_ref().map(|t| t.price).or(r.and_then(|r| r.price));
            let change = t.as_ref().map_or(0.0, |t| t.change_pct);
            let v = json!({
                "symbol": sym,
                "price": price,
                "change_pct": t.as_ref().map(|t| t.change_pct),
                "at": t.as_ref().map(|t| t.tick_time),
                "source": t.as_ref().map(|t| t.source.clone()),
                "multiple": r.map(|r| r.multiple),
                "range": r.map(|r| [r.range.0, r.range.1]),
                "long": r.and_then(|r| r.pick).map(|p| p.long),
                "level": r.and_then(|r| r.pick).map(|p| p.level),
                "stop": ride.map(|x| x.planned().0),
                "target": ride.map(|x| x.planned().1),
                "entry": ride.and_then(|x| x.entry),
                "exit": ride.and_then(|x| x.exit),
                "entered_at": r.and_then(|r| r.entered_at),
                "exited_at": r.and_then(|r| r.exited_at),
                "same_minute_stop": r.and_then(Row::same_minute_stop),
                "result": ride.and_then(|x| x.result(cost)),
                "levels": r.map(|r| r.rides.iter().zip(LEVELS).map(|(x, (n, _))| level_json(n, x, price, cost)).collect::<Vec<_>>()),
            });
            let in_play = r
                .and_then(|r| r.pick)
                .map_or(-1.0, |_| r.map_or(0.0, |r| r.multiple));
            (in_play, change.abs(), v)
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.total_cmp(&a.1)));
    rows.into_iter().map(|(_, _, v)| v).collect()
}

/// `GET /api/v1/flow`: today's share in play, its trades at each level, and the record.
pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let l = state.flow.read().expect("flow lock").clone();
    let rows = recorded(&state);
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let status = if off() { "off" } else { status(&l) };
    // An open trade is marked at the last price.
    let levels: Vec<Value> = LEVELS
        .iter()
        .zip(&l.rides)
        .map(|((n, _), r)| level_json(n, r, l.last_price, cost))
        .collect();
    Json(json!({
        "rule": "The opening-range breakout on the share in play (Zarattini, Barbon & Aziz 2024): among 100 NSE shares, the one whose 09:16–09:19 volume is the largest multiple of its 14-session average; a stop order past its first five minutes' high (low, for a fall); stop 10% of the 14-day ATR; size from the level's risk; out at +10% of the account or at 15:14.",
        "warning": WARNING,
        "status": status,
        "note": l.note,
        "at": l.at,
        "symbol": l.symbol,
        "pick": l.pick,
        "candidates": l.candidates,
        "last_price": l.last_price,
        "fed": {"ticks": l.ticks, "minutes": l.minutes, "feed": l.feed_ticks},
        "board": board(&state, &l),
        "board_on_time": l.on_time,
        "levels": levels,
        "record": rows.iter().rev().take(30).collect::<Vec<_>>(),
        "summary": summary(&rows),
    }))
}

/// For "Is it working?".
pub(crate) fn health(state: &AppState) -> (Option<DateTime<Utc>>, String) {
    if off() {
        return (None, "Turned off (GM_FLOW_OFF=1).".into());
    }
    let today = day_of(Utc::now().timestamp());
    let warm = state.learner.read().expect("learner lock").warm_day == Some(today);
    let token = std::env::var("GM_UPSTOX_TOKEN").is_ok_and(|t| !t.trim().is_empty());
    let l = state.flow.read().expect("flow lock");
    let days = recorded(state).len();
    let feed = match l.feed_at {
        Some(t) => format!(
            " Upstox feed: {} trades, the last at {}.",
            l.feed_ticks,
            t.format("%H:%M:%S UTC")
        ),
        None if token => " Upstox feed: starts at 09:00 IST on trading days.".into(),
        None => " No Upstox feed (no token): Yahoo's stream only.".into(),
    };
    let note = if l.note.is_empty() {
        let warm = if warm {
            "today's warm-up is done"
        } else {
            "today's warm-up not done yet"
        };
        format!("Waiting for 09:20:30 on a trading day ({warm}); {days} days recorded.{feed}")
    } else {
        format!("{} {days} days recorded.{feed}", l.note)
    };
    (l.at, note)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 09:15 IST on day `d`, plus `m` minutes.
    fn at(d: i64, m: i64) -> i64 {
        d * 86_400 - 19_800 + (555 + m) * 60
    }

    #[test]
    fn the_pick_reads_the_warm_up_and_todays_first_five_minutes() {
        // 16 warm sessions: 09:16 with volume 100 on a 98–102 day.
        let (mut wc, mut wv) = (Vec::new(), Vec::new());
        for d in 0..16 {
            let t = at(20_000 + d, 1);
            wc.push(Candle {
                t,
                end: t + 60,
                open: 100.0,
                high: 102.0,
                low: 98.0,
                close: 100.0,
            });
            wv.push(100.0);
        }
        let today = 20_016;
        let point = |m: i64, o: f64, c: f64, v: i64| IntradayPoint {
            t: at(today, m),
            open: o,
            high: o.max(c) + 0.1,
            low: o.min(c) - 0.1,
            close: c,
            volume: v,
        };
        // Yahoo's 09:15 minute has no volume; 09:16–09:19 carry 300 (3× the average of 100).
        let mut pts: Vec<IntradayPoint> = (0..5)
            .map(|m| {
                point(
                    m,
                    100.0 + m as f64 * 0.2,
                    100.2 + m as f64 * 0.2,
                    if m == 0 { 0 } else { 75 },
                )
            })
            .collect();
        // A later minute is not part of the range.
        pts.push(point(5, 101.0, 105.0, 999));
        let (p, s) = share_pick(&wc, &wv, &pts, today).expect("in play");
        assert!(p.long);
        assert!((p.multiple - 3.0).abs() < 1e-12);
        assert!((p.level - 101.1).abs() < 1e-9, "{p:?}");
        assert!((s.atr - 4.0).abs() < 1e-12);
        // Without the warm-up there is no setup, so no pick.
        assert_eq!(share_pick(&[], &[], &pts, today), None);
    }

    /// The board measures what §28's bars can't: was the stop touched inside the minute the
    /// breakout filled?
    #[test]
    fn a_board_row_times_the_fill_and_tells_a_same_minute_stop() {
        let pick = Pick {
            long: true,
            level: 100.0,
            multiple: 2.0,
        };
        let row = || Row {
            symbol: "GRSE.NS".into(),
            range: (100.0, 98.0),
            multiple: 2.0,
            pick: Some(pick),
            rides: LEVELS
                .iter()
                .map(|(_, l)| Ride::new(&pick, 10.0, l))
                .collect(),
            entered_at: None,
            exited_at: None,
            last_tick: None,
            price: None,
        };
        let t0 = at(20_100, 16) + 10; // 09:31:10
        let mut fast = row();
        fast.tick(99.9, t0 - 5);
        assert_eq!(fast.same_minute_stop(), None, "not filled yet");
        fast.tick(100.2, t0);
        fast.tick(98.0, t0 + 30); // stopped at 09:31:40
        assert_eq!(fast.entered_at, Some(t0));
        assert_eq!(fast.same_minute_stop(), Some(true));
        // Here the ATR stop is wider than every floor: every level filled and stopped together.
        let r = &fast.rides;
        assert!(
            r.iter()
                .all(|x| x.entry == r[0].entry && x.exit == r[0].exit)
        );
        // Safe risks less of the account, so it needs a longer move for +10%.
        assert!(r[0].planned().0 == r[2].planned().0 && r[0].planned().1 > r[2].planned().1);
        let mut slow = row();
        slow.tick(99.9, t0 - 5);
        slow.tick(100.2, t0);
        slow.tick(98.0, t0 + 120); // stopped at 09:33:10
        assert_eq!(slow.same_minute_stop(), Some(false));
        let mut held = row();
        held.tick(99.9, t0 - 5);
        held.tick(100.2, t0);
        held.tick(101.0, t0 + 30);
        assert_eq!(held.same_minute_stop(), Some(false));
        // Already past the level at the first price seen: filled, but the break came before we
        // were watching, so it is not timed and not measured.
        let mut late = row();
        late.tick(100.2, t0);
        late.tick(98.0, t0 + 30);
        assert!(late.medium().unwrap().exit.is_some());
        assert_eq!((late.entered_at, late.same_minute_stop()), (None, None));
    }

    #[test]
    fn a_board_row_reads_the_range_and_opening_multiple_of_any_share() {
        let (mut wc, mut wv) = (Vec::new(), Vec::new());
        for d in 0..16 {
            let t = at(20_000 + d, 1);
            wc.push(Candle {
                t,
                end: t + 60,
                open: 100.0,
                high: 102.0,
                low: 98.0,
                close: 100.0,
            });
            wv.push(100.0);
        }
        let today = 20_016;
        // Flat first five minutes on half the usual volume: on the board, not in play.
        let pts: Vec<IntradayPoint> = (0..5)
            .map(|m| IntradayPoint {
                t: at(today, m),
                open: 100.0,
                high: 100.5,
                low: 99.5,
                close: 100.0,
                volume: if m == 0 { 0 } else { 12 },
            })
            .collect();
        let r = board_row("X.NS", &wc, &wv, &pts, today, 560).expect("a row");
        assert_eq!(r.range, (100.5, 99.5));
        assert!((r.multiple - 0.48).abs() < 1e-12);
        assert!(r.pick.is_none() && r.rides.is_empty());
        // Four minutes only: no row.
        assert!(board_row("X.NS", &wc, &wv, &pts[..4], today, 560).is_none());
        // Started at 09:40 on a day that broke up at 09:25 and fell through the stop at 09:30:
        // the row catches up, filled and stopped, with neither timed.
        let mut day = pts.clone();
        day[4].close = 100.4; // a rise: in play, long above 100.5
        for (m, (o, c)) in [(10, (100.4, 100.9)), (15, (100.9, 90.0))] {
            day.push(IntradayPoint {
                t: at(today, m),
                open: o,
                high: o.max(c),
                low: o.min(c),
                close: c,
                volume: 50,
            });
        }
        let late = |w: &[IntradayPoint]| {
            let (mut wc2, mut wv2) = (wc.clone(), wv.clone());
            // More opening volume in the warm-up's place is not needed: lift today's instead.
            wv2.iter_mut().for_each(|v| *v = 10.0);
            wc2.truncate(wc.len());
            board_row("X.NS", &wc2, &wv2, w, today, 580)
        };
        let r = late(&day).expect("a row");
        let ride = r.medium().expect("in play");
        assert!(ride.entry.is_some() && ride.exit.is_some(), "{ride:?}");
        assert_eq!((r.entered_at, r.same_minute_stop()), (None, None));
        assert_eq!(r.price, Some(90.0));
    }

    /// FAILURES 10b: when the stream goes quiet, minutes take over without replaying prices from
    /// before the last streamed trade or feeding a minute twice.
    #[test]
    fn minutes_take_over_after_the_last_trade_and_never_twice() {
        let day = 20_100;
        let c: Vec<Candle> = (5..12)
            .map(|m| {
                let t = at(day, m);
                Candle {
                    t,
                    end: t + 60,
                    open: 1.0,
                    high: 1.0,
                    low: 1.0,
                    close: 1.0,
                }
            })
            .collect();
        let mins = |v: Vec<&Candle>| v.iter().map(|k| minute_of(k.t)).collect::<Vec<_>>();
        // Nothing streamed: every minute from 09:20.
        assert_eq!(mins(to_feed(&c, 559, None)), (560..567).collect::<Vec<_>>());
        // The last trade came at 09:23:40: from 09:24 on.
        assert_eq!(
            mins(to_feed(&c, 559, Some(at(day, 8) + 40))),
            vec![564, 565, 566]
        );
        // 09:25 already fed: from 09:26 on.
        assert_eq!(mins(to_feed(&c, 565, Some(at(day, 8) + 40))), vec![566]);
    }

    /// 23 Dec 2026: WAAREEENER stopped out at every level and the record still said "in".
    #[test]
    fn the_day_is_closed_once_every_level_has_exited() {
        let pick = Pick {
            long: true,
            level: 100.0,
            multiple: 3.0,
        };
        let mut l = Live {
            day: Some(1),
            rides: LEVELS
                .iter()
                .map(|(_, lv)| Ride::new(&pick, 10.0, lv))
                .collect(),
            ..Live::default()
        };
        assert_eq!(status(&l), "watching");
        l.rides.iter_mut().for_each(|r| r.tick(100.5));
        assert_eq!(status(&l), "in");
        l.rides.iter_mut().for_each(|r| r.tick(90.0));
        assert_eq!(status(&l), "closed");
    }

    /// Before a session: today's minutes for all 100 shares from Upstox (needs
    /// `GM_UPSTOX_TOKEN`) and from Yahoo, a few at a time, timed, with their opening volumes side
    /// by side. `cargo test -p gm-api --lib -- --ignored live_flow_board_scan --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_flow_board_scan() {
        use futures_util::StreamExt as _;
        let y = gm_integrations::yahoo::YahooClient::new("https://query1.finance.yahoo.com");
        let up = upstox::Upstox::from_env().expect("GM_UPSTOX_TOKEN");
        let keys = crate::learner_live::instrument_keys().await.expect("keys");
        let started = std::time::Instant::now();
        let got: Vec<(String, Vec<IntradayPoint>, Vec<IntradayPoint>)> =
            futures_util::stream::iter(crate::learner_live::shares())
                .map(|n| {
                    let (y, up, keys) = (&y, &up, &keys);
                    async move {
                        let u = up.today(&keys[n.as_str()], 1).await.map(points);
                        let p = y.intraday(&format!("{n}.NS"), "1d").await;
                        (
                            n,
                            u.unwrap_or_default(),
                            p.map(|d| d.points.clone()).unwrap_or_default(),
                        )
                    }
                })
                .buffer_unordered(SCAN_AT_ONCE)
                .collect()
                .await;
        let secs = started.elapsed().as_secs_f64();
        let day = got
            .iter()
            .flat_map(|(_, u, _)| u.last().map(|x| day_of(x.t)))
            .max()
            .expect("some minutes");
        let full =
            |p: &[IntradayPoint]| session(p, day, flow::RANGE.end).0.len() == flow::RANGE.len();
        let opening = |p: &[IntradayPoint]| -> f64 {
            let (c, v) = session(p, day, flow::RANGE.end);
            c.iter()
                .zip(v)
                .filter(|(k, _)| minute_of(k.t) >= flow::VOLUME_FROM)
                .map(|(_, v)| v)
                .sum()
        };
        let mut gaps: Vec<(f64, &str)> = got
            .iter()
            .filter(|(_, u, p)| full(u) && full(p))
            .map(|(n, u, p)| (opening(p) / opening(u) - 1.0, n.as_str()))
            .collect();
        gaps.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        let (fu, fy) = (
            got.iter().filter(|g| full(&g.1)).count(),
            got.iter().filter(|g| full(&g.2)).count(),
        );
        println!(
            "scan: {} shares in {secs:.1} s; all five opening minutes from Upstox {fu}, Yahoo {fy}",
            got.len()
        );
        println!(
            "Yahoo's opening volume against Upstox's, widest gaps: {:?}",
            &gaps[..gaps.len().min(8)]
        );
        assert!(fu >= 90 && secs < 40.0);
    }

    #[test]
    fn the_summary_counts_each_levels_trades_and_ten_percent_days() {
        let rows = vec![
            json!({"levels": [{"result": -0.003}, {"result": 0.02}, {"result": 0.095}]}),
            json!({"levels": [{"result": null}, {"result": -0.006}, {"result": -0.012}]}),
        ];
        let s = summary(&rows);
        assert_eq!(s[0]["trades"], 1);
        assert_eq!(s[1]["wins"], 1);
        // Aggressive: +10% less 5 × 0.126% is 9.37%, so 9.5% counts as a +10% day.
        assert_eq!(s[2]["tens"], 1);
        assert!((s[2]["growth"].as_f64().unwrap() - 1.095 * 0.988).abs() < 1e-12);
    }
}
