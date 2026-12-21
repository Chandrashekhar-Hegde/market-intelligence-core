//! Charts vs maths (0.26): does each common chart signal pick better trades on NSE than any day,
//! and than the maths (12-1 momentum, the lean)? `cargo run --release -p gm-api --bin
//! chart_vs_maths` (reads `target/five_star/days`; writes `target/chart_vs_maths/results.md` and
//! `results.json`; copy the JSON to `crates/gm-api/src/chart_vs_maths.json` for the app).
//!
//! - **Universe, point in time:** each day, the shares (no ETFs) that traded ₹1 crore or more on an
//!   average day of the 20 before (`MIN_TRADED_VALUE`); delisted shares kept.
//! - **Prices:** chained from NSE's own previous close, so splits and bonuses are not moves.
//! - **A signal** (`indicators::chart_signals`) is acted on at that day's close and held 1, 5 or
//!   21 sessions. Its **edge** is its return over the average liquid share bought the same day
//!   ("any day"); a sell signal earns its keep when the edge is negative (selling saved money).
//! - **The maths:** the 10% of liquid shares that rose most over the year to a month ago (12-1
//!   momentum), on every day, scored the same way.
//! - **Averaged by month** (a crash month with many signals counts once), and **judged** by a t
//!   from monthly means (days in a month overlap), both halves of the decade
//!   (to 2020, from 2021), and a Bonferroni bar across every signal and horizon tried. An edge
//!   must also beat the round-trip cost (`ROUND_TRIP_COST`) to be worth a trade.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::{screen::MIN_TRADED_VALUE, signals::ROUND_TRIP_COST};
use gm_domain::indicators::{CHART_SIGNALS, chart_signals};
use statrs::distribution::{ContinuousCDF, Normal};

const HOLDS: [usize; 3] = [1, 5, 21];
const LIQUID_DAYS: usize = 20;
/// The second half of the decade starts here.
const SPLIT: (i32, u32, u32) = (2021, 1, 1);
const MOMENTUM_ID: &str = "momentum_top10";

struct Share {
    session: Vec<usize>,
    close: Vec<f64>,
    high: Vec<f64>,
    low: Vec<f64>,
    volume: Vec<f64>,
    value: Vec<f64>,
}

fn main() -> anyhow::Result<()> {
    let out = Path::new("target/chart_vs_maths");
    std::fs::create_dir_all(out)?;
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    files.sort();
    let dates: Vec<NaiveDate> = files
        .iter()
        .filter_map(|f| f.file_stem()?.to_str()?.parse().ok())
        .collect();
    let mut shares: HashMap<String, Share> = HashMap::new();
    for (k, f) in files.iter().enumerate() {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            let (Some(h), Some(l), Some(c), Some(p), Some(vol)) = (n(2), n(3), n(4), n(5), n(6))
            else {
                continue;
            };
            if !(c > 0.0 && p > 0.0 && h > 0.0 && l > 0.0) {
                continue;
            }
            let s = shares.entry(v[0].to_string()).or_insert_with(|| Share {
                session: vec![],
                close: vec![],
                high: vec![],
                low: vec![],
                volume: vec![],
                value: vec![],
            });
            // Chain from NSE's previous close (adjusted for corporate actions); scale the day's
            // high and low the same way.
            let level = s
                .close
                .last()
                .map_or(c, |last| last * gm_domain::quality::real_move(c, p).exp());
            let scale = level / c;
            s.session.push(k);
            s.close.push(level);
            s.high.push(h * scale);
            s.low.push(l * scale);
            s.volume.push(vol);
            s.value.push(c * vol);
        }
    }
    let last = dates.len() - 1;
    // Each share's forward return from every session it is liquid on, by hold.
    // fwd[h][session] = list of (share id, return)
    let mut liquid: Vec<Vec<(usize, [f64; 3], f64)>> = vec![vec![]; dates.len()]; // (share, fwd per hold, momentum)
    let mut events: Vec<(usize, usize, usize)> = Vec::new(); // (signal, share, session)
    let names: Vec<&String> = shares.keys().collect();
    for (id, name) in names.iter().enumerate() {
        let s = &shares[*name];
        let n = s.close.len();
        if n < 260 {
            continue;
        }
        let mut is_liquid = vec![false; n];
        for i in LIQUID_DAYS..n {
            // Consecutive sessions only: a gap means the share was suspended.
            let span = s.session[i] - s.session[i - LIQUID_DAYS];
            let avg = s.value[i - LIQUID_DAYS..i].iter().sum::<f64>() / LIQUID_DAYS as f64;
            is_liquid[i] = span == LIQUID_DAYS && avg >= MIN_TRADED_VALUE;
            if !is_liquid[i] {
                continue;
            }
            let mut fwd = [f64::NAN; 3];
            for (h, hold) in HOLDS.iter().enumerate() {
                // ponytail: a share that stops trading inside the hold is left out; in NSE's daily
                // files a rename looks the same as a failure. Fine for ₹1 crore-a-day shares.
                if i + hold < n && s.session[i + hold] == s.session[i] + hold {
                    fwd[h] = s.close[i + hold] / s.close[i] - 1.0;
                }
            }
            let mom = if i >= gm_domain::analysis::lean::MOMENTUM_DAYS {
                s.close[i - gm_domain::analysis::lean::SKIP_DAYS]
                    / s.close[i - gm_domain::analysis::lean::MOMENTUM_DAYS]
                    - 1.0
            } else {
                f64::NAN
            };
            liquid[s.session[i]].push((id, fwd, mom));
        }
        for (i, k) in chart_signals(&s.close, &s.high, &s.low, &s.volume) {
            if is_liquid[i] {
                events.push((k, id, s.session[i]));
            }
        }
    }
    // Any day: the average liquid share's forward return per session and hold.
    let any: Vec<[f64; 3]> = liquid
        .iter()
        .map(|rows| {
            let mut m = [f64::NAN; 3];
            for (h, slot) in m.iter_mut().enumerate() {
                let v: Vec<f64> = rows
                    .iter()
                    .map(|r| r.1[h])
                    .filter(|x| x.is_finite())
                    .collect();
                if v.len() >= 50 {
                    *slot = v.iter().sum::<f64>() / v.len() as f64;
                }
            }
            m
        })
        .collect();
    let fwd_of: HashMap<(usize, usize), [f64; 3]> = liquid
        .iter()
        .enumerate()
        .flat_map(|(t, rows)| rows.iter().map(move |r| ((r.0, t), r.1)))
        .collect();
    // The maths: momentum top 10% each session.
    let momentum_id = CHART_SIGNALS.len();
    for (t, rows) in liquid.iter().enumerate() {
        let mut m: Vec<(usize, f64)> = rows
            .iter()
            .filter(|r| r.2.is_finite())
            .map(|r| (r.0, r.2))
            .collect();
        if m.len() < 100 {
            continue;
        }
        m.sort_by(|a, b| b.1.total_cmp(&a.1));
        for (id, _) in m.iter().take(m.len() / 10) {
            events.push((momentum_id, *id, t));
        }
    }
    let split = NaiveDate::from_ymd_opt(SPLIT.0, SPLIT.1, SPLIT.2).expect("date");
    let tests = (CHART_SIGNALS.len() + 1) * HOLDS.len();
    let bar = Normal::standard().inverse_cdf(1.0 - 0.025 / tests as f64);
    let mut rows = Vec::new();
    for k in 0..=CHART_SIGNALS.len() {
        let (id, words, side) = CHART_SIGNALS.get(k).copied().unwrap_or((
            MOMENTUM_ID,
            "Among the 10% that rose most over the year to a month ago (the maths)",
            1,
        ));
        let mine: Vec<&(usize, usize, usize)> = events.iter().filter(|e| e.0 == k).collect();
        let mut by_hold = Vec::new();
        for h in 0..HOLDS.len() {
            // (session, raw, edge)
            let obs: Vec<(usize, f64, f64)> = mine
                .iter()
                .filter_map(|e| {
                    let r = fwd_of.get(&(e.1, e.2))?[h];
                    let a = any[e.2][h];
                    (r.is_finite() && a.is_finite()).then_some((e.2, r, r - a))
                })
                .collect();
            let n = obs.len();
            if n < 30 {
                by_hold.push(serde_json::json!({"hold": HOLDS[h], "n": n}));
                continue;
            }
            let mut months: BTreeMap<(i32, u32), Vec<f64>> = BTreeMap::new();
            for o in &obs {
                let d = dates[o.0];
                months.entry((d.year(), d.month())).or_default().push(o.2);
            }
            let mm: Vec<f64> = months
                .values()
                .map(|v| v.iter().sum::<f64>() / v.len() as f64)
                .collect();
            let mean = mm.iter().sum::<f64>() / mm.len() as f64;
            let sd = (mm.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
                / (mm.len().max(2) - 1) as f64)
                .sqrt();
            let t = if sd > 0.0 {
                mean / (sd / (mm.len() as f64).sqrt())
            } else {
                0.0
            };
            // Every average is over months, as the t is, so a crash month with many signals
            // counts once.
            let half = |early: bool| {
                let v: Vec<f64> = months
                    .iter()
                    .filter(|((y, m), _)| {
                        (NaiveDate::from_ymd_opt(*y, *m, 1).expect("month") < split) == early
                    })
                    .map(|(_, v)| v.iter().sum::<f64>() / v.len() as f64)
                    .collect();
                (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
            };
            let edge = mean;
            let raw = obs.iter().map(|o| o.1).sum::<f64>() / n as f64;
            let rose = obs.iter().filter(|o| o.1 > ROUND_TRIP_COST).count() as f64 / n as f64;
            let (a, b) = (half(true), half(false));
            // Works the way it is read: a buy signal beats any day, a sell signal trails it.
            // Holds the way it is read (+1) or, just as surely, the opposite way (-1).
            let holds = |way: f64| {
                way * side as f64 * t >= bar
                    && a.zip(b).is_some_and(|(a, b)| {
                        way * a * side as f64 > 0.0 && way * b * side as f64 > 0.0
                    })
                    && edge.abs() >= ROUND_TRIP_COST
            };
            let (right_way, backwards) = (holds(1.0), holds(-1.0));
            by_hold.push(serde_json::json!({
                "hold": HOLDS[h], "n": n, "months": mm.len(), "edge": edge, "raw": raw,
                "rose_after_costs": rose, "t": t, "early": a, "late": b, "passes": right_way, "backwards": backwards,
            }));
        }
        rows.push(serde_json::json!({"id": id, "words": words, "side": side, "holds": by_hold}));
    }
    let json = serde_json::json!({
        "from": dates.first(), "to": dates.get(last), "shares": names.len(),
        "tests": tests, "bar_t": bar, "cost": ROUND_TRIP_COST,
        "lean": "bin/lean_study: shares the lean calls Buy now beat the average share by 0.84% a month (t 2.9); Avoid trailed by 1.00% (t -5.6).",
        "signals": rows,
    });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&json)?,
    )?;
    let mut md = format!(
        "# Charts vs maths on NSE, {} to {}\n\nEdge = return over the average liquid share bought the same day. A buy signal should be above 0, a sell signal below. Bar: |t| ≥ {bar:.2} (Bonferroni over {tests} tests), the same sign in both halves, and an edge of at least the {:.2}% round-trip cost.\n\n| Signal | Read as | Hold | Times | Edge | t | To 2020 | From 2021 | Rose after costs | Passes |\n|---|---|---|---|---|---|---|---|---|---|\n",
        dates[0],
        dates[last],
        ROUND_TRIP_COST * 100.0
    );
    let pct = |v: &serde_json::Value| {
        v.as_f64()
            .map_or("–".into(), |x| format!("{:+.2}%", x * 100.0))
    };
    for r in &rows {
        for h in r["holds"].as_array().into_iter().flatten() {
            md += &format!(
                "| {} | {} | {} | {} | {} | {:.1} | {} | {} | {} | {} |\n",
                r["words"].as_str().unwrap_or(""),
                if r["side"] == 1 { "buy" } else { "sell" },
                h["hold"],
                h["n"],
                pct(&h["edge"]),
                h["t"].as_f64().unwrap_or(0.0),
                pct(&h["early"]),
                pct(&h["late"]),
                h["rose_after_costs"]
                    .as_f64()
                    .map_or("–".into(), |x| format!("{:.0}%", x * 100.0)),
                if h["passes"] == true {
                    "yes"
                } else if h["backwards"] == true {
                    "the other way"
                } else {
                    "no"
                }
            );
        }
    }
    std::fs::write(out.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
