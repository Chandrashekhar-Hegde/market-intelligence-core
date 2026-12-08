//! Is "the chance it closes up today" calibrated? (0.26) `cargo run --release -p gm-api --bin
//! close_odds` (reads `target/day_trade/5m` from `day_trade intraday` and `target/five_star/days`).
//!
//! For each share and session in Yahoo's 5-minute bars (the 300 most traded NSE shares, ~55
//! sessions), at 10:00, 12:00 and 14:00 IST: the chance from `close_range::chance_up_today`
//! (the price then, yesterday's official close, the share's open-to-close swing over the 250
//! sessions before), against whether the official close ended above yesterday's. Scored by the
//! Brier score against a coin (0.5) and against "it stays where it is now" (1 or 0), and by
//! calibration buckets.
use std::collections::HashMap;
use std::path::Path;

use chrono::NaiveDate;
use gm_domain::analysis::close_range::{chance_up_today, open_to_close_vol};

/// (checkpoint, chance, closed up, up at the checkpoint)
type Obs = (usize, f64, bool, bool);

fn main() -> anyhow::Result<()> {
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    files.sort();
    files = files[files.len().saturating_sub(330)..].to_vec();
    // Official bars by share: (date, open, close, prev_close).
    let mut official: HashMap<String, Vec<(NaiveDate, f64, f64, f64)>> = HashMap::new();
    for f in &files {
        let d: NaiveDate = f
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .parse()?;
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if let (Some(o), Some(c), Some(p)) = (n(1), n(4), n(5)) {
                official
                    .entry(v[0].to_string())
                    .or_default()
                    .push((d, o, c, p));
            }
        }
    }
    let ist = chrono::FixedOffset::east_opt(19_800).expect("IST");
    // (checkpoint, chance, closed up, up at the checkpoint)
    let mut obs: Vec<Obs> = Vec::new();
    // (date, z at full spread, closed up) for fitting the spread.
    let mut fit: Vec<(NaiveDate, f64, bool)> = Vec::new();
    for entry in std::fs::read_dir("target/day_trade/5m")? {
        let path = entry?.path();
        let sym = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        let Some(rows) = official.get(&sym) else {
            continue;
        };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path)?)
        else {
            continue;
        };
        let r = &j["chart"]["result"][0];
        let (Some(ts), Some(close)) = (
            r["timestamp"].as_array(),
            r["indicators"]["quote"][0]["close"].as_array(),
        ) else {
            continue;
        };
        let mut by_day: HashMap<NaiveDate, Vec<(u32, f64)>> = HashMap::new();
        for (t, c) in ts.iter().zip(close) {
            let (Some(t), Some(c)) = (t.as_i64(), c.as_f64()) else {
                continue;
            };
            use chrono::Timelike;
            let at = chrono::DateTime::from_timestamp(t, 0)
                .expect("time")
                .with_timezone(&ist);
            by_day
                .entry(at.date_naive())
                .or_default()
                .push((at.hour() * 60 + at.minute(), c));
        }
        for (k, (d, _, close, prev)) in rows.iter().enumerate() {
            let Some(bars) = by_day.get(d) else { continue };
            if k < 250 {
                continue;
            }
            let oc: Vec<(f64, f64)> = rows[k - 250..k].iter().map(|x| (x.1, x.2)).collect();
            let Some(sd) = open_to_close_vol(&oc) else {
                continue;
            };
            for (i, at) in [600u32, 720, 840].into_iter().enumerate() {
                // The last 5-minute close before the checkpoint.
                let Some(&(_, price)) = bars.iter().rfind(|b| b.0 + 5 <= at) else {
                    continue;
                };
                // Yahoo adjusts past bars for later splits; skip days on another scale.
                if (bars.last().map_or(0.0, |b| b.1) / close - 1.0).abs() > 0.01 {
                    continue;
                }
                let elapsed = (at as f64 - 555.0) / 375.0;
                if let Some(p) = chance_up_today(price, *prev, sd, elapsed) {
                    obs.push((i, p, close > prev, price > *prev));
                    use statrs::distribution::{ContinuousCDF, Normal};
                    let z = Normal::standard().inverse_cdf(p.clamp(1e-9, 1.0 - 1e-9));
                    fit.push((*d, z, close > prev));
                }
            }
        }
    }
    println!(
        "| Time | Share-days | Brier (chance) | Brier (a coin) | Brier (stays as now) |\n|---|---|---|---|---|"
    );
    for (i, name) in ["10:00", "12:00", "14:00"].iter().enumerate() {
        let o: Vec<&Obs> = obs.iter().filter(|x| x.0 == i).collect();
        let n = o.len().max(1) as f64;
        let brier = |f: &dyn Fn(&Obs) -> f64| {
            o.iter()
                .map(|x| (f(x) - if x.2 { 1.0 } else { 0.0 }).powi(2))
                .sum::<f64>()
                / n
        };
        println!(
            "| {name} | {} | {:.4} | {:.4} | {:.4} |",
            o.len(),
            brier(&|x| x.1),
            brier(&|_| 0.5),
            brier(&|x| if x.3 { 1.0 } else { 0.0 })
        );
    }
    println!("\n| Said | Share-days | Closed up |\n|---|---|---|");
    for b in 0..10 {
        let (lo, hi) = (b as f64 / 10.0, (b + 1) as f64 / 10.0);
        let o: Vec<_> = obs.iter().filter(|x| x.1 >= lo && x.1 < hi).collect();
        if o.is_empty() {
            continue;
        }
        let up = o.iter().filter(|x| x.2).count() as f64 / o.len() as f64;
        println!(
            "| {:.0}–{:.0}% | {} | {:.1}% |",
            lo * 100.0,
            hi * 100.0,
            o.len(),
            up * 100.0
        );
    }
    // `chance_up_today` already carries `CLOSE_ODDS_SPREAD`, so a refit near k = 1 confirms it.
    // One factor k on the spread (chance = Φ(z / k)), fitted on the first half of the sessions by
    // the Brier score, judged on the second half.
    let mut dates: Vec<NaiveDate> = fit.iter().map(|x| x.0).collect();
    dates.sort();
    let mid = dates[dates.len() / 2];
    let brier = |set: &[&(NaiveDate, f64, bool)], k: f64| {
        use statrs::distribution::{ContinuousCDF, Normal};
        let n = Normal::standard();
        set.iter()
            .map(|x| (n.cdf(x.1 / k) - if x.2 { 1.0 } else { 0.0 }).powi(2))
            .sum::<f64>()
            / set.len().max(1) as f64
    };
    let (train, test): (Vec<_>, Vec<_>) = fit.iter().partition(|x| x.0 < mid);
    let ks: Vec<f64> = (30..=110).map(|k| k as f64 / 100.0).collect();
    let best = ks
        .iter()
        .copied()
        .min_by(|a, b| brier(&train, *a).total_cmp(&brier(&train, *b)))
        .unwrap_or(1.0);
    println!(
        "\nSpread factor fitted on sessions before {mid}: k = {best:.2}. Test Brier: k=1 {:.4}, k={best:.2} {:.4}",
        brier(&test, 1.0),
        brier(&test, best)
    );
    let n = statrs::distribution::Normal::standard();
    println!("\n| Said (k={best:.2}, test half) | Share-days | Closed up |\n|---|---|---|");
    for b in 0..10 {
        use statrs::distribution::ContinuousCDF;
        let (lo, hi) = (b as f64 / 10.0, (b + 1) as f64 / 10.0);
        let o: Vec<_> = test
            .iter()
            .filter(|x| {
                let p = n.cdf(x.1 / best);
                p >= lo && p < hi
            })
            .collect();
        if o.is_empty() {
            continue;
        }
        let up = o.iter().filter(|x| x.2).count() as f64 / o.len() as f64;
        println!(
            "| {:.0}–{:.0}% | {} | {:.1}% |",
            lo * 100.0,
            hi * 100.0,
            o.len(),
            up * 100.0
        );
    }
    let _ = Path::new(".");
    Ok(())
}
