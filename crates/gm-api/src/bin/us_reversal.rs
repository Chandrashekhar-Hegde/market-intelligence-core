//! The S&P 500 reversal hint, tested fairly (CHART-TO-QUANT §24, written down 16 Dec 2026 before
//! this ran). `cargo run --release -p gm-api --bin us_reversal -- <members.csv>` reads a
//! point-in-time S&P 500 membership file (github.com/hanshof/sp500_constituents,
//! `sp_500_historical_components.csv`: date, comma-separated tickers), fetches each member's whole
//! Yahoo daily history once (cached in `target/us_reversal/bars`), and writes
//! `target/us_reversal/results.{md,json}`.
//!
//! At each month's first session from 2000 to the list's end: buy the members (as of that day)
//! whose close is 10% or more under their highest close of the last 21 sessions, hold 21 sessions,
//! 0.10% a round trip, against the average member with prices. Members without prices are counted;
//! a bound treats each as a qualifier with that month's worst qualifying return.
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use chrono::{Datelike, NaiveDate};
use gm_integrations::yahoo::{ChartData, parse_chart};
use serde_json::json;

const HOLD: usize = 21;
const COST: f64 = gm_domain::asset::US_EQUITY_SWING.rate;
const UNDER: f64 = 0.10;
const T_PASS: f64 = 3.0;

fn stat(m: &[f64]) -> (f64, f64) {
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
    )
}

fn main() -> anyhow::Result<()> {
    let csv = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("usage: us_reversal <members.csv>"))?;
    // Membership by date: each row is the full list from that date on.
    let mut members: BTreeMap<NaiveDate, Vec<String>> = BTreeMap::new();
    for line in std::fs::read_to_string(&csv)?.lines().skip(1) {
        let Some((d, list)) = line.split_once(',') else {
            continue;
        };
        let Ok(d) = d.parse::<NaiveDate>() else {
            continue;
        };
        members.insert(
            d,
            list.trim_matches('"')
                .split(',')
                .map(String::from)
                .collect(),
        );
    }
    let list_end = *members
        .keys()
        .last()
        .ok_or_else(|| anyhow::anyhow!("empty list"))?;
    let start = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap_or_default();
    let mut tickers: Vec<String> = members
        .range(start..)
        .flat_map(|(_, v)| v.iter().cloned())
        .collect();
    tickers.sort();
    tickers.dedup();

    let dir = PathBuf::from("target/us_reversal/bars");
    std::fs::create_dir_all(&dir)?;
    let http = reqwest::Client::new();
    let rt = tokio::runtime::Runtime::new()?;
    // Daily bars from 1 Jan 2000 (the client's "max" range is monthly), raw body cached.
    let fetch = |sym: &str| -> Option<ChartData> {
        let path = dir.join(format!("{}.json", sym.replace('^', "_")));
        let body = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(_) => {
                let url = format!(
                    "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?period1=946684800&period2={}&interval=1d",
                    chrono::Utc::now().timestamp()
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
                    .unwrap_or_default();
                let _ = std::fs::write(&path, &b);
                std::thread::sleep(std::time::Duration::from_millis(250));
                b
            }
        };
        parse_chart(&body, chrono::Utc::now()).ok()
    };
    // The calendar: the index's own sessions.
    let calendar: Vec<NaiveDate> = fetch("^GSPC")
        .ok_or_else(|| anyhow::anyhow!("no ^GSPC history"))?
        .bars
        .iter()
        .map(|b| b.date)
        .filter(|d| *d >= start)
        .collect();
    let at: HashMap<NaiveDate, usize> = calendar.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    // Each ticker's adjusted closes on the calendar (None where it didn't trade).
    let mut closes: HashMap<String, Vec<Option<f64>>> = HashMap::new();
    for (k, t) in tickers.iter().enumerate() {
        // Yahoo writes class shares with a dash (BRK.B is BRK-B).
        if let Some(c) = fetch(&t.replace('.', "-")) {
            let mut v = vec![None; calendar.len()];
            for b in &c.bars {
                if let Some(&i) = at.get(&b.date)
                    && b.adjusted_close() > 0.0
                {
                    v[i] = Some(b.adjusted_close());
                }
            }
            if v.iter().any(Option::is_some) {
                closes.insert(t.clone(), v);
            }
        }
        if k % 100 == 0 {
            eprintln!("prices {k}/{}", tickers.len());
        }
    }
    eprintln!("{} of {} tickers have prices", closes.len(), tickers.len());

    // Month by month.
    let starts: Vec<usize> = (1..calendar.len())
        .filter(|&i| calendar[i].month() != calendar[i - 1].month())
        .filter(|&i| i >= 21 && i + HOLD < calendar.len() && calendar[i] <= list_end)
        .collect();
    // (date, result, bound result, qualifiers, members with prices, members without)
    let mut months: Vec<(NaiveDate, f64, f64, usize, usize, usize)> = Vec::new();
    for &s in &starts {
        let day = calendar[s];
        let Some((_, list)) = members.range(..=day).next_back() else {
            continue;
        };
        let (mut all, mut qual, mut missing) = (Vec::new(), Vec::new(), 0usize);
        for t in list {
            let Some(c) = closes.get(t) else {
                missing += 1;
                continue;
            };
            let Some(now) = c[s] else {
                missing += 1;
                continue;
            };
            // Held 21 sessions, or to the last trade if it stopped before then.
            let end = (s + 1..=s + HOLD).rev().find_map(|j| c[j]).unwrap_or(now);
            let ret = end / now - 1.0;
            all.push(ret);
            let high = c[s - 20..=s]
                .iter()
                .flatten()
                .fold(0.0f64, |a, x| a.max(*x));
            if now <= (1.0 - UNDER) * high {
                qual.push(ret);
            }
        }
        if qual.is_empty() || all.len() < 100 {
            continue;
        }
        let avg = all.iter().sum::<f64>() / all.len() as f64;
        let q = qual.iter().sum::<f64>() / qual.len() as f64;
        let worst = qual.iter().copied().fold(f64::INFINITY, f64::min);
        let bound =
            (qual.iter().sum::<f64>() + missing as f64 * worst) / (qual.len() + missing) as f64;
        months.push((
            day,
            q - COST - avg,
            bound - COST - avg,
            qual.len(),
            all.len(),
            missing,
        ));
    }
    let res: Vec<f64> = months.iter().map(|m| m.1).collect();
    let bnd: Vec<f64> = months.iter().map(|m| m.2).collect();
    let (mean, t) = stat(&res);
    let half = |early: bool| -> Vec<f64> {
        months
            .iter()
            .filter(|m| (m.0.year() <= 2012) == early)
            .map(|m| m.1)
            .collect()
    };
    let (a, ta) = stat(&half(true));
    let (b, tb) = stat(&half(false));
    let (bmean, bt) = stat(&bnd);
    // Deflated Sharpe across the US variants tried: this rule and the lean study's groups.
    let mut srs: Vec<f64> = std::fs::read_to_string("target/lean_study_us/results.json")
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .map(|v| {
            v["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| !r["group"].as_str().unwrap_or("").starts_with("Every share"))
                .filter_map(|r| Some(r["t"].as_f64()? / r["months"].as_f64()?.sqrt()))
                .collect()
        })
        .unwrap_or_default();
    let sd = (res.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
        / (res.len() as f64 - 1.0).max(1.0))
    .sqrt()
    .max(1e-12);
    let sr = mean / sd;
    srs.push(sr);
    let m = srs.iter().sum::<f64>() / srs.len() as f64;
    let var_sr = srs.iter().map(|s| (s - m).powi(2)).sum::<f64>() / (srs.len().max(2) - 1) as f64;
    let n = res.len() as f64;
    let skew = res.iter().map(|x| ((x - mean) / sd).powi(3)).sum::<f64>() / n;
    let kurt = res.iter().map(|x| ((x - mean) / sd).powi(4)).sum::<f64>() / n;
    let dsr =
        gm_domain::analysis::setup::deflated_sharpe(sr, res.len(), skew, kurt, srs.len(), var_sr);
    let pass = t >= T_PASS && a > 0.0 && b > 0.0 && dsr >= 0.95 && bmean > 0.0;
    let qual_avg = months.iter().map(|m| m.3).sum::<usize>() as f64 / months.len().max(1) as f64;
    let have = months.iter().map(|m| m.4).sum::<usize>() as f64 / months.len().max(1) as f64;
    let miss = months.iter().map(|m| m.5).sum::<usize>() as f64 / months.len().max(1) as f64;
    let md = format!(
        "S&P 500 members as of each month, {} to {}: {} months. On average {:.0} members with prices and {:.0} without; {:.0} qualifiers a month.\n\n| Measure | Value |\n|---|---|\n| Qualifiers against the average member, after 0.10% | {:+.2}% a month (t {t:.1}) |\n| 2000–12 | {:+.2}% (t {ta:.1}) |\n| 2013–25 | {:+.2}% (t {tb:.1}) |\n| With every member lacking prices counted as a qualifier at the month's worst return | {:+.2}% (t {bt:.1}) |\n| Deflated Sharpe across {} US variants | {dsr:.2} |\n| Passes §24 | {} |\n",
        months.first().map(|m| m.0.to_string()).unwrap_or_default(),
        months.last().map(|m| m.0.to_string()).unwrap_or_default(),
        months.len(),
        have,
        miss,
        qual_avg,
        mean * 100.0,
        a * 100.0,
        b * 100.0,
        bmean * 100.0,
        srs.len(),
        if pass { "yes" } else { "no" }
    );
    std::fs::create_dir_all("target/us_reversal")?;
    std::fs::write(
        "target/us_reversal/results.json",
        serde_json::to_string_pretty(&json!({"months": months.len(), "mean": mean, "t": t,
            "first_half": a, "t_first": ta, "second_half": b, "t_second": tb, "bound": bmean, "t_bound": bt,
            "deflated_sharpe": dsr, "variants": srs.len(), "passes": pass,
            "members_with_prices": have, "members_without": miss, "qualifiers": qual_avg}))?,
    )?;
    std::fs::write("target/us_reversal/results.md", &md)?;
    println!("{md}");
    Ok(())
}
