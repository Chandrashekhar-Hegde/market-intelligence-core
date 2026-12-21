//! Do the classic intraday rules pay after costs, on NSE, in the US or in currencies? (0.29)
//! `cargo run --release -p gm-api --bin intraday` (Yahoo's 5-minute bars, the last 60 sessions,
//! cached in `target/intraday`; writes `results.{md,json}`; copy the JSON to
//! `crates/gm-api/src/intraday.json` for the app).
//!
//! - **Rules** (`gm_domain::analysis::intraday`, fixed before this ran): opening-range breakout
//!   after 15 and after 30 minutes, and the VWAP pullback from 90 minutes in; long and short
//!   counted apart. Out by the session's end.
//! - **Who:** NSE's 300 most traded shares (the day-trade study's 5-minute cache), today's
//!   S&P 500, and currency pairs (INR pairs on NSE's currency segment; EUR/USD, GBP/USD and
//!   USD/JPY watch-only for a resident).
//! - **Costs a round trip:** NSE 0.126% (`asset::EQUITY_INTRADAY`); US 0.02% (commission-free
//!   brokers, SEC and FINRA fees, a cent's spread on liquid shares); currencies 0.072%
//!   (`asset::CURRENCY_FUTURES`, NSE's currency futures).
//! - **Luck:** 18 rule × side × market tries, so a rule passes only with t ≥ 3 (each day's
//!   average result, t over days) and a positive average in both halves of the 60 sessions.
use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{NaiveDate, TimeZone};
use gm_domain::analysis::intraday::{Bar, Side, opening_range, vwap_pullback};
use serde_json::{Value, json};

const T_PASS: f64 = 3.0;

struct Market {
    name: &'static str,
    /// Local offset used for the session (seconds east of UTC).
    offset: i32,
    /// Session open and close, minutes after local midnight.
    open: u32,
    close: u32,
    /// Out by this many minutes after the open.
    exit: u32,
    cost: f64,
}

const NSE: Market = Market {
    name: "NSE",
    offset: 19_800,
    open: 555,
    close: 930,
    exit: 360,
    cost: gm_domain::asset::EQUITY_INTRADAY.rate,
};
const US: Market = Market {
    name: "US",
    offset: -18_000,
    open: 570,
    close: 960,
    exit: 385,
    cost: gm_domain::asset::US_EQUITY_INTRADAY.rate,
};
const FX: Market = Market {
    name: "FX",
    offset: 19_800,
    open: 540,
    close: 1020,
    exit: 465,
    cost: gm_domain::asset::CURRENCY_FUTURES.rate,
};
const PAIRS: [&str; 7] = [
    "USDINR=X", "EURINR=X", "GBPINR=X", "JPYINR=X", "EURUSD=X", "GBPUSD=X", "JPY=X",
];

/// The raw chart, from the cache or Yahoo.
fn body(
    dir: &str,
    sym: &str,
    rt: &tokio::runtime::Runtime,
    http: &reqwest::Client,
) -> Option<String> {
    let file = PathBuf::from(format!("{dir}/{}.json", sym.replace(['^', '='], "_")));
    if let Ok(b) = std::fs::read_to_string(&file) {
        return Some(b);
    }
    let url =
        format!("https://query1.finance.yahoo.com/v8/finance/chart/{sym}?range=60d&interval=5m");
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

/// The chart's bars split into sessions, in the market's window.
fn sessions(body: &str, m: &Market) -> BTreeMap<NaiveDate, Vec<Bar>> {
    let mut out: BTreeMap<NaiveDate, Vec<Bar>> = BTreeMap::new();
    let Ok(d) = gm_integrations::yahoo::parse_intraday(body, "5m", chrono::Utc::now()) else {
        return out;
    };
    let tz = chrono::FixedOffset::east_opt(m.offset).expect("offset");
    for p in &d.points {
        let Some(t) = tz.timestamp_opt(p.t, 0).single() else {
            continue;
        };
        let minute = t.format("%H").to_string().parse::<u32>().unwrap_or(0) * 60
            + t.format("%M").to_string().parse::<u32>().unwrap_or(0);
        if minute < m.open || minute >= m.close || p.close.is_nan() || p.close <= 0.0 {
            continue;
        }
        out.entry(t.date_naive()).or_default().push(Bar {
            minute: minute - m.open,
            open: p.open,
            high: p.high,
            low: p.low,
            close: p.close,
            // Currency pairs report no volume: every bar weighs the same in the VWAP.
            volume: if p.volume > 0 { p.volume as f64 } else { 1.0 },
        });
    }
    out
}

fn main() -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()?;
    let http = reqwest::Client::new();
    // NSE: the 300 the day-trade study cached; the US: today's S&P 500; currencies.
    let mut nse: Vec<String> = std::fs::read_dir("target/day_trade/5m")?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            e.path()
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| format!("{s}.NS"))
        })
        .collect();
    nse.sort();
    let us: Vec<String> = include_str!("../index_members/us.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split('\t').next().map(String::from))
        .collect();
    let fx: Vec<String> = PAIRS.iter().map(|s| s.to_string()).collect();
    type RuleFn = fn(&[Bar], u32) -> Option<gm_domain::analysis::intraday::Trade>;
    let rules: [(&str, RuleFn); 3] = [
        ("Opening range, 15 minutes", |d, e| opening_range(d, 15, e)),
        ("Opening range, 30 minutes", |d, e| opening_range(d, 30, e)),
        ("VWAP pullback from 90 minutes", |d, e| {
            vwap_pullback(d, 90, e)
        }),
    ];
    let mut md = String::from(
        "| Market | Rule | Side | Trades | Days | Average after costs | Made money | t (days) | First half | Second half | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows: Vec<Value> = Vec::new();
    for (m, syms, dir) in [
        (&NSE, &nse, "target/day_trade/5m"),
        (&US, &us, "target/intraday/us"),
        (&FX, &fx, "target/intraday/fx"),
    ] {
        // (rule, side) → each day's results.
        let mut res: BTreeMap<(usize, Side), BTreeMap<NaiveDate, Vec<f64>>> = BTreeMap::new();
        for (k, sym) in syms.iter().enumerate() {
            // The NSE cache is keyed without the suffix.
            let key = if m.name == "NSE" {
                sym.trim_end_matches(".NS").to_string()
            } else {
                sym.clone()
            };
            let Some(b) = body(dir, if m.name == "NSE" { &key } else { sym }, &rt, &http)
                .or_else(|| body(dir, sym, &rt, &http))
            else {
                continue;
            };
            for (date, day) in sessions(&b, m) {
                if day.len() < 20 {
                    continue;
                }
                for (r, (_, rule)) in rules.iter().enumerate() {
                    if let Some(t) = rule(&day, m.exit) {
                        res.entry((r, t.side))
                            .or_default()
                            .entry(date)
                            .or_default()
                            .push(t.net(m.cost));
                    }
                }
            }
            if k % 100 == 0 {
                eprintln!("{} {k}/{}", m.name, syms.len());
            }
        }
        for ((r, side), days) in &res {
            let all: Vec<f64> = days.values().flatten().copied().collect();
            let daily: Vec<f64> = days
                .values()
                .map(|v| v.iter().sum::<f64>() / v.len() as f64)
                .collect();
            let n = daily.len() as f64;
            let mean_d = daily.iter().sum::<f64>() / n.max(1.0);
            let sd = (daily.iter().map(|x| (x - mean_d).powi(2)).sum::<f64>() / (n - 1.0).max(1.0))
                .sqrt();
            let t = if sd > 0.0 {
                mean_d / (sd / n.sqrt())
            } else {
                0.0
            };
            let half = daily.len() / 2;
            let avg = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
            let (a, b) = (avg(&daily[..half]), avg(&daily[half..]));
            let mean = avg(&all);
            let win = all.iter().filter(|x| **x > 0.0).count() as f64 / all.len().max(1) as f64;
            let pass = t >= T_PASS && a > 0.0 && b > 0.0;
            let side_word = if *side == Side::Long {
                "buy"
            } else {
                "sell short"
            };
            md += &format!(
                "| {} | {} | {side_word} | {} | {} | {:+.3}% | {:.0}% | {t:.1} | {:+.3}% | {:+.3}% | {} |\n",
                m.name,
                rules[*r].0,
                all.len(),
                days.len(),
                mean * 100.0,
                win * 100.0,
                a * 100.0,
                b * 100.0,
                if pass { "yes" } else { "no" }
            );
            rows.push(json!({"market": m.name, "rule": rules[*r].0, "side": side, "trades": all.len(), "days": days.len(),
                "mean": mean, "win": win, "t": t, "first_half": a, "second_half": b, "passes": pass, "cost": m.cost}));
        }
    }
    let out = json!({"sessions": 60, "t_pass": T_PASS, "rows": rows});
    std::fs::create_dir_all("target/intraday")?;
    std::fs::write(
        "target/intraday/results.json",
        serde_json::to_string_pretty(&out)?,
    )?;
    std::fs::write("target/intraday/results.md", &md)?;
    println!("{md}");
    Ok(())
}
