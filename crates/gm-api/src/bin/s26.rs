//! CHART-TO-QUANT §26, run as written there before any result was seen (0.38, #381).
//!
//! `cargo run --release -p gm-api --bin s26 -- a <minutes dir>` (the Upstox cache,
//! `target/upstox/1m`); writes `target/s26/a.md` and `a.json`.
//!
//! **A. Can we say where noise reaches?** At 10:15 each day, for each share, a stop d =
//! σ_T·Φ⁻¹(1 − q/2) for q = 10%, 20%, 30% (the reflection principle), σ_T for 10:15–15:15 from HAR
//! (Corsi 2009) or a constant σ, both fitted only on earlier days and scaled by the share's
//! time-of-day profile. Watched by minute lows/highs (plain formula) and by closes only (the stop
//! moved out by BGK's 0.5826·σ_1m). Scored by year: the share touched against q; the 15:15 close
//! inside a 90% range; Brier on fixed 0.5%, 1%, 2% stops, HAR against the constant.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{Datelike, TimeZone};
use gm_domain::analysis::numeric;
use serde_json::json;
use statrs::distribution::{ContinuousCDF, Normal};

/// IST, seconds east of UTC.
const IST: i64 = 19_800;
/// 10:15 and 15:15 IST, minutes after midnight: the window A forecasts.
const FROM: u32 = 615;
const TO: u32 = 915;
/// HAR is fitted once this many days are behind it; the profile looks back this far.
const MIN_FIT: usize = 60;
const PROFILE_DAYS: usize = 60;
/// Broadie, Glasserman & Kou (1997): −ζ(1/2)/√(2π).
const BGK: f64 = 0.5826;

/// One minute: minute of the IST day and its prices.
#[derive(Clone, Copy)]
struct Min {
    minute: u32,
    high: f64,
    low: f64,
    close: f64,
}

/// One share's sessions: (year, minutes in order).
fn sessions(dir: &Path) -> anyhow::Result<Vec<(i32, Vec<Min>)>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let mut days: BTreeMap<i64, (i32, Vec<Min>)> = BTreeMap::new();
    let tz = chrono::FixedOffset::east_opt(IST as i32).expect("IST");
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
            if v.len() != 6 || v[4] <= 0.0 || v[2] < v[3] {
                continue;
            }
            let t = v[0] as i64;
            let minute = ((t + IST).rem_euclid(86_400) / 60) as u32;
            // 09:15 to 15:29 bars only: the session, not the closing auction's prints.
            if !(555..930).contains(&minute) {
                continue;
            }
            let year = tz.timestamp_opt(t, 0).single().map_or(0, |d| d.year());
            days.entry((t + IST).div_euclid(86_400))
                .or_insert_with(|| (year, Vec::new()))
                .1
                .push(Min {
                    minute,
                    high: v[2],
                    low: v[3],
                    close: v[4],
                });
        }
    }
    Ok(days.into_values().filter(|(_, m)| m.len() > 300).collect())
}

/// Realised variance of the whole day and of the window 10:15–15:15, from log returns over
/// `step` minutes (1 for A; 5 for A2, against microstructure noise).
fn variances(m: &[Min], step: u32) -> (f64, f64) {
    let on_grid: Vec<&Min> = m.iter().filter(|b| (b.minute - 554) % step == 0).collect();
    let (mut all, mut window) = (0.0, 0.0);
    for w in on_grid.windows(2) {
        let r2 = (w[1].close / w[0].close).ln().powi(2);
        all += r2;
        if w[1].minute > FROM && w[1].minute < TO {
            window += r2;
        }
    }
    (all, window)
}

/// Tallies of one cell: forecasts made and touches seen.
#[derive(Default, Clone, Copy)]
struct Tally {
    n: usize,
    hit: usize,
}

fn a(dir: &Path, step: u32, name: &str) -> anyhow::Result<()> {
    let z = Normal::new(0.0, 1.0)?;
    let qs = [0.10, 0.20, 0.30];
    let fixed: [f64; 3] = [0.005, 0.01, 0.02];
    let z90 = z.inverse_cdf(0.95);
    // (year, model, q, side, watch) → tally; (year, model) → close in range; Brier sums.
    let mut touch: BTreeMap<(i32, &str, usize, &str, &str), Tally> = BTreeMap::new();
    let mut range: BTreeMap<(i32, &str), Tally> = BTreeMap::new();
    let mut brier: BTreeMap<(i32, &str), (f64, usize)> = BTreeMap::new();
    // A3: each share-day's largest move against a long and a short, in units of HAR's σ_T.
    let mut excursions: Vec<(i32, f64, f64)> = Vec::new();
    let mut shares: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    shares.sort();
    for (k, share) in shares.iter().enumerate() {
        let days = sessions(share)?;
        let var: Vec<(f64, f64)> = days.iter().map(|(_, m)| variances(m, step)).collect();
        let rv: Vec<f64> = var.iter().map(|v| v.0).collect();
        for d in (22 + MIN_FIT)..days.len() {
            // HAR on days before d only: rv_t on rv_{t−1}, the last 5 and the last 22.
            let har_row = |t: usize| {
                vec![
                    1.0,
                    rv[t - 1],
                    numeric::mean(&rv[t - 5..t]),
                    numeric::mean(&rv[t - 22..t]),
                ]
            };
            let rows: Vec<Vec<f64>> = (22..d).map(har_row).collect();
            let y: Vec<f64> = rv[22..d].to_vec();
            let Some(fit) = numeric::ols(&rows, &y) else {
                continue;
            };
            let x = har_row(d);
            let har = fit.coef.iter().zip(&x).map(|(b, x)| b * x).sum::<f64>();
            let constant = numeric::mean(&rv[..d]);
            let past = &var[d - PROFILE_DAYS..d];
            let profile =
                past.iter().map(|v| v.1).sum::<f64>() / past.iter().map(|v| v.0).sum::<f64>();
            let (year, m) = &days[d];
            let Some(at) = m.iter().position(|b| b.minute == FROM - 1) else {
                continue;
            };
            let entry = m[at].close;
            let window: Vec<&Min> = m[at + 1..].iter().filter(|b| b.minute < TO).collect();
            let Some(last) = window.last() else {
                continue;
            };
            if last.minute != TO - 1 {
                continue;
            }
            let minutes = f64::from(TO - FROM);
            for (model, v) in [("HAR", har), ("constant σ", constant)] {
                if !(v > 0.0) {
                    continue;
                }
                let sigma = (v * profile).sqrt();
                let sigma_1m = sigma / minutes.sqrt();
                if model == "HAR" {
                    let low = window.iter().map(|b| b.low).fold(f64::MAX, f64::min);
                    let high = window.iter().map(|b| b.high).fold(f64::MIN, f64::max);
                    excursions.push((
                        *year,
                        (entry / low).ln().max(0.0) / sigma,
                        (high / entry).ln().max(0.0) / sigma,
                    ));
                }
                for (qi, q) in qs.iter().enumerate() {
                    let dist = sigma * z.inverse_cdf(1.0 - q / 2.0);
                    let shifted = dist + BGK * sigma_1m;
                    let low = entry * (-dist).exp();
                    let high = entry * dist.exp();
                    let (low_c, high_c) = (entry * (-shifted).exp(), entry * shifted.exp());
                    let seen = [
                        ("long", "lows", window.iter().any(|b| b.low <= low)),
                        ("short", "highs", window.iter().any(|b| b.high >= high)),
                        ("long", "closes", window.iter().any(|b| b.close <= low_c)),
                        ("short", "closes", window.iter().any(|b| b.close >= high_c)),
                    ];
                    for (side, watch, hit) in seen {
                        let w = if watch == "closes" {
                            "closes"
                        } else {
                            "lows/highs"
                        };
                        let t = touch.entry((*year, model, qi, side, w)).or_default();
                        t.n += 1;
                        t.hit += usize::from(hit);
                    }
                }
                let r = range.entry((*year, model)).or_default();
                r.n += 1;
                r.hit += usize::from((last.close / entry).ln().abs() <= z90 * sigma);
                let b = brier.entry((*year, model)).or_default();
                for f in fixed {
                    for (dist, hit) in [
                        (
                            -(1.0 - f).ln(),
                            window.iter().any(|x| x.low <= entry * (1.0 - f)),
                        ),
                        (
                            (1.0 + f).ln(),
                            window.iter().any(|x| x.high >= entry * (1.0 + f)),
                        ),
                    ] {
                        let p = (2.0 * z.cdf(-dist / sigma)).min(1.0);
                        b.0 += (p - f64::from(u8::from(hit))).powi(2);
                        b.1 += 1;
                    }
                }
            }
        }
        eprintln!("A {}/{} {}", k + 1, shares.len(), share.display());
    }
    let years: Vec<i32> = range
        .keys()
        .map(|k| k.0)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut md = String::from(
        "## A. Touch chance against q, by year (share-days)\n\n| Model | Watched | Side | q |",
    );
    for y in &years {
        md += &format!(" {y} |");
    }
    md += " Within ±5 points every year |\n|---|---|---|---|";
    md += &"---|".repeat(years.len() + 1);
    md += "\n";
    let mut cells = Vec::new();
    for model in ["HAR", "constant σ"] {
        for w in ["lows/highs", "closes"] {
            for side in ["long", "short"] {
                for (qi, q) in qs.iter().enumerate() {
                    md += &format!("| {model} | {w} | {side} | {:.0}% |", q * 100.0);
                    let mut ok = true;
                    for y in &years {
                        let t = touch
                            .get(&(*y, model, qi, side, w))
                            .copied()
                            .unwrap_or_default();
                        let rate = t.hit as f64 / t.n.max(1) as f64;
                        ok &= (rate - q).abs() <= 0.05;
                        md += &format!(" {:.1}% ({}) |", rate * 100.0, t.n);
                        cells.push(json!({"year": y, "model": model, "watch": w, "side": side, "q": q, "n": t.n, "touched": rate}));
                    }
                    md += if ok { " yes |\n" } else { " no |\n" };
                }
            }
        }
    }
    md += "\n## A. The 15:15 close inside the 90% range, and Brier on fixed stops\n\n| Model | Year | Days | Inside 90% | Brier |\n|---|---|---|---|---|\n";
    let mut other = Vec::new();
    for model in ["HAR", "constant σ"] {
        for y in &years {
            let r = range.get(&(*y, model)).copied().unwrap_or_default();
            let b = brier.get(&(*y, model)).copied().unwrap_or((0.0, 0));
            let inside = r.hit as f64 / r.n.max(1) as f64;
            let score = b.0 / b.1.max(1) as f64;
            md += &format!(
                "| {model} | {y} | {} | {:.1}% | {score:.4} |\n",
                r.n,
                inside * 100.0
            );
            other.push(json!({"year": y, "model": model, "days": r.n, "inside_90": inside, "brier": score}));
        }
    }
    if name == "a3" {
        // k(q): the multiple 2022–23's share-days reached with frequency q (both sides pooled).
        let mut fit: Vec<f64> = excursions
            .iter()
            .filter(|e| e.0 <= 2023)
            .flat_map(|e| [e.1, e.2])
            .collect();
        fit.sort_by(f64::total_cmp);
        md += "\n## A3. The multiple fitted on 2022–23, judged on 2024–26 (lows and highs, both sides)\n\n| q | k(q) fitted | Brownian Φ⁻¹(1 − q/2) |";
        let test_years: Vec<i32> = years.iter().copied().filter(|y| *y >= 2024).collect();
        for y in &test_years {
            md += &format!(" {y} |");
        }
        md += " Within ±5 points every year |\n|---|---|---|";
        md += &"---|".repeat(test_years.len() + 1);
        md += "\n";
        for q in qs {
            let k = numeric::quantile_sorted(&fit, 1.0 - q);
            md += &format!(
                "| {:.0}% | {k:.3} | {:.3} |",
                q * 100.0,
                z.inverse_cdf(1.0 - q / 2.0)
            );
            let mut ok = true;
            for y in &test_years {
                let days: Vec<&(i32, f64, f64)> = excursions.iter().filter(|e| e.0 == *y).collect();
                let hits = days
                    .iter()
                    .map(|e| usize::from(e.1 >= k) + usize::from(e.2 >= k))
                    .sum::<usize>();
                let rate = hits as f64 / (2 * days.len()).max(1) as f64;
                ok &= (rate - q).abs() <= 0.05;
                md += &format!(" {:.1}% |", rate * 100.0);
            }
            md += if ok { " yes |\n" } else { " no |\n" };
        }
    }
    std::fs::create_dir_all("target/s26")?;
    std::fs::write(format!("target/s26/{name}.md"), &md)?;
    std::fs::write(
        format!("target/s26/{name}.json"),
        serde_json::to_string_pretty(&json!({"touch": cells, "range_brier": other}))?,
    )?;
    println!("{md}");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dir = PathBuf::from(args.get(2).map_or("target/upstox/1m", String::as_str));
    match args.get(1).map(String::as_str) {
        Some("a") => a(&dir, 1, "a"),
        Some("a2") => a(&dir, 5, "a2"),
        Some("a3") => a(&dir, 5, "a3"),
        _ => anyhow::bail!("usage: s26 a|a2 [minutes dir]"),
    }
}
