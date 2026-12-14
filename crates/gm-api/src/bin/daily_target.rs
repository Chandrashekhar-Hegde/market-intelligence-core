//! The owner's goal, simulated as stated (CHART-TO-QUANT §23, fixed 14 Dec 2026 before this ran):
//! make about +10% a day by day trading, and stop once it is made.
//! `cargo run --release -p gm-api --bin daily_target` reads the Upstox minutes `bin/indicators
//! upstox` downloaded (`target/upstox/1m`, NSE's 100 most traded shares since January 2022) and
//! writes `target/daily_target/results.{md,json}`; copy the JSON to
//! `crates/gm-api/src/daily_target.json` for the app.
//!
//! Each share is one trader: one account trading it all day with one of §22's rules, on 1- or
//! 5-minute bars, at 1x, 2x or 5x leverage (5x is NSE's intraday most since SEBI's 2021 peak
//! margin rules). The day stops at +10% of the account, or at -5% / -10%.
use std::collections::BTreeMap;
use std::path::PathBuf;

use gm_domain::analysis::structure::{Candle, resample};
use gm_domain::analysis::timeframe::{Prepared, Rule};
use serde_json::{Value, json};

const UP: f64 = 0.10;
const DOWNS: [f64; 2] = [0.05, 0.10];
const LEVERAGE: [f64; 3] = [1.0, 2.0, 5.0];
const START: f64 = 100_000.0;
const YEAR: usize = 250;
const DRAWS: usize = 2_000;
const IST: i64 = 19_800;
const OPEN: i64 = 9 * 3600 + 15 * 60;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// The downloaded minutes of one share, oldest first.
fn load_minutes(dir: &std::path::Path) -> anyhow::Result<Vec<Candle>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let mut minutes = Vec::new();
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
            if v.len() == 6 && v[4] > 0.0 && v[2] >= v[3] {
                minutes.push(Candle {
                    t: v[0] as i64,
                    end: v[0] as i64 + 60,
                    open: v[1],
                    high: v[2],
                    low: v[3],
                    close: v[4],
                });
            }
        }
    }
    Ok(minutes)
}

fn main() -> anyhow::Result<()> {
    let cost = gm_domain::asset::EQUITY_INTRADAY.rate;
    let day = |t: i64| (t + IST).div_euclid(86_400);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir("target/upstox/1m")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    // (rule, bars, leverage, down) → each trader's day returns, every session it traded.
    type Key = (Rule, &'static str, u32, u32);
    let mut all: BTreeMap<Key, Vec<Vec<f64>>> = BTreeMap::new();
    for (k, d) in dirs.iter().enumerate() {
        let minutes = load_minutes(d)?;
        let five = resample(&minutes, |t| (t + IST - OPEN).div_euclid(300));
        for (size, bars) in [("1m", &minutes), ("5m", &five)] {
            if bars.len() < 1000 {
                continue;
            }
            let p = Prepared::of(bars, day);
            // The last bar of each bar's session.
            let mut last = vec![0usize; bars.len()];
            let mut end = bars.len() - 1;
            for i in (0..bars.len()).rev() {
                if i + 1 < bars.len() && p.day[i + 1] != p.day[i] {
                    end = i;
                }
                last[i] = end;
            }
            let mut sessions: Vec<i64> = p.day.clone();
            sessions.dedup();
            for rule in Rule::ALL {
                for lev in LEVERAGE {
                    for down in DOWNS {
                        let traded: BTreeMap<i64, f64> = p
                            .account_days(rule, lev, UP, down, |i| last[i], cost)
                            .into_iter()
                            .collect();
                        // Every session: 0 on a day with no trade.
                        let days: Vec<f64> = sessions
                            .iter()
                            .map(|s| traded.get(s).copied().unwrap_or(0.0))
                            .collect();
                        all.entry((rule, size, lev as u32, (down * 100.0) as u32))
                            .or_default()
                            .push(days);
                    }
                }
            }
        }
        eprintln!("simulated {}/{} ({})", k + 1, dirs.len(), d.display());
    }

    let mut rng = Rng(0x5EED_2026_1214);
    let mut md = String::from(
        "| Rule | Bars | Leverage | Stop the day at | Days at +10% | Average day | Median trader, 5 years | Best of the traders | A year from ₹1 lakh (median) | Chance of falling to half within a year |\n|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows = Vec::new();
    for ((rule, size, lev, down), traders) in &all {
        let pooled: Vec<f64> = traders.iter().flatten().copied().collect();
        if pooled.is_empty() {
            continue;
        }
        let hit = pooled.iter().filter(|r| **r >= UP - 1e-9).count() as f64 / pooled.len() as f64;
        let mean = pooled.iter().sum::<f64>() / pooled.len() as f64;
        let mut ends: Vec<f64> = traders
            .iter()
            .map(|d| d.iter().fold(1.0, |a, r| a * (1.0 + r)))
            .collect();
        ends.sort_by(f64::total_cmp);
        let (median_trader, best) = (ends[ends.len() / 2], ends[ends.len() - 1]);
        // A year of real days drawn at random, many times.
        let (mut years, mut halved) = (Vec::with_capacity(DRAWS), 0usize);
        for _ in 0..DRAWS {
            let (mut a, mut low) = (1.0f64, 1.0f64);
            for _ in 0..YEAR {
                a *= 1.0 + pooled[(rng.next() as usize) % pooled.len()];
                low = low.min(a);
            }
            years.push(a);
            halved += usize::from(low <= 0.5);
        }
        years.sort_by(f64::total_cmp);
        let year = years[DRAWS / 2] * START;
        let p_half = halved as f64 / DRAWS as f64;
        md += &format!(
            "| {} | {size} | {lev}× | +10% or −{down}% | {:.1}% | {:+.2}% | {:.2}× | {:.2}× | ₹{:.0} | {:.0}% |\n",
            rule.label(),
            hit * 100.0,
            mean * 100.0,
            median_trader,
            best,
            year,
            p_half * 100.0
        );
        rows.push(
            json!({"rule": rule.label(), "bars": size, "leverage": lev, "down": down,
            "days": pooled.len(), "traders": traders.len(), "hit_10": hit, "mean_day": mean,
            "median_trader_5y": median_trader, "best_trader_5y": best,
            "year_median_from_1l": year, "chance_halved_in_a_year": p_half}),
        );
    }
    let out: Value = json!({"rules": "CHART-TO-QUANT §23", "up": UP, "start": START, "rows": rows});
    std::fs::create_dir_all("target/daily_target")?;
    std::fs::write(
        "target/daily_target/results.json",
        serde_json::to_string_pretty(&out)?,
    )?;
    std::fs::write("target/daily_target/results.md", &md)?;
    println!("{md}");
    Ok(())
}
