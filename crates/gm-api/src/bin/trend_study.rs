//! Do currencies, metals, energy and crypto keep going the way they have been going? (0.27)
//! `cargo run --release -p gm-api --bin trend_study` (Yahoo's 10 years of daily bars; the longer "max" history is not daily before about 2014; writes
//! `target/trend_study/results.md` and `results.json`; copy the JSON to
//! `crates/gm-domain/src/analysis/trend_study.json` for the app).
//!
//! They have no company, no earnings and (for currencies) no volume, so the share rules don't
//! apply. The rule studied is the trend: time-series momentum (Moskowitz, Ooi & Pedersen 2012,
//! named only until checked), in two forms fixed in advance:
//! - **12 months:** the last 12 months' move, up or down;
//! - **200 days:** the price above or below its 200-day average.
//!
//! Each month end, the next month's move when the rule said up against when it said down, pooled
//! across the class and averaged by month (each month's gap counts once). Judged by a t over
//! months, both halves (to 2020, from 2021), and a Bonferroni bar over the 8 tests.
use std::collections::BTreeMap;

use chrono::Datelike;
use gm_integrations::yahoo::YahooClient;
use statrs::distribution::{ContinuousCDF, Normal};

const CLASSES: [(&str, &[&str]); 4] = [
    (
        "Currencies",
        &[
            "INR=X", "EURINR=X", "GBPINR=X", "JPYINR=X", "EURUSD=X", "GBPUSD=X", "JPY=X",
            "AUDUSD=X", "CHF=X", "CAD=X",
        ],
    ),
    ("Metals", &["GC=F", "SI=F", "PL=F", "PA=F", "HG=F"]),
    ("Energy", &["CL=F", "BZ=F", "NG=F"]),
    ("Crypto", &["BTC-USD", "ETH-USD"]),
];
const SPLIT_YEAR: i32 = 2021;
/// One month's (sum of next-month moves when up, how many, the same when down, how many).
type Tally = (f64, usize, f64, usize);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let out = std::path::Path::new("target/trend_study");
    std::fs::create_dir_all(out)?;
    let yahoo = YahooClient::new("https://query1.finance.yahoo.com");
    let tests = CLASSES.len() * 2;
    let bar = Normal::standard().inverse_cdf(1.0 - 0.025 / tests as f64);
    let mut md = format!(
        "# Trend in currencies, metals, energy and crypto (Yahoo daily history)\n\nNext month's move when the rule said up, minus when it said down, averaged by month. Bar: |t| ≥ {bar:.2} (Bonferroni over {tests} tests) and the same sign in both halves (to {}, from {SPLIT_YEAR}).\n\n| Class | Rule | Months | Up: next month | Down: next month | Gap | t | To {} | From {SPLIT_YEAR} | Passes |\n|---|---|---|---|---|---|---|---|---|---|\n",
        SPLIT_YEAR - 1,
        SPLIT_YEAR - 1
    );
    let mut rows = Vec::new();
    for (class, symbols) in CLASSES {
        // (year, month) -> per rule: (sum up, n up, sum down, n down)
        let mut months: [BTreeMap<(i32, u32), Tally>; 2] = [BTreeMap::new(), BTreeMap::new()];
        for sym in symbols {
            let Ok(chart) = yahoo.chart(sym, "10y").await else {
                eprintln!("{sym}: no history");
                continue;
            };
            let bars: Vec<(chrono::NaiveDate, f64)> = chart
                .bars
                .iter()
                .map(|b| (b.date, b.adjusted_close()))
                // WTI's negative print of 20 Apr 2020 and any other non-positive close.
                .filter(|(_, c)| *c > 0.0)
                .collect();
            // Month-end indices.
            let ends: Vec<usize> = (0..bars.len().saturating_sub(1))
                .filter(|&i| bars[i].0.month() != bars[i + 1].0.month())
                .collect();
            for w in ends.windows(14) {
                let (t, next) = (w[12], w[13]);
                let (then, now) = (bars[w[0]].1, bars[t].1);
                let fwd = bars[next].1 / bars[t].1 - 1.0;
                if t < 200 || !fwd.is_finite() {
                    continue;
                }
                let avg200 = bars[t + 1 - 200..=t].iter().map(|b| b.1).sum::<f64>() / 200.0;
                let key = (bars[t].0.year(), bars[t].0.month());
                for (k, up) in [now > then, now > avg200].into_iter().enumerate() {
                    let e = months[k].entry(key).or_default();
                    if up {
                        e.0 += fwd;
                        e.1 += 1;
                    } else {
                        e.2 += fwd;
                        e.3 += 1;
                    }
                }
            }
            eprintln!("{sym}: {} months", ends.len());
        }
        for (k, rule) in ["12 months", "200 days"].iter().enumerate() {
            let m = &months[k];
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
            let ups: Vec<f64> = m
                .values()
                .filter(|e| e.1 > 0)
                .map(|e| e.0 / e.1 as f64)
                .collect();
            let downs: Vec<f64> = m
                .values()
                .filter(|e| e.3 > 0)
                .map(|e| e.2 / e.3 as f64)
                .collect();
            // The gap where a month has both sides; for a class of one or two, the trend
            // follower's month (long when up, out when down) against holding is the same gap.
            let gaps: Vec<((i32, u32), f64)> = m
                .iter()
                .filter(|(_, e)| e.1 > 0 && e.3 > 0)
                .map(|(key, e)| (*key, e.0 / e.1 as f64 - e.2 / e.3 as f64))
                .collect();
            // With one symbol a month has one side only: compare the up-months with the down-months.
            let (gap, t, early, late) = if gaps.len() >= 24 {
                let g: Vec<f64> = gaps.iter().map(|x| x.1).collect();
                let mu = mean(&g);
                let sd =
                    (g.iter().map(|x| (x - mu).powi(2)).sum::<f64>() / (g.len() - 1) as f64).sqrt();
                let half = |early: bool| {
                    mean(
                        &gaps
                            .iter()
                            .filter(|x| (x.0.0 < SPLIT_YEAR) == early)
                            .map(|x| x.1)
                            .collect::<Vec<_>>(),
                    )
                };
                (
                    mu,
                    mu / (sd / (g.len() as f64).sqrt()),
                    half(true),
                    half(false),
                )
            } else {
                let (mu_u, mu_d) = (mean(&ups), mean(&downs));
                let var = |v: &[f64], mu: f64| {
                    v.iter().map(|x| (x - mu).powi(2)).sum::<f64>() / (v.len().max(2) - 1) as f64
                };
                let se = (var(&ups, mu_u) / ups.len().max(1) as f64
                    + var(&downs, mu_d) / downs.len().max(1) as f64)
                    .sqrt();
                let half = |early: bool| {
                    let pick = |want_up: bool| {
                        mean(
                            &m.iter()
                                .filter(|(key, e)| {
                                    (key.0 < SPLIT_YEAR) == early
                                        && if want_up { e.1 > 0 } else { e.3 > 0 }
                                })
                                .map(|(_, e)| {
                                    if want_up {
                                        e.0 / e.1 as f64
                                    } else {
                                        e.2 / e.3 as f64
                                    }
                                })
                                .collect::<Vec<_>>(),
                        )
                    };
                    pick(true) - pick(false)
                };
                (
                    mu_u - mu_d,
                    (mu_u - mu_d) / se.max(1e-12),
                    half(true),
                    half(false),
                )
            };
            let passes =
                t.abs() >= bar && early.signum() == t.signum() && late.signum() == t.signum();
            md += &format!(
                "| {class} | {rule} | {} | {:+.2}% | {:+.2}% | {:+.2}% | {:.1} | {:+.2}% | {:+.2}% | {} |\n",
                m.len(),
                mean(&ups) * 100.0,
                mean(&downs) * 100.0,
                gap * 100.0,
                t,
                early * 100.0,
                late * 100.0,
                if passes { "yes" } else { "no" }
            );
            rows.push(serde_json::json!({
                "class": class, "rule": rule, "months": m.len(), "up_next": mean(&ups),
                "down_next": mean(&downs), "gap": gap, "t": t, "early": early, "late": late, "passes": passes,
            }));
        }
    }
    std::fs::write(out.join("results.md"), &md)?;
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(
            &serde_json::json!({"bar_t": bar, "split_year": SPLIT_YEAR, "rows": rows}),
        )?,
    )?;
    println!("{md}");
    Ok(())
}
