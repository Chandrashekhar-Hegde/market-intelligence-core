//! Which NSE shares went up 10 or 20 times, how often, and could anyone have seen them coming?
//! (0.25) `cargo run --release -p gm-api --bin multibagger -- [out_dir]` (default
//! `target/multibagger`; reads `target/five_star/days`).
//!
//! - **Data:** NSE's daily file for every session from 2015: every EQ listing, delisted ones
//!   included, so there is no survivorship bias. Prices are chained from each day's close over
//!   its previous close, so splits and bonuses don't look like moves (dividends are left out).
//! - **Starts:** each listing on the first session of each month from 2016 to the last month
//!   with 3 years after it, if it traded ₹10 lakh or more on a typical day of the previous 20
//!   (you could buy it) and has a year of history.
//! - **What happened next:** the best multiple of the start price within 1 and 3 years (the
//!   peak, which nobody sells at exactly), the multiple after 3 years (or at its last trade if it
//!   stopped trading), and whether it fell 80% or more or stopped trading.
//! - **What was known at the start:** price band, the year's return to a month ago, the last
//!   month's, its swings, its fall from the 2-year high, how near its 52-week high it was, a
//!   surge in traded value, how tight the last 6 months were, its liquidity and age.
//! - **Honesty:** every feature's link to a 10x is measured on 2016-19 starts; a score built
//!   only from those links is then judged on 2020-23 starts, against buying every penny share.
//!
//! Writes `results.json` and `results.md`.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

/// Tradeable: ₹10 lakh on a typical day of the last 20.
const MIN_VALUE: f64 = 1e6;
const YEAR: usize = 250;
const HORIZON: usize = 3 * YEAR;
/// "Penny": under ₹20 at the start (and a looser ₹50 band reported beside it).
const PENNY: f64 = 20.0;
const TRAIN_LAST_YEAR: i32 = 2019;

struct Row {
    close: f64,
    prev_close: f64,
    high: f64,
    low: f64,
    value: f64,
}

/// One listing at one start, with what was known then and what followed.
#[derive(Clone)]
struct Start {
    symbol: String,
    date: NaiveDate,
    price: f64,
    features: [f64; FEATURES.len()],
    peak_1y: f64,
    peak_3y: f64,
    end_3y: f64,
    stopped: bool,
    /// The small caps at the start: over their 200-session average, and fall from 2-year high.
    cycle: (f64, f64),
}

const FEATURES: [&str; 9] = [
    "price",
    "return_12m_to_1m",
    "return_1m",
    "swing_a_year",
    "fall_from_2y_high",
    "near_52w_high",
    "value_surge",
    "tightness_6m",
    "liquidity",
];

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(1.0)
}

fn main() -> anyhow::Result<()> {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/multibagger".into()),
    );
    std::fs::create_dir_all(&out)?;
    let cache = Path::new("target/five_star/days");
    let mut files: Vec<_> = std::fs::read_dir(cache)
        .map_err(|e| anyhow::anyhow!("{}: {e}; run the five_star study first", cache.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .collect();
    files.sort();
    // A weekday without trading leaves an empty file in the cache: only trading days count.
    files.retain(|f| std::fs::metadata(f).is_ok_and(|m| m.len() > 0));
    let dates: Vec<NaiveDate> = files
        .iter()
        .filter_map(|f| f.file_stem()?.to_str()?.parse().ok())
        .collect();
    let day_of: HashMap<NaiveDate, usize> =
        dates.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    // NIFTY Smallcap 100's close each session, from the day's index file (NaN when missing).
    let smallcap: Vec<f64> = files
        .iter()
        .map(|f| {
            std::fs::read_to_string(f.with_extension("idx"))
                .ok()
                .and_then(|t| gm_integrations::bhavcopy::parse_indices(&t))
                .map_or(f64::NAN, |v| v[1])
        })
        .collect();
    // Known at each session: the small caps over their 200-session average, and their fall from
    // the 2-year high.
    let cycle: Vec<(f64, f64)> = (0..smallcap.len())
        .map(|i| {
            let w: Vec<f64> = smallcap[i.saturating_sub(200)..=i]
                .iter()
                .copied()
                .filter(|x| x.is_finite())
                .collect();
            let hi = smallcap[i.saturating_sub(2 * YEAR)..=i]
                .iter()
                .copied()
                .filter(|x| x.is_finite())
                .fold(0.0, f64::max);
            let now = smallcap[i];
            if w.len() < 150 || !now.is_finite() {
                (f64::NAN, f64::NAN)
            } else {
                (
                    now / (w.iter().sum::<f64>() / w.len() as f64),
                    now / hi - 1.0,
                )
            }
        })
        .collect();
    // Each listing's rows by session index.
    let mut series: HashMap<String, Vec<(usize, Row)>> = HashMap::new();
    for (f, d) in files.iter().zip(&dates) {
        let k = day_of[d];
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            if let (Some(high), Some(low), Some(close), Some(prev_close), Some(volume)) =
                (n(2), n(3), n(4), n(5), n(6))
                && close > 0.0
                && prev_close > 0.0
            {
                series.entry(v[0].to_string()).or_default().push((
                    k,
                    Row {
                        close,
                        prev_close,
                        high,
                        low,
                        value: close * volume,
                    },
                ));
            }
        }
    }
    let last_session = dates.len() - 1;
    eprintln!("{} sessions, {} listings", dates.len(), series.len());
    // The first session of each month.
    let month_starts: Vec<usize> = (1..dates.len())
        .filter(|&i| dates[i].month() != dates[i - 1].month() && dates[i].year() >= 2016)
        .collect();

    let mut starts: Vec<Start> = Vec::new();
    for (symbol, rows) in &series {
        // Chained level: a split or bonus (the previous close re-stated) is not a move.
        let mut level = vec![rows[0].1.close; rows.len()];
        for k in 1..rows.len() {
            let r = gm_domain::quality::real_move(rows[k].1.close, rows[k].1.prev_close).exp();
            level[k] = level[k - 1] * if r.is_finite() && r > 0.0 { r } else { 1.0 };
        }
        let at: HashMap<usize, usize> = rows.iter().enumerate().map(|(i, r)| (r.0, i)).collect();
        let last_trade = rows.last().map_or(0, |r| r.0);
        for &s in &month_starts {
            let Some(&i) = at.get(&s) else { continue };
            if i < YEAR || s + HORIZON > last_session {
                continue;
            }
            let mut v: Vec<f64> = rows[i - 20..i].iter().map(|r| r.1.value).collect();
            v.sort_by(f64::total_cmp);
            let liquidity = v[10];
            if liquidity < MIN_VALUE {
                continue;
            }
            let price = rows[i].1.close;
            let l0 = level[i];
            // What followed, by sessions of the exchange (a listing that stopped trading ends at
            // its last trade).
            let ahead = |n: usize| {
                rows[i + 1..]
                    .iter()
                    .zip(&level[i + 1..])
                    .take_while(move |(r, _)| r.0 <= s + n)
            };
            let peak = |n: usize| ahead(n).map(|(_, l)| l / l0).fold(1.0, f64::max);
            let stopped = last_trade < s + HORIZON - 20;
            let end_3y = ahead(HORIZON).last().map_or(1.0, |(_, l)| l / l0);
            // Known at the start.
            let back = |n: usize| level[i.saturating_sub(n)];
            let rets: Vec<f64> = (i - YEAR + 1..=i)
                .map(|k| (level[k] / level[k - 1]).ln())
                .collect();
            let sd = (rets.iter().map(|r| r * r).sum::<f64>() / rets.len() as f64).sqrt()
                * (YEAR as f64).sqrt();
            let high_2y = level[i.saturating_sub(2 * YEAR)..=i]
                .iter()
                .copied()
                .fold(0.0, f64::max);
            let high_1y = level[i + 1 - YEAR..=i].iter().copied().fold(0.0, f64::max);
            let long: Vec<f64> = rows[i + 1 - YEAR..=i].iter().map(|r| r.1.value).collect();
            let mut lv = long.clone();
            lv.sort_by(f64::total_cmp);
            let half = &rows[i.saturating_sub(125)..=i];
            let hi6 = half.iter().map(|r| r.1.high).fold(0.0, f64::max);
            let lo6 = half.iter().map(|r| r.1.low).fold(f64::INFINITY, f64::min);
            let features = [
                price,
                back(21) / back(YEAR) - 1.0,
                l0 / back(21) - 1.0,
                sd,
                l0 / high_2y - 1.0,
                l0 / high_1y,
                v.iter().sum::<f64>() / 20.0 / lv[lv.len() / 2].max(1.0),
                (hi6 / lo6 - 1.0) / sd.max(1e-9),
                liquidity,
            ];
            starts.push(Start {
                symbol: symbol.clone(),
                date: dates[s],
                price,
                features,
                peak_1y: peak(YEAR),
                peak_3y: peak(HORIZON),
                end_3y,
                stopped,
                cycle: cycle[s],
            });
        }
    }
    eprintln!("{} starts", starts.len());

    // Base rates by price band, in each half.
    let band = |p: f64| match p {
        p if p < 10.0 => "under ₹10",
        p if p < PENNY => "₹10–20",
        p if p < 50.0 => "₹20–50",
        p if p < 100.0 => "₹50–100",
        _ => "₹100 and more",
    };
    let summary = |v: &[&Start]| -> Value {
        let n = v.len().max(1) as f64;
        let share = |f: &dyn Fn(&Start) -> bool| v.iter().filter(|s| f(s)).count() as f64 / n;
        let mut ends: Vec<f64> = v.iter().map(|s| s.end_3y).collect();
        ends.sort_by(f64::total_cmp);
        json!({
            "starts": v.len(),
            "listings": v.iter().map(|s| &s.symbol).collect::<std::collections::HashSet<_>>().len(),
            "peak_5x_3y": share(&|s| s.peak_3y >= 5.0),
            "peak_10x_3y": share(&|s| s.peak_3y >= 10.0),
            "peak_20x_3y": share(&|s| s.peak_3y >= 20.0),
            "peak_10x_1y": share(&|s| s.peak_1y >= 10.0),
            "end_10x_3y": share(&|s| s.end_3y >= 10.0),
            "end_doubled_3y": share(&|s| s.end_3y >= 2.0),
            "lost_80pc_or_stopped": share(&|s| s.end_3y <= 0.2 || s.stopped),
            "end_mean": ends.iter().sum::<f64>() / n,
            "end_median": ends.get(ends.len() / 2).copied().unwrap_or(1.0),
        })
    };
    let train = |s: &&Start| s.date.year() <= TRAIN_LAST_YEAR;
    let mut bands = Vec::new();
    for b in ["under ₹10", "₹10–20", "₹20–50", "₹50–100", "₹100 and more"] {
        let all: Vec<&Start> = starts.iter().filter(|s| band(s.price) == b).collect();
        let (tr, te): (Vec<&Start>, Vec<&Start>) = all.iter().partition(|s| train(s));
        bands.push(json!({ "band": b, "all": summary(&all), "2016_19": summary(&tr), "2020_23": summary(&te) }));
    }

    // Within penny shares: each feature's quintiles and their 10x rate, on 2016-19 starts.
    let penny: Vec<&Start> = starts.iter().filter(|s| s.price < PENNY).collect();
    let (ptrain, ptest): (Vec<&Start>, Vec<&Start>) = penny.iter().partition(|s| train(s));
    let mut lift = Vec::new();
    let mut cuts: Vec<Vec<f64>> = Vec::new();
    let mut direction: Vec<f64> = Vec::new();
    for (f, name) in FEATURES.iter().enumerate() {
        let mut x: Vec<f64> = ptrain
            .iter()
            .map(|s| s.features[f])
            .filter(|v| v.is_finite())
            .collect();
        x.sort_by(f64::total_cmp);
        let q: Vec<f64> = (1..5).map(|k| x[k * x.len() / 5]).collect();
        let bucket = |v: f64| q.iter().filter(|c| v >= **c).count();
        let rate = |set: &[&Start]| -> Vec<Value> {
            (0..5)
                .map(|b| {
                    let in_b: Vec<&&Start> = set.iter().filter(|s| bucket(s.features[f]) == b).collect();
                    let n = in_b.len().max(1) as f64;
                    json!({
                        "n": in_b.len(),
                        "peak_10x_3y": in_b.iter().filter(|s| s.peak_3y >= 10.0).count() as f64 / n,
                        "lost_80pc_or_stopped": in_b.iter().filter(|s| s.end_3y <= 0.2 || s.stopped).count() as f64 / n,
                        "end_median": median(in_b.iter().map(|s| s.end_3y).collect()),
                    })
                })
                .collect()
        };
        let tr = rate(&ptrain);
        // The direction a score would use: top quintile's 10x rate against the bottom's.
        let top = tr[4]["peak_10x_3y"].as_f64().unwrap_or(0.0);
        let bottom = tr[0]["peak_10x_3y"].as_f64().unwrap_or(0.0);
        direction.push(if top > bottom { 1.0 } else { -1.0 });
        lift.push(json!({ "feature": name, "cuts": q, "2016_19": tr, "2020_23": rate(&ptest) }));
        cuts.push(q);
    }
    // The score: the sum of each feature's quintile (flipped by its 2016-19 direction), fixed
    // before 2020. Then, each month of 2020-23, the 20 penny shares with the highest score.
    let score = |s: &Start| -> f64 {
        (0..FEATURES.len())
            .map(|f| {
                let b = cuts[f].iter().filter(|c| s.features[f] >= **c).count() as f64;
                if direction[f] > 0.0 { b } else { 4.0 - b }
            })
            .sum()
    };
    let mut by_month: std::collections::BTreeMap<NaiveDate, Vec<&Start>> = Default::default();
    for s in &ptest {
        by_month.entry(s.date).or_default().push(s);
    }
    let mut picked: Vec<&Start> = Vec::new();
    let mut monthly = Vec::new();
    for (d, mut v) in by_month {
        v.sort_by(|a, b| score(b).total_cmp(&score(a)));
        let top: Vec<&Start> = v.iter().take(20).copied().collect();
        monthly.push(json!({ "month": d, "candidates": v.len(), "picks": top.iter().map(|s| &s.symbol).collect::<Vec<_>>() }));
        picked.extend(top);
    }
    // The small-cap cycle at the start, within each era: does it separate penny outcomes?
    type When = fn((f64, f64)) -> bool;
    let whens: [(&str, When); 4] = [
        ("small caps above their 200-day average", |c| c.0 >= 1.0),
        ("small caps below their 200-day average", |c| c.0 < 1.0),
        ("small caps 30% or more below their 2-year high", |c| {
            c.1 <= -0.3
        }),
        ("small caps within 10% of their 2-year high", |c| c.1 > -0.1),
    ];
    let mut by_cycle = Vec::new();
    for (era, set) in [("2016-19", &ptrain), ("2020-23", &ptest)] {
        for (label, f) in whens {
            let v: Vec<&Start> = set
                .iter()
                .filter(|s| s.cycle.0.is_finite() && f(s.cycle))
                .copied()
                .collect();
            let months = v
                .iter()
                .map(|s| (s.date.year(), s.date.month()))
                .collect::<std::collections::HashSet<_>>()
                .len();
            let mut x = summary(&v);
            x["era"] = json!(era);
            x["when"] = json!(label);
            x["months"] = json!(months);
            by_cycle.push(x);
        }
    }
    // The "safer penny" rule, read off 2016-19 only: in that era the wipe-outs (lost 80%+ or
    // stopped) sat in the cheapest fifth (52%), the two wildest-swinging fifths (42-44%) and the
    // fifth furthest below its 2-year high (44%). Leave those out; judge on 2020-23.
    let fi = |name: &str| FEATURES.iter().position(|f| *f == name).expect("feature");
    let (pf, sf, ff) = (fi("price"), fi("swing_a_year"), fi("fall_from_2y_high"));
    let safer = |s: &Start| {
        s.features[pf] >= cuts[pf][0]
            && s.features[sf] < cuts[sf][2]
            && s.features[ff] >= cuts[ff][0]
    };
    let safer_test: Vec<&Start> = ptest.iter().filter(|s| safer(s)).copied().collect();
    let safer_train: Vec<&Start> = ptrain.iter().filter(|s| safer(s)).copied().collect();
    // And with the small-cap cycle: bought when small caps were 30%+ under their 2-year high.
    let cheap_cycle = |s: &&Start| s.cycle.1 <= -0.3;
    let both: Vec<&Start> = safer_test
        .iter()
        .filter(|s| cheap_cycle(s))
        .copied()
        .collect();
    let both_train: Vec<&Start> = safer_train
        .iter()
        .filter(|s| cheap_cycle(s))
        .copied()
        .collect();
    // Baskets: each month, 200 random sets of 20 from that month's candidates, equal money each,
    // held 3 years. What a spread did, not one lucky share.
    let baskets = |set: &[&Start]| -> Value {
        let mut by_m: std::collections::BTreeMap<NaiveDate, Vec<f64>> = Default::default();
        for s in set {
            by_m.entry(s.date).or_default().push(s.end_3y);
        }
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            rng = rng.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = rng;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let mut ends = Vec::new();
        let mut months = 0;
        for v in by_m.values().filter(|v| v.len() >= 20) {
            months += 1;
            for _ in 0..200 {
                let mut pool = v.clone();
                let mut sum = 0.0;
                for k in 0..20 {
                    let j = k + (next() as usize) % (pool.len() - k);
                    pool.swap(k, j);
                    sum += pool[k];
                }
                ends.push(sum / 20.0);
            }
        }
        ends.sort_by(f64::total_cmp);
        let q = |p: f64| {
            ends.get(((ends.len() as f64 - 1.0) * p) as usize)
                .copied()
                .unwrap_or(f64::NAN)
        };
        let n = ends.len().max(1) as f64;
        json!({
            "months": months,
            "p5": q(0.05), "median": q(0.5), "p95": q(0.95),
            "lost_money": ends.iter().filter(|e| **e < 1.0).count() as f64 / n,
            "doubled": ends.iter().filter(|e| **e >= 2.0).count() as f64 / n,
        })
    };
    let basket_rows = json!({
        "2016_19_rule": baskets(&safer_train),
        "2020_23_rule": baskets(&safer_test),
        "2016_19_rule_after_fall": baskets(&both_train),
        "2020_23_rule_after_fall": baskets(&both),
    });
    let result = json!({
        "baskets_of_20": basket_rows,
        "safer_rule": {
            "price_at_least": cuts[pf][0],
            "swing_under": cuts[sf][2],
            "fall_from_2y_high_at_least": cuts[ff][0],
            "2016_19": summary(&safer_train),
            "2020_23": summary(&safer_test),
            "2016_19_after_small_cap_fall": summary(&both_train),
            "2020_23_after_small_cap_fall": summary(&both),
        },
        "sessions": dates.len(),
        "first": dates.first(), "last": dates.last(),
        "starts": starts.len(),
        "bands": bands,
        "penny_features": lift,
        "score_directions": FEATURES.iter().zip(&direction).map(|(f, d)| json!({ "feature": f, "higher_is_better": *d > 0.0 })).collect::<Vec<_>>(),
        "test_2020_23": { "all_penny": summary(&ptest), "top_20_by_score": summary(&picked) },
        "train_2016_19": { "all_penny": summary(&ptrain) },
        "monthly_picks": monthly,
        "penny_by_small_cap_cycle": by_cycle,
    });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    let pct = |v: &Value| format!("{:.1}%", v.as_f64().unwrap_or(0.0) * 100.0);
    let mut md = format!(
        "# Multibaggers on NSE, starts {} to 3 years before {}\n\n## How often, by price band (all starts)\n\n| Band | Starts | 5x peak | 10x peak | 20x peak | 10x within 1y | Ended 10x | Ended doubled | Lost 80%+ or stopped | Median end |\n|---|---|---|---|---|---|---|---|---|---|\n",
        "2016",
        dates.last().map(|d| d.to_string()).unwrap_or_default()
    );
    for b in &bands {
        let a = &b["all"];
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {:.2}x |\n",
            b["band"].as_str().unwrap_or(""),
            a["starts"],
            pct(&a["peak_5x_3y"]),
            pct(&a["peak_10x_3y"]),
            pct(&a["peak_20x_3y"]),
            pct(&a["peak_10x_1y"]),
            pct(&a["end_10x_3y"]),
            pct(&a["end_doubled_3y"]),
            pct(&a["lost_80pc_or_stopped"]),
            a["end_median"].as_f64().unwrap_or(1.0)
        ));
    }
    md.push_str(
        "\n## By era (10x peak within 3 years)\n\n| Band | 2016-19 | 2020-23 |\n|---|---|---|\n",
    );
    for b in &bands {
        md.push_str(&format!(
            "| {} | {} | {} |\n",
            b["band"].as_str().unwrap_or(""),
            pct(&b["2016_19"]["peak_10x_3y"]),
            pct(&b["2020_23"]["peak_10x_3y"])
        ));
    }
    md.push_str("\n## Penny shares (under ₹20): each feature's quintiles, 10x peak rate (2016-19 → 2020-23)\n\n| Feature | Q1 | Q2 | Q3 | Q4 | Q5 |\n|---|---|---|---|---|---|\n");
    for l in &lift {
        let cell = |q: usize| {
            format!(
                "{} → {}",
                pct(&l["2016_19"][q]["peak_10x_3y"]),
                pct(&l["2020_23"][q]["peak_10x_3y"])
            )
        };
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            l["feature"].as_str().unwrap_or(""),
            cell(0),
            cell(1),
            cell(2),
            cell(3),
            cell(4)
        ));
    }
    let t = &result["test_2020_23"];
    md.push_str(&format!(
        "\n## The score, fixed on 2016-19, judged on 2020-23\n\n| | Starts | 10x peak | 5x peak | Ended doubled | Lost 80%+ or stopped | Median end | Mean end |\n|---|---|---|---|---|---|---|---|\n| Every penny share | {} | {} | {} | {} | {} | {:.2}x | {:.2}x |\n| Top 20 a month by score | {} | {} | {} | {} | {} | {:.2}x | {:.2}x |\n",
        t["all_penny"]["starts"], pct(&t["all_penny"]["peak_10x_3y"]), pct(&t["all_penny"]["peak_5x_3y"]), pct(&t["all_penny"]["end_doubled_3y"]), pct(&t["all_penny"]["lost_80pc_or_stopped"]), t["all_penny"]["end_median"].as_f64().unwrap_or(1.0), t["all_penny"]["end_mean"].as_f64().unwrap_or(1.0),
        t["top_20_by_score"]["starts"], pct(&t["top_20_by_score"]["peak_10x_3y"]), pct(&t["top_20_by_score"]["peak_5x_3y"]), pct(&t["top_20_by_score"]["end_doubled_3y"]), pct(&t["top_20_by_score"]["lost_80pc_or_stopped"]), t["top_20_by_score"]["end_median"].as_f64().unwrap_or(1.0), t["top_20_by_score"]["end_mean"].as_f64().unwrap_or(1.0),
    ));
    md.push_str("\n## Penny shares by the small-cap cycle at the start\n\n| Era | When bought | Months | Starts | Median end | Ended doubled | 10x peak | Lost 80%+ or stopped |\n|---|---|---|---|---|---|---|---|\n");
    for c in result["penny_by_small_cap_cycle"]
        .as_array()
        .into_iter()
        .flatten()
    {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {:.2}x | {} | {} | {} |\n",
            c["era"].as_str().unwrap_or(""),
            c["when"].as_str().unwrap_or(""),
            c["months"],
            c["starts"],
            c["end_median"].as_f64().unwrap_or(1.0),
            pct(&c["end_doubled_3y"]),
            pct(&c["peak_10x_3y"]),
            pct(&c["lost_80pc_or_stopped"])
        ));
    }
    let r = &result["safer_rule"];
    md.push_str(&format!(
        "\n## The safer-penny rule (fixed on 2016-19: price ≥ ₹{:.2}, swings under {:.0}% a year, not more than {:.0}% below the 2-year high)\n\n| Set | Starts | Median end | Ended doubled | 10x peak | Lost 80%+ or stopped |\n|---|---|---|---|---|---|\n",
        r["price_at_least"].as_f64().unwrap_or(0.0),
        r["swing_under"].as_f64().unwrap_or(0.0) * 100.0,
        -r["fall_from_2y_high_at_least"].as_f64().unwrap_or(0.0) * 100.0
    ));
    for (label, k, v) in [
        (
            "2016-19, every penny share",
            "",
            &result["train_2016_19"]["all_penny"],
        ),
        ("2016-19, the rule", "2016_19", &r["2016_19"]),
        (
            "2020-23, every penny share",
            "",
            &result["test_2020_23"]["all_penny"],
        ),
        (
            "2020-23, the rule (out of sample)",
            "2020_23",
            &r["2020_23"],
        ),
        (
            "2016-19, the rule, after a small-cap fall",
            "",
            &r["2016_19_after_small_cap_fall"],
        ),
        (
            "2020-23, the rule, after a small-cap fall",
            "",
            &r["2020_23_after_small_cap_fall"],
        ),
    ] {
        let _ = k;
        md.push_str(&format!(
            "| {label} | {} | {:.2}x | {} | {} | {} |\n",
            v["starts"],
            v["end_median"].as_f64().unwrap_or(1.0),
            pct(&v["end_doubled_3y"]),
            pct(&v["peak_10x_3y"]),
            pct(&v["lost_80pc_or_stopped"])
        ));
    }
    md.push_str("\n## A basket of 20 (bought the same month, equal money, held 3 years)\n\n| Set | Months | 5th percentile | Median | 95th percentile | Lost money | Doubled |\n|---|---|---|---|---|---|---|\n");
    for (label, k) in [
        ("2016-19, the rule", "2016_19_rule"),
        ("2020-23, the rule", "2020_23_rule"),
        (
            "2016-19, the rule, after a small-cap fall",
            "2016_19_rule_after_fall",
        ),
        (
            "2020-23, the rule, after a small-cap fall",
            "2020_23_rule_after_fall",
        ),
    ] {
        let b = &result["baskets_of_20"][k];
        let x = |f: &str| b[f].as_f64().unwrap_or(f64::NAN);
        md.push_str(&format!(
            "| {label} | {} | {:.2}x | {:.2}x | {:.2}x | {} | {} |\n",
            b["months"],
            x("p5"),
            x("median"),
            x("p95"),
            pct(&b["lost_money"]),
            pct(&b["doubled"])
        ));
    }
    std::fs::write(out.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
