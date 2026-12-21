//! What ₹1 lakh in one NSE share did over 1 and 3 years, against the index fund (0.27). `cargo
//! run --release -p gm-api --bin long_hold` (reads `target/five_star/days`; writes
//! `target/long_hold/results.md` and `results.json`; copy the JSON to
//! `crates/gm-domain/src/analysis/long_hold.json` for the app).
//!
//! - **Starts:** every month from 2016; the shares (no ETFs) that traded ₹1 crore or more on a
//!   median day of the 20 before; delisted and renamed shares kept, sold at their last trade.
//! - **The index fund:** NIFTYBEES, NIFTY 50's oldest ETF, bought the same day: what the app
//!   says to buy instead.
//! - **Rules, fixed in advance:** any share; the 10% that rose most over the year to a month ago
//!   (12-1 momentum); the lean's Buy now; the 30% that swing least.
//! - **Judged:** each start's average share in the rule against the index fund, averaged by
//!   start year (3-year holds overlap, so a year is the unit), a t over those years, and both
//!   halves (starts to 2019, from 2020). A rule passes with t ≥ 2.5 (Bonferroni over 8 tests at
//!   5%, one-sided) and a positive gap in both halves, after costs.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::{lean, screen::MIN_TRADED_VALUE, signals::ROUND_TRIP_COST};

const HOLDS: [(usize, &str); 2] = [(252, "1 year"), (756, "3 years")];
const RULES: [&str; 4] = [
    "any share",
    "rose most (top 10%)",
    "the lean's Buy now",
    "swing least (30%)",
];
const BAR_T: f64 = 2.5;
const LIQUID_DAYS: usize = 20;

/// One share at one start: forward return per hold, 12-1 momentum, a year's swing, lean Buy now.
type Start = ([f64; 2], f64, f64, bool);

struct Row {
    session: usize,
    level: f64,
    value: f64,
}

fn main() -> anyhow::Result<()> {
    let out = Path::new("target/long_hold");
    std::fs::create_dir_all(out)?;
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() > 0))
        .collect();
    files.sort();
    let dates: Vec<NaiveDate> = files
        .iter()
        .filter_map(|f| f.file_stem()?.to_str()?.parse().ok())
        .collect();
    let mut series: HashMap<String, Vec<Row>> = HashMap::new();
    let mut index: Vec<Option<f64>> = vec![None; dates.len()];
    let mut index_level = None::<f64>;
    for (k, f) in files.iter().enumerate() {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            let (Some(c), Some(p), Some(vol)) = (n(4), n(5), n(6)) else {
                continue;
            };
            if !(c > 0.0 && p > 0.0) {
                continue;
            }
            if v[0] == "NIFTYBEES" {
                index_level =
                    Some(index_level.map_or(c, |l| l * gm_domain::quality::real_move(c, p).exp()));
                index[k] = index_level;
                continue;
            }
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            let s = series.entry(v[0].to_string()).or_default();
            let level = s
                .last()
                .map_or(c, |r| r.level * gm_domain::quality::real_move(c, p).exp());
            s.push(Row {
                session: k,
                level,
                value: c * vol,
            });
        }
    }
    let last = dates.len() - 1;
    let starts: Vec<usize> = (1..dates.len())
        .filter(|&i| dates[i].month() != dates[i - 1].month() && dates[i].year() >= 2016)
        .collect();
    // Per start: (share, fwd per hold, momentum, vol, lean buy now)
    let mut at_start: BTreeMap<usize, Vec<Start>> = BTreeMap::new();
    for rows in series.values() {
        if rows.len() < 260 {
            continue;
        }
        let levels: Vec<f64> = rows.iter().map(|r| r.level).collect();
        let pats = lean::patterns(&levels);
        let pos: HashMap<usize, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.session, i))
            .collect();
        for &s in &starts {
            let Some(&i) = pos.get(&s) else { continue };
            if i < gm_domain::analysis::lean::MOMENTUM_DAYS {
                continue;
            }
            let mut v: Vec<f64> = rows[i - LIQUID_DAYS..i].iter().map(|r| r.value).collect();
            v.sort_by(f64::total_cmp);
            if v[LIQUID_DAYS / 2] < MIN_TRADED_VALUE {
                continue;
            }
            let mut fwd = [f64::NAN; 2];
            for (h, (hold, _)) in HOLDS.iter().enumerate() {
                if s + hold > last {
                    continue;
                }
                // The level `hold` sessions on, or at the last trade if it stopped before then.
                let end = rows[i..]
                    .iter()
                    .take_while(|r| r.session <= s + hold)
                    .last()
                    .map_or(levels[i], |r| r.level);
                fwd[h] = end / levels[i] - 1.0 - ROUND_TRIP_COST;
            }
            let mom = levels[i - gm_domain::analysis::lean::SKIP_DAYS]
                / levels[i - gm_domain::analysis::lean::MOMENTUM_DAYS]
                - 1.0;
            let r: Vec<f64> = levels[i - gm_domain::analysis::lean::MOMENTUM_DAYS..=i]
                .windows(2)
                .map(|w| (w[1] / w[0]).ln())
                .collect();
            let m = r.iter().sum::<f64>() / r.len() as f64;
            let vol =
                (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (r.len() - 1) as f64).sqrt();
            let buy = pats[i].is_some_and(|p| lean::action_of(&p) == lean::Action::BuyNow);
            at_start.entry(s).or_default().push((fwd, mom, vol, buy));
        }
    }
    let split = NaiveDate::from_ymd_opt(2020, 1, 1).expect("date");
    let mut json_rules = Vec::new();
    let mut md = format!(
        "# ₹1 lakh in one NSE share vs the index fund (NIFTYBEES), starts {} to {}\n\nAfter a 0.25% round trip on the share and the same on the fund. Bar: t ≥ {BAR_T} over start years and a positive gap in both halves.\n\n| Rule | Hold | Share-starts | Typical share: ₹1 lakh became | Index fund | Share beat the fund | Share lost money | Worst 5% | Gap a year (avg share in rule − fund) | t | To 2019 | From 2020 | Passes |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        dates[starts[0]],
        dates[*starts.last().expect("starts")]
    );
    for (h, (hold, hold_name)) in HOLDS.iter().enumerate() {
        for (k, rule) in RULES.iter().enumerate() {
            // (start, share return, fund return)
            let mut pts: Vec<(usize, f64, f64)> = Vec::new();
            for (&s, rows) in &at_start {
                let Some(fund) = index[s]
                    .zip(index.get(s + hold).copied().flatten())
                    .map(|(a, b)| b / a - 1.0 - ROUND_TRIP_COST)
                else {
                    continue;
                };
                let ok: Vec<&Start> = rows.iter().filter(|r| r.0[h].is_finite()).collect();
                if ok.len() < 50 {
                    continue;
                }
                let cut = |key: &dyn Fn(&&Start) -> f64, share: f64, top: bool| {
                    let mut v: Vec<f64> = ok.iter().map(key).collect();
                    v.sort_by(f64::total_cmp);
                    let q = v[((v.len() as f64 * if top { 1.0 - share } else { share }) as usize)
                        .min(v.len() - 1)];
                    move |x: f64| if top { x >= q } else { x <= q }
                };
                let mom_in = cut(&|r| r.1, 0.10, true);
                let vol_in = cut(&|r| r.2, 0.30, false);
                for r in &ok {
                    let keep = match k {
                        0 => true,
                        1 => mom_in(r.1),
                        2 => r.3,
                        _ => vol_in(r.2),
                    };
                    if keep {
                        pts.push((s, r.0[h], fund));
                    }
                }
            }
            if pts.is_empty() {
                continue;
            }
            let mut shares: Vec<f64> = pts.iter().map(|p| p.1).collect();
            shares.sort_by(f64::total_cmp);
            let q = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
            let mut funds: Vec<f64> = pts.iter().map(|p| p.2).collect();
            funds.sort_by(f64::total_cmp);
            let beat = pts.iter().filter(|p| p.1 > p.2).count() as f64 / pts.len() as f64;
            let lost = pts.iter().filter(|p| p.1 < 0.0).count() as f64 / pts.len() as f64;
            // The rule's average share minus the fund, per start, then per start year; as a
            // yearly rate so 1 and 3 years compare.
            let mut by_start: BTreeMap<usize, (f64, f64, usize)> = BTreeMap::new();
            for p in &pts {
                let e = by_start.entry(p.0).or_insert((0.0, p.2, 0));
                e.0 += p.1;
                e.2 += 1;
            }
            let years_held = *hold as f64 / gm_domain::asset::NSE_SESSIONS_A_YEAR;
            let mut by_year: BTreeMap<i32, Vec<f64>> = BTreeMap::new();
            for (s, (sum, fund, n)) in &by_start {
                let avg = sum / *n as f64;
                let gap = (1.0 + avg).powf(1.0 / years_held) - (1.0 + fund).powf(1.0 / years_held);
                by_year.entry(dates[*s].year()).or_default().push(gap);
            }
            let ym: Vec<(i32, f64)> = by_year
                .iter()
                .map(|(y, v)| (*y, v.iter().sum::<f64>() / v.len() as f64))
                .collect();
            let mean = ym.iter().map(|x| x.1).sum::<f64>() / ym.len() as f64;
            let sd = (ym.iter().map(|x| (x.1 - mean).powi(2)).sum::<f64>()
                / (ym.len().max(2) - 1) as f64)
                .sqrt();
            let t = if sd > 0.0 {
                mean / (sd / (ym.len() as f64).sqrt())
            } else {
                0.0
            };
            let half = |early: bool| {
                let v: Vec<f64> = ym
                    .iter()
                    .filter(|(y, _)| {
                        (NaiveDate::from_ymd_opt(*y, 1, 1).expect("y") < split) == early
                    })
                    .map(|x| x.1)
                    .collect();
                (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
            };
            let (a, b) = (half(true), half(false));
            let passes = t >= BAR_T && a.zip(b).is_some_and(|(a, b)| a > 0.0 && b > 0.0);
            let lakh = |r: f64| format!("₹{:.0}k", 100.0 * (1.0 + r));
            md += &format!(
                "| {rule} | {hold_name} | {} | {} | {} | {:.0}% | {:.0}% | {} | {:+.1}% | {:.1} | {} | {} | {} |\n",
                pts.len(),
                lakh(q(&shares, 0.5)),
                lakh(q(&funds, 0.5)),
                beat * 100.0,
                lost * 100.0,
                lakh(q(&shares, 0.05)),
                mean * 100.0,
                t,
                a.map_or("–".into(), |x| format!("{:+.1}%", x * 100.0)),
                b.map_or("–".into(), |x| format!("{:+.1}%", x * 100.0)),
                if passes { "yes" } else { "no" }
            );
            json_rules.push(serde_json::json!({
                "rule": rule, "hold_days": hold, "share_starts": pts.len(), "years": ym.len(),
                "share_median": q(&shares, 0.5), "share_p5": q(&shares, 0.05), "share_p95": q(&shares, 0.95),
                "fund_median": q(&funds, 0.5), "beat_fund": beat, "lost_money": lost,
                "gap_a_year": mean, "t": t, "early": a, "late": b, "passes": passes,
            }));
        }
    }
    let json = serde_json::json!({
        "from": dates[starts[0]], "to": dates[last], "cost": ROUND_TRIP_COST, "bar_t": BAR_T,
        "fund": "NIFTYBEES", "rules": json_rules,
    });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&json)?,
    )?;
    std::fs::write(out.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
