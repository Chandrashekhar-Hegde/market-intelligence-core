//! Do the classic day-trading rules pay after costs on any bar size? (0.31)
//! `cargo run --release -p gm-api --bin indicators` (reads the Yahoo bars `bin/structure` and
//! `bin/day_trade` cached in `target/`, fetching any missing; writes
//! `target/indicators/results.{md,json}`; copy the JSON to `crates/gm-api/src/indicators.json`).
//!
//! The rules (`gm_domain::analysis::timeframe`) were fixed in `docs/CHART-TO-QUANT.md` §22 on
//! 13 Dec 2026 before this ran. Bar sizes on Yahoo's depth: 5, 15 and 30 minutes from 60 days of
//! 5-minute bars (out by the session's close); 1 and 4 hours from 2 years of hourly bars (out
//! after five days). Every variant (market × bar size × rule × side) is scored against a
//! placebo: for each real trade, an entry at a random bar where the trend filter allows the same
//! side, held as many bars with the same stop.
use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::Datelike;
use gm_domain::analysis::structure::{Candle, Side, resample};
use gm_domain::analysis::timeframe::{Prepared, Rule};
use serde_json::{Value, json};

const T_PASS: f64 = 3.0;
const FX: [&str; 6] = [
    "EURUSD=X", "GBPUSD=X", "JPY=X", "USDINR=X", "EURINR=X", "GBPINR=X",
];
const METALS: [&str; 2] = ["GC=F", "SI=F"];

struct Market {
    name: &'static str,
    /// Seconds to add to UTC for the market's own day.
    offset: i64,
    /// Seconds after local midnight the session opens (30-minute and 4-hour blocks count from it).
    open: i64,
    /// Round-trip costs: out the same day, and held overnight.
    cost_intraday: f64,
    cost_swing: f64,
}

/// Raw Yahoo chart: the cache, or fetched once.
fn body(
    dir: &str,
    sym: &str,
    range: &str,
    interval: &str,
    rt: &tokio::runtime::Runtime,
    http: &reqwest::Client,
) -> Option<String> {
    let file = PathBuf::from(format!("{dir}/{}.json", sym.replace(['^', '='], "_")));
    if let Ok(b) = std::fs::read_to_string(&file) {
        return Some(b);
    }
    let url = format!(
        "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?range={range}&interval={interval}"
    );
    let b = rt
        .block_on(async {
            http.get(&url)
                .header("user-agent", "Mozilla/5.0")
                .send()
                .await?
                .text()
                .await
        })
        .ok()?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&file, &b).ok()?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    Some(b)
}

fn candles(body: &str, secs: i64) -> Vec<Candle> {
    let Ok(d) = gm_integrations::yahoo::parse_intraday(body, "5m", chrono::Utc::now()) else {
        return Vec::new();
    };
    d.points
        .iter()
        .filter(|p| p.close > 0.0 && p.high >= p.low)
        .map(|p| Candle {
            t: p.t,
            end: p.t + secs,
            open: p.open,
            high: p.high,
            low: p.low,
            close: p.close,
        })
        .collect()
}

/// A tiny seeded generator for the placebo (reproducible, no dependency).
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// Each trade's period (day or month) and its result after costs.
type Trades = Vec<(i64, f64)>;

/// Mean of per-period averages and its t.
fn by_period(v: &[(i64, f64)]) -> (f64, usize) {
    let mut by: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for (p, x) in v {
        by.entry(*p).or_default().push(*x);
    }
    let m: Vec<f64> = by
        .values()
        .map(|x| x.iter().sum::<f64>() / x.len() as f64)
        .collect();
    (t_of(&m), m.len())
}

fn t_of(m: &[f64]) -> f64 {
    let n = m.len() as f64;
    let mean = m.iter().sum::<f64>() / n.max(1.0);
    let sd = (m.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
    if sd > 0.0 && n > 1.0 {
        mean / (sd / n.sqrt())
    } else {
        0.0
    }
}

fn main() -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let http = reqwest::Client::new();
    let nse = Market {
        name: "NSE",
        offset: 19_800,
        open: 9 * 3600 + 15 * 60,
        cost_intraday: gm_domain::asset::EQUITY_INTRADAY.rate,
        cost_swing: 0.0025,
    };
    let us = Market {
        name: "US",
        offset: -18_000,
        open: 9 * 3600 + 30 * 60,
        cost_intraday: 0.0002,
        cost_swing: 0.0002,
    };
    let fx = Market {
        name: "FX",
        offset: 0,
        open: 0,
        cost_intraday: gm_domain::asset::CURRENCY_FUTURES.rate,
        cost_swing: gm_domain::asset::CURRENCY_FUTURES.rate,
    };
    let metals = Market {
        name: "Metals",
        ..fx
    };

    // (market, symbol, hourly body, 5-minute body)
    let mut instruments: Vec<(&Market, String, Option<String>, Option<String>)> = Vec::new();
    let mut nse_syms: Vec<String> = std::fs::read_dir("target/day_trade/1h")?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.path()
                .file_stem()
                .and_then(|s| s.to_str())
                .map(String::from)
        })
        .collect();
    nse_syms.sort();
    for s in &nse_syms {
        let h = std::fs::read_to_string(format!("target/day_trade/1h/{s}.json")).ok();
        let f = std::fs::read_to_string(format!("target/day_trade/5m/{s}.json")).ok();
        instruments.push((&nse, format!("{s}.NS"), h, f));
    }
    let us_syms: Vec<String> = include_str!("../index_members/us.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split('\t').next().map(String::from))
        .collect();
    for s in &us_syms {
        let h = body("target/structure/us_1h", s, "730d", "1h", &rt, &http);
        let f = body("target/intraday/us", s, "60d", "5m", &rt, &http);
        instruments.push((&us, s.clone(), h, f));
    }
    for s in FX {
        let h = body("target/structure/fx_1h", s, "730d", "1h", &rt, &http);
        let f = body("target/intraday/fx", s, "60d", "5m", &rt, &http);
        instruments.push((&fx, s.to_string(), h, f));
    }
    for s in METALS {
        let h = body("target/structure/fx_1h", s, "730d", "1h", &rt, &http);
        let f = body("target/structure/metals_5m", s, "60d", "5m", &rt, &http);
        instruments.push((&metals, s.to_string(), h, f));
    }

    // (market, bar size, rule, side) → (real, placebo).
    type Key = (&'static str, &'static str, Rule, &'static str);
    let mut all: BTreeMap<Key, (Trades, Trades)> = BTreeMap::new();
    let mut rng = Rng(0x5EED_2026_1213);
    for (k, (m, sym, h1, m5)) in instruments.iter().enumerate() {
        let hourly = h1.as_deref().map(|b| candles(b, 3600)).unwrap_or_default();
        let five = m5.as_deref().map(|b| candles(b, 300)).unwrap_or_default();
        let day = |t: i64| (t + m.offset).div_euclid(86_400);
        let from_open = |secs: i64| move |t: i64| (t + m.offset - m.open).div_euclid(secs);
        let month = |t: i64| {
            let d = chrono::DateTime::from_timestamp(t, 0)
                .map(|d| d.date_naive())
                .unwrap_or_default();
            d.year() as i64 * 12 + d.month0() as i64
        };
        // (bar size, bars, intraday?)
        let mut sizes: Vec<(&'static str, Vec<Candle>, bool)> = Vec::new();
        if five.len() > 500 {
            sizes.push(("15m", resample(&five, |t| t.div_euclid(900)), true));
            sizes.push(("30m", resample(&five, from_open(1800)), true));
            sizes.push(("5m", five, true));
        }
        if hourly.len() > 500 {
            sizes.push(("4h", resample(&hourly, from_open(4 * 3600)), false));
            sizes.push(("1h", hourly, false));
        }
        for (size, bars, intraday) in &sizes {
            let p = Prepared::of(bars, day);
            let limit = |i: usize| -> usize {
                let mut j = i;
                while j + 1 < bars.len()
                    && if *intraday {
                        p.day[j + 1] == p.day[i]
                    } else {
                        bars[j + 1].t < bars[i].t + 5 * 86_400
                    }
                {
                    j += 1;
                }
                j
            };
            let cost = if *intraday {
                m.cost_intraday
            } else {
                m.cost_swing
            };
            let period = |t: i64| if *intraday { day(t) } else { month(t) };
            for rule in Rule::ALL {
                for tr in p.trades(rule, limit, cost) {
                    let side = if tr.side == Side::Long {
                        "buy"
                    } else {
                        "sell short"
                    };
                    let e = all.entry((m.name, size, rule, side)).or_default();
                    e.0.push((period(bars[tr.i].t), tr.ret));
                    // Its placebo: a random bar allowing the same side, held as long.
                    for _ in 0..200 {
                        let r = 1 + (rng.next() as usize) % (bars.len() - 1);
                        if p.allowed(r) != Some(tr.side) {
                            continue;
                        }
                        if let Some(x) = p.placebo(r, tr.exit_i - tr.i, limit(r), cost) {
                            e.1.push((period(bars[r].t), x));
                            break;
                        }
                    }
                }
            }
        }
        if k % 100 == 0 {
            eprintln!("tested {k}/{} ({sym})", instruments.len());
        }
    }

    let sharpe = |v: &[(i64, f64)]| {
        let n = v.len() as f64;
        let m = v.iter().map(|x| x.1).sum::<f64>() / n.max(1.0);
        let sd = (v.iter().map(|x| (x.1 - m).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
        if sd > 0.0 { m / sd } else { 0.0 }
    };
    let srs: Vec<f64> = all.values().map(|(r, _)| sharpe(r)).collect();
    let mean_sr = srs.iter().sum::<f64>() / srs.len().max(1) as f64;
    let var_sr =
        srs.iter().map(|s| (s - mean_sr).powi(2)).sum::<f64>() / (srs.len().max(2) - 1) as f64;
    let mut md = String::from(
        "| Market | Bars | Rule | Side | Trades | Average after costs | Made money | t (periods) | First half | Second half | Placebo | Beats placebo (t) | Deflated Sharpe | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows = Vec::new();
    for ((market, size, rule, side), (real, placebo)) in &all {
        if real.len() < 30 {
            continue;
        }
        let avg = |v: &[(i64, f64)]| v.iter().map(|x| x.1).sum::<f64>() / v.len().max(1) as f64;
        let mean = avg(real);
        let (t, periods) = by_period(real);
        let mut sorted = real.clone();
        sorted.sort_by_key(|x| x.0);
        let half = sorted.len() / 2;
        let (a, b) = (avg(&sorted[..half]), avg(&sorted[half..]));
        let pmean = avg(placebo);
        let mut by: BTreeMap<i64, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
        for (p, x) in real {
            by.entry(*p).or_default().0.push(*x);
        }
        for (p, x) in placebo {
            by.entry(*p).or_default().1.push(*x);
        }
        let diffs: Vec<f64> = by
            .values()
            .filter(|(r, p)| !r.is_empty() && !p.is_empty())
            .map(|(r, p)| {
                r.iter().sum::<f64>() / r.len() as f64 - p.iter().sum::<f64>() / p.len() as f64
            })
            .collect();
        let dt = t_of(&diffs);
        let win = real.iter().filter(|x| x.1 > 0.0).count() as f64 / real.len() as f64;
        let xs: Vec<f64> = real.iter().map(|x| x.1).collect();
        let n = xs.len() as f64;
        let sd = (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0))
            .sqrt()
            .max(1e-12);
        let skew = xs.iter().map(|x| ((x - mean) / sd).powi(3)).sum::<f64>() / n;
        let kurt = xs.iter().map(|x| ((x - mean) / sd).powi(4)).sum::<f64>() / n;
        let dsr = gm_domain::analysis::setup::deflated_sharpe(
            mean / sd,
            xs.len(),
            skew,
            kurt,
            srs.len(),
            var_sr,
        );
        let pass = t >= T_PASS && a > 0.0 && b > 0.0 && dt >= 2.0 && dsr >= 0.95;
        md += &format!(
            "| {market} | {size} | {} | {side} | {} | {:+.3}% | {:.0}% | {t:.1} ({periods}) | {:+.3}% | {:+.3}% | {:+.3}% | {dt:.1} | {dsr:.2} | {} |\n",
            rule.label(),
            real.len(),
            mean * 100.0,
            win * 100.0,
            a * 100.0,
            b * 100.0,
            pmean * 100.0,
            if pass { "yes" } else { "no" }
        );
        rows.push(
            json!({"market": market, "bars": size, "rule": rule.label(), "side": side,
            "trades": real.len(), "mean": mean, "win": win, "t": t, "periods": periods,
            "first_half": a, "second_half": b, "placebo": pmean, "beats_placebo_t": dt,
            "deflated_sharpe": dsr, "passes": pass}),
        );
    }
    let out: Value = json!({"rules": "CHART-TO-QUANT §22", "variants": srs.len(), "t_pass": T_PASS, "rows": rows});
    std::fs::create_dir_all("target/indicators")?;
    std::fs::write(
        "target/indicators/results.json",
        serde_json::to_string_pretty(&out)?,
    )?;
    std::fs::write("target/indicators/results.md", &md)?;
    println!("{md}");
    Ok(())
}
