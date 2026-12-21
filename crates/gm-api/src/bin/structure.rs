//! Does the traders' multi-timeframe structure method pay after costs, and beat its placebo?
//! (0.30) `cargo run --release -p gm-api --bin structure` (Yahoo bars cached in `target/`;
//! writes `target/structure/results.{md,json}`; copy the JSON to `crates/gm-api/src/structure.json`).
//!
//! The rules (`gm_domain::analysis::structure`) were fixed in `docs/CHART-TO-QUANT.md` §21 on
//! 12 Dec 2026 before this ran. Pairs on Yahoo's depth: daily→1h (2 years of hourly bars),
//! 4h→15m and 1h→5m (60 days of 5-minute bars). Markets: NSE's 300 most traded, the S&P 500,
//! six currency pairs, gold and silver futures. Each variant (pair × target × management) is
//! scored against a placebo: as many entries at random lower-timeframe bars where the higher
//! timeframe agrees, with the same stop, targets and management.
use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::Datelike;
use gm_domain::analysis::structure::{
    Candle, Higher, Manage, Setup, Side, Swings, follow, resample, setups,
};
use serde_json::{Value, json};

const T_PASS: f64 = 3.0;
const TARGETS: [f64; 3] = [2.0, 3.0, 4.0];
const FX: [&str; 6] = [
    "EURUSD=X", "GBPUSD=X", "JPY=X", "USDINR=X", "EURINR=X", "GBPINR=X",
];
const METALS: [&str; 2] = ["GC=F", "SI=F"];

struct Market {
    name: &'static str,
    /// Seconds to add to UTC for the market's own day.
    offset: i64,
    /// Seconds after local midnight the session opens (4-hour blocks count from it).
    open: i64,
    /// Round-trip costs: intraday pairs, and daily→1h (held overnight).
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

/// Each trade's start time and its result after costs.
type Trades = Vec<(i64, f64)>;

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

/// Every trade of one variant on one instrument: real setups one at a time, and as many placebo
/// entries. Returns (time, result) pairs for each.
#[allow(clippy::too_many_arguments)]
fn run(
    low: &[Candle],
    high: &Higher,
    found: &[Setup],
    m: f64,
    how: Manage,
    cost: f64,
    limit: &dyn Fn(usize) -> usize,
    rng: &mut Rng,
) -> (Trades, Trades) {
    let mut real = Vec::new();
    let mut free_from = 0;
    for s in found {
        if s.i < free_from {
            continue;
        }
        let o = follow(low, s, m, how, limit(s.i), cost);
        real.push((low[s.i].t, o.ret));
        free_from = o.exit_i + 1;
    }
    // Placebo: random bars where the higher timeframe agrees, the stop at the last known swing.
    let sw = Swings::of(low);
    let mut placebo = Vec::new();
    let mut tries = 0;
    while placebo.len() < real.len() && tries < real.len() * 200 {
        tries += 1;
        let k = 1 + (rng.next() as usize) % (low.len().max(2) - 1);
        let Some(h) = high.closed_by(low[k].end) else {
            continue;
        };
        let side = match high.trend[h] {
            gm_domain::analysis::structure::Trend::Up => Side::Long,
            gm_domain::analysis::structure::Trend::Down => Side::Short,
            gm_domain::analysis::structure::Trend::None => continue,
        };
        let known = |v: &[usize]| {
            v.iter()
                .rev()
                .copied()
                .find(|i| i + gm_domain::analysis::structure::SIDE <= k)
        };
        let entry = low[k].close;
        let stop = match side {
            Side::Long => known(&sw.lows).map(|i| low[i].low).filter(|x| *x < entry),
            Side::Short => known(&sw.highs).map(|i| low[i].high).filter(|x| *x > entry),
        };
        let Some(stop) = stop else { continue };
        let s = Setup {
            i: k,
            side,
            entry,
            stop,
        };
        placebo.push((low[k].t, follow(low, &s, m, how, limit(k), cost).ret));
    }
    (real, placebo)
}

fn month(t: i64) -> i64 {
    let d = chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.date_naive())
        .unwrap_or_default();
    d.year() as i64 * 12 + d.month0() as i64
}

/// Mean and t of monthly averages.
fn monthly(v: &[(i64, f64)]) -> (f64, f64, usize) {
    let mut by: BTreeMap<i64, Vec<f64>> = BTreeMap::new();
    for (t, x) in v {
        by.entry(month(*t)).or_default().push(*x);
    }
    let m: Vec<f64> = by
        .values()
        .map(|x| x.iter().sum::<f64>() / x.len() as f64)
        .collect();
    let n = m.len() as f64;
    let mean = m.iter().sum::<f64>() / n.max(1.0);
    let sd = (m.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
    (
        mean,
        if sd > 0.0 && n > 1.0 {
            mean / (sd / n.sqrt())
        } else {
            0.0
        },
        m.len(),
    )
}

fn main() -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let http = reqwest::Client::new();
    let nse = Market {
        name: "NSE",
        offset: 19_800,
        open: 9 * 3600 + 15 * 60,
        cost_intraday: gm_domain::asset::EQUITY_INTRADAY.rate,
        cost_swing: gm_domain::analysis::signals::ROUND_TRIP_COST,
    };
    let us = Market {
        name: "US",
        offset: -18_000,
        open: 9 * 3600 + 30 * 60,
        cost_intraday: gm_domain::asset::US_EQUITY_INTRADAY.rate,
        cost_swing: gm_domain::asset::US_EQUITY_INTRADAY.rate,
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
        offset: 0,
        open: 0,
        cost_intraday: gm_domain::asset::CURRENCY_FUTURES.rate,
        cost_swing: gm_domain::asset::CURRENCY_FUTURES.rate,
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
    for (k, s) in us_syms.iter().enumerate() {
        let h = body("target/structure/us_1h", s, "730d", "1h", &rt, &http);
        let f = body("target/intraday/us", s, "60d", "5m", &rt, &http);
        instruments.push((&us, s.clone(), h, f));
        if k % 100 == 0 {
            eprintln!("US bars {k}/{}", us_syms.len());
        }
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

    // (market, pair, target, management) → (real, placebo) trades.
    type Key = (&'static str, &'static str, u32, &'static str);
    let mut all: BTreeMap<Key, (Trades, Trades)> = BTreeMap::new();
    let mut rng = Rng(0x5EED_2026_1212);
    for (k, (m, sym, h1, m5)) in instruments.iter().enumerate() {
        let hourly = h1.as_deref().map(|b| candles(b, 3600)).unwrap_or_default();
        let five = m5.as_deref().map(|b| candles(b, 300)).unwrap_or_default();
        let day = |t: i64| (t + m.offset).div_euclid(86_400);
        let block4 = |t: i64| (t + m.offset - m.open).div_euclid(4 * 3600);
        let quarter = |t: i64| t.div_euclid(900);
        // (pair, higher, lower, swing?)
        let mut pairs: Vec<(&'static str, Vec<Candle>, Vec<Candle>, bool)> = Vec::new();
        if hourly.len() > 200 {
            pairs.push(("daily→1h", resample(&hourly, day), hourly.clone(), true));
        }
        if five.len() > 500 && hourly.len() > 200 {
            pairs.push((
                "4h→15m",
                resample(&hourly, block4),
                resample(&five, quarter),
                false,
            ));
            pairs.push(("1h→5m", hourly.clone(), five.clone(), false));
        }
        for (pair, hi, lo, swing) in pairs {
            let high = Higher::of(hi);
            let found = setups(&lo, &high);
            if found.is_empty() {
                continue;
            }
            // Out after 5 days (daily→1h) or at the day's last bar (intraday pairs).
            let lo_ref = &lo;
            let limit = move |i: usize| -> usize {
                let start = lo_ref[i].t;
                let mut j = i;
                while j + 1 < lo_ref.len()
                    && if swing {
                        lo_ref[j + 1].t < start + 5 * 86_400
                    } else {
                        day(lo_ref[j + 1].t) == day(start)
                    }
                {
                    j += 1;
                }
                j
            };
            let cost = if swing { m.cost_swing } else { m.cost_intraday };
            for tgt in TARGETS {
                for (how, name) in [
                    (Manage::All, "all at target"),
                    (Manage::HalfAtOne, "half at 1:1"),
                ] {
                    let (r, p) = run(&lo, &high, &found, tgt, how, cost, &limit, &mut rng);
                    let e = all.entry((m.name, pair, tgt as u32, name)).or_default();
                    e.0.extend(r);
                    e.1.extend(p);
                }
            }
        }
        if k % 100 == 0 {
            eprintln!("tested {k}/{} ({sym})", instruments.len());
        }
    }

    // Each variant's Sharpe per trade, for the deflated Sharpe across all variants tried.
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
        "| Market | Pair | Target | Management | Trades | Average after costs | Made money | t (months) | First half | Second half | Placebo | Beats placebo (t) | Deflated Sharpe | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows = Vec::new();
    for ((market, pair, tgt, how), (real, placebo)) in &all {
        if real.len() < 30 {
            continue;
        }
        let (mean, t, months) = monthly(real);
        let mut sorted = real.clone();
        sorted.sort_by_key(|x| x.0);
        let half = sorted.len() / 2;
        let avg = |v: &[(i64, f64)]| v.iter().map(|x| x.1).sum::<f64>() / v.len().max(1) as f64;
        let (a, b) = (avg(&sorted[..half]), avg(&sorted[half..]));
        let pmean = avg(placebo);
        // Monthly difference against the placebo.
        let mut by: BTreeMap<i64, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
        for (t, x) in real {
            by.entry(month(*t)).or_default().0.push(*x);
        }
        for (t, x) in placebo {
            by.entry(month(*t)).or_default().1.push(*x);
        }
        let diffs: Vec<(i64, f64)> = by
            .iter()
            .filter(|(_, (r, p))| !r.is_empty() && !p.is_empty())
            .map(|(m, (r, p))| {
                (
                    *m,
                    r.iter().sum::<f64>() / r.len() as f64 - p.iter().sum::<f64>() / p.len() as f64,
                )
            })
            .collect();
        let dn = diffs.len() as f64;
        let dm = diffs.iter().map(|x| x.1).sum::<f64>() / dn.max(1.0);
        let dsd =
            (diffs.iter().map(|x| (x.1 - dm).powi(2)).sum::<f64>() / (dn - 1.0).max(1.0)).sqrt();
        let dt = if dsd > 0.0 && dn > 1.0 {
            dm / (dsd / dn.sqrt())
        } else {
            0.0
        };
        let win = real.iter().filter(|x| x.1 > 0.0).count() as f64 / real.len() as f64;
        let xs: Vec<f64> = real.iter().map(|x| x.1).collect();
        let n = xs.len() as f64;
        let mu = xs.iter().sum::<f64>() / n;
        let sd = (xs.iter().map(|x| (x - mu).powi(2)).sum::<f64>() / (n - 1.0))
            .sqrt()
            .max(1e-12);
        let skew = xs.iter().map(|x| ((x - mu) / sd).powi(3)).sum::<f64>() / n;
        let kurt = xs.iter().map(|x| ((x - mu) / sd).powi(4)).sum::<f64>() / n;
        let dsr = gm_domain::analysis::setup::deflated_sharpe(
            mu / sd,
            xs.len(),
            skew,
            kurt,
            srs.len(),
            var_sr,
        );
        let pass = t >= T_PASS && a > 0.0 && b > 0.0 && dt >= 2.0 && dsr >= 0.95;
        md += &format!(
            "| {market} | {pair} | 1:{tgt} | {how} | {} | {:+.3}% | {:.0}% | {t:.1} ({months}) | {:+.3}% | {:+.3}% | {:+.3}% | {dt:.1} | {dsr:.2} | {} |\n",
            real.len(),
            mean * 100.0,
            win * 100.0,
            a * 100.0,
            b * 100.0,
            pmean * 100.0,
            if pass { "yes" } else { "no" }
        );
        rows.push(json!({"market": market, "pair": pair, "target": tgt, "management": how, "trades": real.len(),
            "mean": mean, "win": win, "t": t, "months": months, "first_half": a, "second_half": b,
            "placebo": pmean, "beats_placebo_t": dt, "deflated_sharpe": dsr, "passes": pass}));
    }
    let out: Value = json!({"rules": "CHART-TO-QUANT §21", "variants": srs.len(), "t_pass": T_PASS, "rows": rows});
    std::fs::create_dir_all("target/structure")?;
    std::fs::write(
        "target/structure/results.json",
        serde_json::to_string_pretty(&out)?,
    )?;
    std::fs::write("target/structure/results.md", &md)?;
    println!("{md}");
    Ok(())
}
