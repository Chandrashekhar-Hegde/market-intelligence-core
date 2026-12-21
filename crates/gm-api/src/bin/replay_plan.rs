//! Replays the planner on past month-ends without looking ahead (#163): `cargo run --release -p
//! gm-api --bin replay_plan -- [out.json]`.
//!
//! - **Choices:** at each month-end from 2019 on, the planner gets only data up to that date
//!   (the same choices, history length and growth as `/api/v1/plan`): a cash-like fund, the
//!   NIFTY 50 ETF, the gold ETF, and NIFTY and gold at equal risk.
//! - **Scoring:** each choice is bought as it would have been, in whole units after the same
//!   costs, and valued at the end of the period with the prices that actually came.
//! - **Cash-like fund:** the replay uses a liquid fund's daily value (Franklin India Liquid Fund,
//!   direct growth, AMFI 118577, from api.mfapi.in, a free mirror of AMFI's history). The live
//!   planner uses the best overnight fund, which has no history this long; the two earn within
//!   a few tenths of a percent a year of each other. No free history of FD rates exists, so the
//!   liquid fund also stands in for an FD.
//! - **Left out:** the momentum lean (the NSE store holds only two years).
use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use gm_api::plan::{EQUITY_GROWTH, HISTORY, covariance};
use gm_domain::analysis::{
    mix::erc_weights,
    planner::{Holding, OptionSpec, plan, realise},
};
use gm_integrations::yahoo::YahooClient;

const PERIODS: [usize; 5] = [3, 5, 21, 63, 250];
const AMOUNTS: [f64; 2] = [10_000.0, 100_000.0];
const LIMITS: [f64; 3] = [0.02, 0.05, 0.15];
const FUND: u32 = 118577;
const FIRST_YEAR: i32 = 2019;

/// The planner's pick, and what each of the five choices made (as a share of the amount).
type Scored = (usize, [f64; 5]);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "crates/gm-api/src/track_record.json".into());
    let yahoo = YahooClient::default();
    let closes = |c: &gm_integrations::yahoo::ChartData| -> BTreeMap<NaiveDate, f64> {
        c.bars
            .iter()
            .map(|b| (b.date, b.adjusted_close()))
            .collect()
    };
    let nifty = closes(&*yahoo.chart("NIFTYBEES.NS", "10y").await?);
    let gold = closes(&*yahoo.chart("GOLDBEES.NS", "10y").await?);
    let body: serde_json::Value = reqwest::get(format!("https://api.mfapi.in/mf/{FUND}"))
        .await?
        .json()
        .await?;
    let fund: BTreeMap<NaiveDate, f64> = body["data"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("no fund history"))?
        .iter()
        .filter_map(|r| {
            let d = NaiveDate::parse_from_str(r["date"].as_str()?, "%d-%m-%Y").ok()?;
            Some((d, r["nav"].as_str()?.parse().ok()?))
        })
        .collect();
    let dates: Vec<NaiveDate> = nifty
        .keys()
        .copied()
        .filter(|d| gold.contains_key(d))
        .collect();
    let nav = |d: NaiveDate| fund.range(..=d).next_back().map(|(_, v)| *v);
    let pn: Vec<f64> = dates.iter().map(|d| nifty[d]).collect();
    let pg: Vec<f64> = dates.iter().map(|d| gold[d]).collect();
    let pf: Vec<f64> = dates.iter().map(|d| nav(*d).unwrap_or(f64::NAN)).collect();
    let log = |p: &[f64]| -> Vec<f64> { p.windows(2).map(|w| (w[1] / w[0]).ln()).collect() };
    let (rn, rg) = (log(&pn), log(&pg));
    // Month-ends: the last trading day of each month.
    let ends: Vec<usize> = (0..dates.len().saturating_sub(1))
        .filter(|&i| dates[i].month() != dates[i + 1].month() && dates[i].year() >= FIRST_YEAR)
        .filter(|&i| i >= HISTORY + 63 && pf[i].is_finite() && pf[i - 63].is_finite())
        .collect();
    eprintln!(
        "{} trading days, {} month-ends from {}",
        dates.len(),
        ends.len(),
        dates[ends[0]]
    );

    let names = [
        "the cash-like fund",
        "the NIFTY 50 ETF",
        "the gold ETF",
        "NIFTY and gold at equal risk",
        "a third in each",
    ];
    let mut rows: Vec<serde_json::Value> = Vec::new();
    let mut summary = Vec::new();
    for &days in &PERIODS {
        for &limit in &LIMITS {
            let jobs: Vec<(usize, f64)> = ends
                .iter()
                .filter(|&&i| i + days < dates.len() && pf[i + days].is_finite())
                .flat_map(|&i| AMOUNTS.iter().map(move |&a| (i, a)))
                .collect();
            // (pick, results of every choice) per job, worked out on all cores.
            let results: Vec<Scored> = std::thread::scope(|s| {
                let chunks: Vec<_> = jobs
                    .chunks(jobs.len().div_ceil(8).max(1))
                    .map(|chunk| {
                        s.spawn(|| {
                            chunk
                                .iter()
                                .map(|&(i, amount)| {
                                    // Daily returns before i only, the last HISTORY of them, each with the
                                    // market's growth (as /plan does).
                                    let drift = EQUITY_GROWTH.ln_1p()
                                        / gm_domain::asset::NSE_SESSIONS_A_YEAR;
                                    let adjust = |r: &[f64]| -> Vec<f64> {
                                        let w = &r[i - HISTORY..i];
                                        let m = w.iter().sum::<f64>() / w.len() as f64;
                                        w.iter().map(|x| x.clamp(-0.69, 0.69) - m + drift).collect()
                                    };
                                    let (an, ag) = (adjust(&rn), adjust(&rg));
                                    let cash_yield = (pf[i] / pf[i - 63]).powf(4.0) - 1.0;
                                    let holdings = vec![
                                        Holding {
                                            symbol: "FUND".into(),
                                            name: names[0].into(),
                                            price: pf[i],
                                            cash_yield: Some(cash_yield),
                                        },
                                        Holding {
                                            symbol: "NIFTYBEES".into(),
                                            name: names[1].into(),
                                            price: pn[i],
                                            cash_yield: None,
                                        },
                                        Holding {
                                            symbol: "GOLDBEES".into(),
                                            name: names[2].into(),
                                            price: pg[i],
                                            cash_yield: None,
                                        },
                                    ];
                                    let returns = vec![Vec::new(), an.clone(), ag.clone()];
                                    let cov = vec![
                                        vec![covariance(&an, &an), covariance(&an, &ag)],
                                        vec![covariance(&ag, &an), covariance(&ag, &ag)],
                                    ];
                                    let erc = erc_weights(&cov);
                                    let specs = vec![
                                        OptionSpec {
                                            name: names[0].into(),
                                            weights: vec![(0, 1.0)],
                                        },
                                        OptionSpec {
                                            name: names[1].into(),
                                            weights: vec![(1, 1.0)],
                                        },
                                        OptionSpec {
                                            name: names[2].into(),
                                            weights: vec![(2, 1.0)],
                                        },
                                        OptionSpec {
                                            name: names[3].into(),
                                            weights: vec![(1, erc[0]), (2, erc[1])],
                                        },
                                    ];
                                    let seed =
                                        (i as u64) << 20 ^ days as u64 ^ (amount as u64) << 40;
                                    let p = plan(
                                        &holdings,
                                        &returns,
                                        &specs,
                                        amount,
                                        days,
                                        limit * amount,
                                        None,
                                        seed,
                                    );
                                    let growth = [
                                        pf[i + days] / pf[i],
                                        pn[i + days] / pn[i],
                                        pg[i + days] / pg[i],
                                    ];
                                    let third = OptionSpec {
                                        name: names[4].into(),
                                        weights: vec![
                                            (0, 1.0 / 3.0),
                                            (1, 1.0 / 3.0),
                                            (2, 1.0 / 3.0),
                                        ],
                                    };
                                    let mut got = [0.0; 5];
                                    for (k, spec) in
                                        specs.iter().chain(std::iter::once(&third)).enumerate()
                                    {
                                        got[k] = realise(&holdings, spec, amount, &growth) / amount;
                                    }
                                    (p.pick, got)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                chunks
                    .into_iter()
                    .flat_map(|h| h.join().expect("replay thread"))
                    .collect()
            });
            let n = results.len() as f64;
            let share =
                |f: &dyn Fn(&Scored) -> bool| results.iter().filter(|r| f(r)).count() as f64 / n;
            let pick = |r: &Scored| r.1[r.0];
            let mean = results.iter().map(pick).sum::<f64>() / n;
            let worst = results.iter().map(pick).fold(f64::INFINITY, f64::min);
            let picks: BTreeMap<&str, usize> = results.iter().fold(BTreeMap::new(), |mut m, r| {
                *m.entry(names[r.0]).or_default() += 1;
                m
            });
            let row = serde_json::json!({
                "days": days,
                "limit": limit,
                "n": results.len(),
                "picks": picks,
                // "At least as well": the pick may be the very choice it is compared with.
                "beat_cash": share(&|r| pick(r) >= r.1[0] - 1e-12),
                "beat_nifty": share(&|r| pick(r) >= r.1[1] - 1e-12),
                "beat_third": share(&|r| pick(r) >= r.1[4] - 1e-12),
                "same_as_cash": share(&|r| r.0 == 0),
                "mean": mean,
                "mean_cash": results.iter().map(|r| r.1[0]).sum::<f64>() / n,
                "mean_nifty": results.iter().map(|r| r.1[1]).sum::<f64>() / n,
                "mean_third": results.iter().map(|r| r.1[4]).sum::<f64>() / n,
                "worst": worst,
                "breach": share(&|r| pick(r) < -limit),
            });
            eprintln!("{row}");
            summary.push(row.clone());
            rows.push(row);
        }
    }
    let report = serde_json::json!({
        "from": dates[ends[0]],
        "to": dates[*ends.last().expect("month-ends")],
        "month_ends": ends.len(),
        "amounts": AMOUNTS,
        "fund": format!("AMFI {FUND} (Franklin India Liquid Fund, direct growth) via api.mfapi.in"),
        "rows": summary,
    });
    std::fs::write(&out, serde_json::to_string_pretty(&report)? + "\n")?;
    eprintln!("wrote {out}");
    Ok(())
}
