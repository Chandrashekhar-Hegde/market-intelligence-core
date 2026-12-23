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
//! - `GM_FLOW_OFF=1` turns it off.
use std::sync::{Arc, RwLock};

use axum::{Json, extract::State};
use chrono::{DateTime, NaiveDate, Utc};
use gm_domain::analysis::flow::{self, Pick, Ride, Setup};
use gm_domain::analysis::learner::{SQUARE_OFF_BAR, day_of, minute_of};
use gm_domain::analysis::replay::{AGGRESSIVE, Candle, Level, MEDIUM, SAFE};
use gm_integrations::yahoo::IntradayPoint;
use serde_json::{Value, json};

use crate::AppState;

const RECORD: &str = "flow.jsonl";
/// The loop's pace: about the stream's rate for an NSE share (1 trade a second).
const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
/// With no streamed trade for this long, Yahoo's minutes move the trades.
const QUIET_SECS: i64 = 120;
const LEVELS: [(&str, Level); 3] = [
    ("Safe", SAFE),
    ("Medium", MEDIUM),
    ("Aggressive", AGGRESSIVE),
];

pub const WARNING: &str = "Not a proven edge. On 2022–26 minutes this rule gained in every year when the breakout minute is read on the usual bar path, and lost in every year when that minute is allowed to stop it at once; entered a minute later it was about zero. This record settles it on live trades. The app never trades on it.";

pub(crate) type Shared = Arc<RwLock<Live>>;

#[derive(Default, Clone)]
pub(crate) struct Live {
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

async fn choose(state: &AppState, today: i64) -> Result<(), String> {
    let mut found: Vec<(String, Pick, Setup)> = Vec::new();
    for name in crate::learner_live::shares() {
        let (warm_c, warm_v) = {
            let l = state.learner.read().expect("learner lock");
            (
                l.warm.get(&name).cloned().unwrap_or_default(),
                l.warm_volume.get(&name).cloned().unwrap_or_default(),
            )
        };
        let sym = format!("{name}.NS");
        if let Ok(d) = state.yahoo.intraday(&sym, "1d").await
            && let Some((p, s)) = share_pick(&warm_c, &warm_v, &d.points, today)
        {
            found.push((sym, p, s));
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
    found.sort_by(|a, b| b.1.multiple.total_cmp(&a.1.multiple));
    let mut live = state.flow.write().expect("flow lock");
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
        live.closed = true;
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

pub(crate) fn spawn(state: AppState) {
    if off() {
        return;
    }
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
                // Wait for the learner's warm-up, and only on a trading day.
                let warm = state.learner.read().expect("learner lock").warm_day;
                if warm != Some(today)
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
            let Some(sym) = state.flow.read().expect("flow lock").symbol.clone() else {
                continue;
            };
            crate::watch(&state, &sym);
            if let Some(t) = state.stream.last(&sym) {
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
            if quiet && now - last_bars >= 60 {
                feed_minutes(&state, now).await;
                last_bars = now;
            }
            if m > SQUARE_OFF_BAR {
                feed_minutes(&state, now).await;
                let mut l = state.flow.write().expect("flow lock");
                if let Some(p) = l.last_price {
                    l.rides.iter_mut().for_each(|r| r.close(p));
                }
                l.closed = true;
                l.at = Some(Utc::now());
                let snapshot = l.clone();
                drop(l);
                record(&state, &snapshot);
            }
        }
    });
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
    } else if l.closed || (!l.rides.is_empty() && l.rides.iter().all(|r| r.exit.is_some())) {
        "closed"
    } else if l.rides.iter().any(|r| r.entry.is_some()) {
        "in"
    } else {
        "watching"
    }
}

/// `GET /api/v1/flow`: today's share in play, its trades at each level, and the record.
pub(crate) async fn route(State(state): State<AppState>) -> Json<Value> {
    let l = state.flow.read().expect("flow lock").clone();
    let rows = recorded(&state);
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let status = if off() { "off" } else { status(&l) };
    let levels: Vec<Value> = LEVELS
        .iter()
        .zip(&l.rides)
        .map(|((n, _), r)| {
            // An open trade marked at the last price.
            let now = match (r.entry, r.exit, l.last_price) {
                (Some(e), None, Some(p)) => {
                    Some(r.size * ((if r.long { p / e - 1.0 } else { 1.0 - p / e }) - cost))
                }
                _ => r.result(cost),
            };
            json!({"level": n, "entry": r.entry, "stop": r.stop, "target": r.target, "size": r.size, "exit": r.exit, "result": now})
        })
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
        "fed": {"ticks": l.ticks, "minutes": l.minutes},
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
    let l = state.flow.read().expect("flow lock");
    let days = recorded(state).len();
    let note = if l.note.is_empty() {
        format!("Waiting for 09:20 on a trading day; {days} days recorded.")
    } else {
        format!("{} {days} days recorded.", l.note)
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
