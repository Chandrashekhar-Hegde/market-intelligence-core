//! Do the classic day-trading rules pay after costs on any bar size? (0.31)
//! - `cargo run --release -p gm-api --bin indicators`: Yahoo's depth. 5, 15 and 30 minutes from
//!   60 days of 5-minute bars (out by the session's close); 1 and 4 hours from 2 years of hourly
//!   bars (out after five days). NSE's 300 most traded, the S&P 500, six currency pairs, gold and
//!   silver (bars cached in `target/` by `bin/structure` and `bin/day_trade`, any missing
//!   fetched). Writes `target/indicators/results.{md,json}`.
//! - `... --bin indicators upstox` (needs `GM_UPSTOX_TOKEN`): NSE's 100 most traded shares on
//!   Upstox's 1-minute bars since January 2022, and every bar size built from them (1, 5, 15 and
//!   30 minutes out by the close; 1 and 4 hours out after five days). Downloads a month a call,
//!   about one call a second, into `target/upstox/1m/` (resumable). Writes
//!   `target/indicators/upstox.{md,json}`.
//!
//! Copy the rows of both into `crates/gm-api/src/indicators.json` for the app.
//!
//! The rules (`gm_domain::analysis::timeframe`) were fixed in `docs/CHART-TO-QUANT.md` §22 on
//! 13 Dec 2026 before either ran. Every variant (market × bar size × rule × side) is scored
//! against a placebo: for each real trade, an entry at a random bar where the trend filter allows
//! the same side, held as many bars with the same stop.
use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::structure::{Candle, Side, resample};
use gm_domain::analysis::timeframe::{Prepared, Rule};
use serde_json::{Value, json};

const T_PASS: f64 = 3.0;
const FX: [&str; 6] = [
    "EURUSD=X", "GBPUSD=X", "JPY=X", "USDINR=X", "EURINR=X", "GBPINR=X",
];
const METALS: [&str; 2] = ["GC=F", "SI=F"];
/// Variants the Yahoo run tried (13 Dec 2026), counted again when the Upstox run is deflated.
const YAHOO_VARIANTS: usize = 270;

struct Market {
    name: &'static str,
    /// Seconds to add to UTC for the market's own day.
    offset: i64,
    /// Seconds after local midnight the session opens (blocks of 30 minutes and up count from it).
    open: i64,
    /// Round-trip costs: out the same day, and held overnight.
    cost_intraday: f64,
    cost_swing: f64,
}

const NSE: Market = Market {
    name: "NSE",
    offset: 19_800,
    open: 9 * 3600 + 15 * 60,
    cost_intraday: gm_domain::asset::EQUITY_INTRADAY.rate,
    cost_swing: gm_domain::analysis::signals::ROUND_TRIP_COST,
};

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
/// (market, bar size, rule, side) → (real, placebo).
type Key = (&'static str, &'static str, Rule, &'static str);
type All = BTreeMap<Key, (Trades, Trades)>;
/// (bar size, bars, out the same day?)
type Sizes = Vec<(&'static str, Vec<Candle>, bool)>;

/// t of per-period averages, and how many periods.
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

fn month(t: i64) -> i64 {
    let d = chrono::DateTime::from_timestamp(t, 0)
        .map(|d| d.date_naive())
        .unwrap_or_default();
    d.year() as i64 * 12 + d.month0() as i64
}

/// Every rule on every bar size of one instrument, with a placebo trade for each real one.
fn test_sizes(market: &'static str, m: &Market, sizes: &Sizes, all: &mut All, rng: &mut Rng) {
    let day = |t: i64| (t + m.offset).div_euclid(86_400);
    for (size, bars, intraday) in sizes {
        if bars.len() < 2 {
            continue;
        }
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
                let e = all.entry((market, size, rule, side)).or_default();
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
}

/// Scores every variant and writes `target/indicators/{name}.{md,json}`. `prior` variants tried
/// elsewhere count towards the deflated Sharpe.
fn write(all: &All, prior: usize, name: &str) -> anyhow::Result<()> {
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
    let trials = srs.len() + prior;
    let mut md = String::from(
        "| Market | Bars | Rule | Side | Trades | Average after costs | Made money | t (periods) | First half | Second half | Placebo | Beats placebo (t) | Deflated Sharpe | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows = Vec::new();
    for ((market, size, rule, side), (real, placebo)) in all {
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
            trials,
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
    let out: Value = json!({"rules": "CHART-TO-QUANT §22", "variants": srs.len(), "trials": trials, "t_pass": T_PASS, "rows": rows});
    std::fs::create_dir_all("target/indicators")?;
    std::fs::write(
        format!("target/indicators/{name}.json"),
        serde_json::to_string_pretty(&out)?,
    )?;
    std::fs::write(format!("target/indicators/{name}.md"), &md)?;
    println!("{md}");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("upstox") => return upstox(),
        Some("gap-check") => return gap_check(),
        _ => {}
    }
    let rt = tokio::runtime::Runtime::new()?;
    let http = reqwest::Client::new();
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
        instruments.push((&NSE, format!("{s}.NS"), h, f));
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

    let mut all = All::new();
    let mut rng = Rng(0x5EED_2026_1213);
    for (k, (m, sym, h1, m5)) in instruments.iter().enumerate() {
        let hourly = h1.as_deref().map(|b| candles(b, 3600)).unwrap_or_default();
        let five = m5.as_deref().map(|b| candles(b, 300)).unwrap_or_default();
        let from_open = |secs: i64| move |t: i64| (t + m.offset - m.open).div_euclid(secs);
        let mut sizes = Sizes::new();
        if five.len() > 500 {
            sizes.push(("15m", resample(&five, |t| t.div_euclid(900)), true));
            sizes.push(("30m", resample(&five, from_open(1800)), true));
            sizes.push(("5m", five, true));
        }
        if hourly.len() > 500 {
            sizes.push(("4h", resample(&hourly, from_open(4 * 3600)), false));
            sizes.push(("1h", hourly, false));
        }
        test_sizes(m.name, m, &sizes, &mut all, &mut rng);
        if k % 100 == 0 {
            eprintln!("tested {k}/{} ({sym})", instruments.len());
        }
    }
    write(&all, 0, "results")
}

/// NSE's 100 most traded shares on Upstox's 1-minute bars since January 2022.
fn upstox() -> anyhow::Result<()> {
    use gm_integrations::upstox::{INSTRUMENTS, Upstox, instrument_keys_gz};
    const TOP: usize = 100;
    const FIRST: (i32, u32) = (2022, 1);
    let up = Upstox::from_env().ok_or_else(|| anyhow::anyhow!("GM_UPSTOX_TOKEN is not set"))?;
    let rt = tokio::runtime::Runtime::new()?;
    let dir = PathBuf::from("target/upstox");
    std::fs::create_dir_all(dir.join("1m"))?;

    // Symbol → instrument key, from Upstox's file (kept for a day).
    let gz_file = dir.join("NSE.json.gz");
    let fresh = std::fs::metadata(&gz_file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() < 86_400));
    if !fresh {
        // The CDN answers a client without a user agent with an HTML error page.
        let bytes = rt.block_on(async {
            reqwest::Client::new()
                .get(INSTRUMENTS)
                .header("user-agent", "Mozilla/5.0")
                .send()
                .await?
                .bytes()
                .await
        })?;
        instrument_keys_gz(&bytes)?; // kept only when it reads
        std::fs::write(&gz_file, &bytes)?;
    }
    let keys = instrument_keys_gz(&std::fs::read(&gz_file)?)?;

    // The most traded since 2022, from NSE's daily files (`bin/five_star` keeps them). Ranked over
    // the whole period, not the last weeks, to soften picking today's winners; shares listed today
    // are still favoured (survivorship), which the write-up says.
    let mut value: BTreeMap<String, f64> = BTreeMap::new();
    let mut last_day = NaiveDate::MIN;
    for e in std::fs::read_dir("target/five_star/days")?.filter_map(|e| e.ok()) {
        let p = e.path();
        let Some(date) = p
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        if date < NaiveDate::from_ymd_opt(FIRST.0, FIRST.1, 1).unwrap_or_default() {
            continue;
        }
        last_day = last_day.max(date);
        for line in std::fs::read_to_string(&p)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            if let (Some(close), Some(vol)) = (n(4), n(6)) {
                *value.entry(v[0].to_string()).or_default() += close * vol;
            }
        }
    }
    let mut ranked: Vec<(String, f64)> = value
        .into_iter()
        .filter(|(s, _)| keys.contains_key(s))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let top: Vec<String> = ranked.into_iter().take(TOP).map(|x| x.0).collect();
    let end = chrono::Local::now()
        .date_naive()
        .pred_opt()
        .unwrap_or(last_day);
    eprintln!("{} shares, January 2022 to {end}", top.len());

    // Download: a month a call, kept per month; the current month is fetched again each run.
    let mut months = Vec::new();
    let (mut y, mut mo) = FIRST;
    while NaiveDate::from_ymd_opt(y, mo, 1).is_some_and(|d| d <= end) {
        months.push((y, mo));
        (y, mo) = if mo == 12 { (y + 1, 1) } else { (y, mo + 1) };
    }
    for (k, sym) in top.iter().enumerate() {
        let sdir = dir.join("1m").join(sym);
        std::fs::create_dir_all(&sdir)?;
        for (i, (y, mo)) in months.iter().enumerate() {
            let file = sdir.join(format!("{y}-{mo:02}.tsv"));
            if file.exists() && i + 1 < months.len() {
                continue;
            }
            let from = NaiveDate::from_ymd_opt(*y, *mo, 1).unwrap_or_default();
            let next = if *mo == 12 {
                NaiveDate::from_ymd_opt(y + 1, 1, 1)
            } else {
                NaiveDate::from_ymd_opt(*y, mo + 1, 1)
            }
            .and_then(|d| d.pred_opt())
            .unwrap_or(end);
            match rt.block_on(up.minutes(&keys[sym], 1, from, next.min(end))) {
                Ok(m) => {
                    let text: String = m
                        .iter()
                        .map(|x| {
                            format!(
                                "{}\t{}\t{}\t{}\t{}\t{}\n",
                                x.t, x.open, x.high, x.low, x.close, x.volume
                            )
                        })
                        .collect();
                    std::fs::write(&file, text)?;
                }
                Err(e) => {
                    let e = e.to_string();
                    eprintln!("{sym} {y}-{mo:02}: {e}");
                    if e.contains("token") || e.contains("Unauthorized") {
                        anyhow::bail!("Upstox refused the token: {e}");
                    }
                }
            }
            // Upstox allows about 2,000 calls per 30 minutes.
            std::thread::sleep(std::time::Duration::from_millis(950));
        }
        eprintln!("downloaded {}/{} ({sym})", k + 1, top.len());
    }

    // Test: every bar size built from the minutes.
    let mut all = All::new();
    let mut rng = Rng(0x5EED_2026_1214);
    let m = &NSE;
    let from_open = |secs: i64| move |t: i64| (t + m.offset - m.open).div_euclid(secs);
    for (k, sym) in top.iter().enumerate() {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir.join("1m").join(sym))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        let mut minutes: Vec<Candle> = Vec::new();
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
        let sizes: Sizes = vec![
            ("5m", resample(&minutes, from_open(300)), true),
            ("15m", resample(&minutes, from_open(900)), true),
            ("30m", resample(&minutes, from_open(1800)), true),
            ("1h", resample(&minutes, from_open(3600)), false),
            ("4h", resample(&minutes, from_open(4 * 3600)), false),
            ("1m", minutes, true),
        ];
        test_sizes("NSE 2022–26", m, &sizes, &mut all, &mut rng);
        eprintln!("tested {}/{} ({sym})", k + 1, top.len());
    }
    write(&all, YAHOO_VARIANTS, "upstox")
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

/// A check chosen after the Upstox run (13 Dec 2026), not part of §22's rules: the 1-minute gap
/// fade passed every test but the deflated Sharpe, entering at the 09:15 bar's open, which is
/// the pre-open auction's price (the 0.24 day-trade study found NSE gap trades worked only
/// there). The same trades entered at the first bar's close (09:16 on 1-minute bars, 09:20 on
/// 5-minute): does the result survive a price you can get? `indicators gap-check`.
fn gap_check() -> anyhow::Result<()> {
    use gm_domain::analysis::timeframe::{GAP, STOP_ATR};
    let m = &NSE;
    let from_open = |secs: i64| move |t: i64| (t + m.offset - m.open).div_euclid(secs);
    let day = |t: i64| (t + m.offset).div_euclid(86_400);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir("target/upstox/1m")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    // (bar size, side, entry) → (day, result)
    let mut out: BTreeMap<(&str, &str, &str), Trades> = BTreeMap::new();
    for d in &dirs {
        let minutes = load_minutes(d)?;
        for (size, bars) in [
            ("1m", minutes.clone()),
            ("5m", resample(&minutes, from_open(300))),
        ] {
            let p = Prepared::of(&bars, day);
            for i in 1..bars.len() {
                if p.day[i] == p.day[i - 1] {
                    continue;
                }
                let pc = bars[i - 1].close;
                let gap = bars[i].open / pc - 1.0;
                let side = match p.allowed(i - 1) {
                    Some(Side::Long) if gap <= -GAP => Side::Long,
                    Some(Side::Short) if gap >= GAP => Side::Short,
                    _ => continue,
                };
                let mut last = i;
                while last + 1 < bars.len() && p.day[last + 1] == p.day[i] {
                    last += 1;
                }
                let s = if side == Side::Long { 1.0 } else { -1.0 };
                let name = if side == Side::Long {
                    "buy"
                } else {
                    "sell short"
                };
                // As tested: in at the open, the stop from the bar before's ATR.
                let a = p.atr[i - 1];
                if a.is_finite() && a > 0.0 {
                    let e = bars[i].open;
                    let (_, r) = p.follow(
                        None,
                        side,
                        e,
                        e - s * STOP_ATR * a,
                        Some(pc),
                        i,
                        last,
                        m.cost_intraday,
                    );
                    out.entry((size, name, "at the open"))
                        .or_default()
                        .push((day(bars[i].t), r));
                }
                // A price you can get: the first bar's close, the stop from its own ATR.
                let a = p.atr[i];
                let e = bars[i].close;
                if a.is_finite() && a > 0.0 && i < last && (pc - e) * s > 0.0 {
                    let (_, r) = p.follow(
                        None,
                        side,
                        e,
                        e - s * STOP_ATR * a,
                        Some(pc),
                        i + 1,
                        last,
                        m.cost_intraday,
                    );
                    out.entry((size, name, "at the first bar's close"))
                        .or_default()
                        .push((day(bars[i].t), r));
                }
            }
        }
    }
    let mut md = String::from(
        "| Bars | Side | Entry | Trades | Average after costs | Made money | t (days) | First half | Second half |\n|---|---|---|---|---|---|---|---|---|\n",
    );
    for ((size, side, entry), v) in &out {
        let avg = |v: &[(i64, f64)]| v.iter().map(|x| x.1).sum::<f64>() / v.len().max(1) as f64;
        let (t, days) = by_period(v);
        let mut sorted = v.clone();
        sorted.sort_by_key(|x| x.0);
        let h = sorted.len() / 2;
        md += &format!(
            "| {size} | {side} | {entry} | {} | {:+.3}% | {:.0}% | {t:.1} ({days}) | {:+.3}% | {:+.3}% |\n",
            v.len(),
            avg(v) * 100.0,
            v.iter().filter(|x| x.1 > 0.0).count() as f64 / v.len().max(1) as f64 * 100.0,
            avg(&sorted[..h]) * 100.0,
            avg(&sorted[h..]) * 100.0
        );
    }
    std::fs::write("target/indicators/gap_check.md", &md)?;
    println!("{md}");
    Ok(())
}
