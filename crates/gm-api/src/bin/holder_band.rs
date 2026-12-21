//! Does a no-trade band keep the holder rule's protection with fewer trades? (0.33)
//! `cargo run --release -p gm-api --bin holder_band` reads NSE's daily files (`target/five_star/
//! days`, as `bin/lean_study`) and writes `target/holder_band/results.{md,json}`.
//!
//! Written down in `docs/plans/phase-0.33.md` on 16 Dec 2026 before this ran. Every NSE share
//! that traded ₹1 crore on a typical day (no ETFs) with two years or more of history, 2016–26, and
//! NIFTY 50; the holder rule as `track_record` replays it, with bands of 0, 5, 10, 20 and 30
//! points of exposure. The rule: adopt the largest band whose median worst-fall saving is at least
//! 90% of band 0's and whose median Sharpe is no more than 0.01 lower.
//!
//! **The retest (0.34):** `holder_band --since 2026-12-17` scores only the days after the choice
//! (the rule still warms up on the years before). Fixed on 17 Dec 2026 in
//! `docs/plans/phase-0.34.md`: once there are 120 NSE sessions or more after 16 Dec 2026, switch to
//! a 20% band only if it beats 30% on both median worst-fall saving and median Sharpe; otherwise
//! keep 30%. The weekly validate workflow runs it on Saturdays.
use std::collections::HashMap;

use chrono::NaiveDate;
use gm_domain::analysis::track_record::{Banded, track_record_band_since};
use serde_json::json;

const BANDS: [f64; 5] = [0.0, 0.05, 0.10, 0.20, 0.30];
const CASH: f64 = 0.07;
const MIN_VALUE: f64 = 1e7;
const MIN_DAYS: usize = 500;
/// The retest needs this many NSE sessions after the choice (0.34).
const RETEST_SESSIONS: usize = 120;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return f64::NAN;
    }
    v[v.len() / 2]
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let since: Option<NaiveDate> = args
        .iter()
        .position(|a| a == "--since")
        .and_then(|i| args.get(i + 1))
        .and_then(|d| d.parse().ok());
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    files.sort();
    // Per share: (date, log return, value traded).
    let mut series: HashMap<String, Vec<(NaiveDate, f64, f64)>> = HashMap::new();
    let mut nifty: Vec<(NaiveDate, f64)> = Vec::new();
    for f in &files {
        let Some(date) = f
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        if date < NaiveDate::from_ymd_opt(2016, 1, 1).unwrap_or_default() {
            continue;
        }
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            if let (Some(close), Some(prev), Some(vol)) = (n(4), n(5), n(6))
                && close > 0.0
                && prev > 0.0
            {
                let r = gm_domain::quality::real_move(close, prev);
                if r.is_finite() {
                    series
                        .entry(v[0].to_string())
                        .or_default()
                        .push((date, r, close * vol));
                }
            }
        }
        if let Some(level) = std::fs::read_to_string(f.with_extension("idx"))
            .ok()
            .and_then(|t| gm_integrations::bhavcopy::parse_indices(&t))
            .map(|v| v[0])
        {
            nifty.push((date, level));
        }
    }
    // (name, banded replays per band)
    let mut runs: Vec<(String, Vec<Banded>)> = Vec::new();
    let replay = |dates: &[NaiveDate], r: &[f64]| -> Option<Vec<Banded>> {
        BANDS
            .iter()
            .map(|b| {
                track_record_band_since(
                    dates,
                    r,
                    gm_domain::asset::NSE_SESSIONS_A_YEAR,
                    CASH,
                    *b,
                    since,
                )
            })
            .collect()
    };
    let nifty_r: Vec<(NaiveDate, f64)> = nifty
        .windows(2)
        .filter(|w| w[0].1 > 0.0 && w[1].1 > 0.0)
        .map(|w| (w[1].0, (w[1].1 / w[0].1).ln()))
        .collect();
    let (nd, nr): (Vec<NaiveDate>, Vec<f64>) = nifty_r.into_iter().unzip();
    let nifty_run = replay(&nd, &nr);
    for (sym, rows) in &series {
        if rows.len() < MIN_DAYS || median(rows.iter().map(|x| x.2).collect()) < MIN_VALUE {
            continue;
        }
        let (d, r): (Vec<NaiveDate>, Vec<f64>) = rows.iter().map(|x| (x.0, x.1)).unzip();
        if let Some(b) = replay(&d, &r) {
            runs.push((sym.clone(), b));
        }
    }
    eprintln!("{} shares", runs.len());
    let sessions = since.map(|s| nd.iter().filter(|d| **d >= s).count());
    let mut md = since.map_or(String::new(), |s| {
        format!(
            "Retest: scored only from {s} on ({} NSE sessions so far; the decision needs {RETEST_SESSIONS}).\n\n",
            sessions.unwrap_or(0)
        )
    });
    md += &format!(
        "{} NSE shares (₹1 crore a day, 2016–26) and NIFTY 50; holder rule replayed weekly, 0.125% a change.\n\n| Band | Median worst fall saved | Median Sharpe | Median growth a year | Median trades a year | Median cost a year | NIFTY 50: worst fall saved, Sharpe, trades a year |\n|---|---|---|---|---|---|---|\n",
        runs.len()
    );
    let mut rows = Vec::new();
    let mut saved0 = f64::NAN;
    let mut sharpe0 = f64::NAN;
    let mut adopted = 0.0;
    for (k, band) in BANDS.iter().enumerate() {
        let saved = median(
            runs.iter()
                .map(|(_, b)| b[k].record.app.worst_fall - b[k].record.hold.worst_fall)
                .collect(),
        );
        let sharpe = median(runs.iter().map(|(_, b)| b[k].record.app.sharpe).collect());
        let growth = median(runs.iter().map(|(_, b)| b[k].record.app.growth).collect());
        let trades = median(runs.iter().map(|(_, b)| b[k].trades_a_year).collect());
        let cost = median(runs.iter().map(|(_, b)| b[k].cost_a_year).collect());
        if k == 0 {
            (saved0, sharpe0) = (saved, sharpe);
        }
        let passes = saved >= 0.9 * saved0 && sharpe >= sharpe0 - 0.01;
        if passes {
            adopted = *band;
        }
        let n = nifty_run.as_ref().map(|b| {
            (
                b[k].record.app.worst_fall - b[k].record.hold.worst_fall,
                b[k].record.app.sharpe,
                b[k].trades_a_year,
            )
        });
        md += &format!(
            "| {:.0}% | {:+.1} points | {:.3} | {:+.2}% | {:.1} | {:.3}% | {} |\n",
            band * 100.0,
            saved * 100.0,
            sharpe,
            growth * 100.0,
            trades,
            cost * 100.0,
            n.map_or("–".into(), |(s, sh, t)| format!(
                "{:+.1} points, {sh:.3}, {t:.1}",
                s * 100.0
            )),
        );
        rows.push(json!({"band": band, "worst_fall_saved": saved, "sharpe": sharpe, "growth": growth,
            "trades_a_year": trades, "cost_a_year": cost, "passes": passes,
            "nifty": n.map(|(s, sh, t)| json!({"worst_fall_saved": s, "sharpe": sh, "trades_a_year": t}))}));
    }
    if since.is_some() {
        // 0.34: 20% replaces 30% only if it beats it on both, over enough new sessions.
        let at = |b: f64, k: &str| {
            rows.iter()
                .find(|r| r["band"].as_f64() == Some(b))
                .and_then(|r| r[k].as_f64())
                .unwrap_or(f64::NAN)
        };
        let better = at(0.20, "worst_fall_saved") > at(0.30, "worst_fall_saved")
            && at(0.20, "sharpe") > at(0.30, "sharpe");
        md += &match sessions {
            Some(n) if n >= RETEST_SESSIONS && better => {
                "\nDecision: 20% beat 30% on both; switch to 20%.\n".to_string()
            }
            Some(n) if n >= RETEST_SESSIONS => "\nDecision: keep 30%.\n".to_string(),
            _ => "\nToo few sessions yet; no decision.\n".to_string(),
        };
    } else {
        md += &format!(
            "\nAdopted by the rule written beforehand: a band of {:.0}%.\n",
            adopted * 100.0
        );
    }
    std::fs::create_dir_all("target/holder_band")?;
    std::fs::write(
        "target/holder_band/results.json",
        serde_json::to_string_pretty(
            &json!({"shares": runs.len(), "adopted": adopted, "rows": rows}),
        )?,
    )?;
    std::fs::write("target/holder_band/results.md", &md)?;
    println!("{md}");
    Ok(())
}
