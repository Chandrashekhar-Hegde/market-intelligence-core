//! CHART-TO-QUANT §28, Stage 0, run as written there before any result was seen.
//!
//! `cargo run --release -p gm-api --bin s28` (reads `target/five_star/days`; writes
//! `target/s28/stage0.md` and `stage0.json`). Opens 2015–2023 only; `--holdout` opens 2024–26,
//! once, for the final candidates.
//!
//! Each level sizes from its stop: d = max(the share's noise dip, R ÷ L), size R ÷ d, target the
//! move that makes +10% of the account. Daily bars can't order a target and a stop touched the
//! same day, so every rule runs conservative (stop first) and optimistic (target first).
// ponytail: a study binary with tuple-heavy tables; named types add nothing here.
#![allow(clippy::type_complexity)]

use std::collections::{BTreeMap, HashMap};

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::replay::{AGGRESSIVE, Level, MEDIUM, SAFE};
use gm_domain::asset::EQUITY_INTRADAY;
use serde_json::json;

#[derive(Clone, Copy)]
struct Bar {
    o: f64,
    h: f64,
    l: f64,
    c: f64,
    pc: f64,
    v: f64,
}

/// The account's target for the day (§28).
const TARGET: f64 = 0.10;
/// Sessions in the medians of volume and traded value (§28).
const MEDIAN_SESSIONS: usize = 20;
/// Sessions in the noise dip (§28).
const NOISE_SESSIONS: usize = 60;
/// A position is at most this share of the median day's traded value (§28).
const CAPACITY_SHARE: f64 = 0.01;
/// A thin share's spread, for the cost sensitivity only (not a variant).
const THIN_COST: f64 = 0.003;
/// `EQUITY_INTRADAY` with brokerage at its ₹20-an-order cap (orders of ₹67,000 or more): STT
/// 0.025%, exchange 0.00594%, SEBI 0.0002%, stamp 0.003%, spread 0.02%, brokerage about 0.008%
/// and GST on it, about 0.065% a round trip. A sensitivity only (not a variant).
const CAPPED_COST: f64 = 0.00065;

#[derive(Clone, Copy, PartialEq)]
enum Rule {
    F1,
    F2,
    F3,
}

struct Cand {
    sym: usize,
    strength: f64,
    medval: f64,
}

struct Trade {
    day: NaiveDate,
    cons: f64,
    opt: f64,
    cons_thin: f64,
    hit_target: bool,
    hit_stop: bool,
    capacity: f64,
    stop: f64,
    target: f64,
}

fn median(mut x: Vec<f64>) -> f64 {
    x.sort_by(f64::total_cmp);
    let n = x.len();
    if n % 2 == 1 {
        x[n / 2]
    } else {
        (x[n / 2 - 1] + x[n / 2]) / 2.0
    }
}

fn quantile(mut x: Vec<f64>, p: f64) -> f64 {
    x.sort_by(f64::total_cmp);
    let i = ((x.len() - 1) as f64 * p).round() as usize;
    x[i]
}

fn load() -> anyhow::Result<(Vec<NaiveDate>, Vec<String>, Vec<Vec<Option<Bar>>>)> {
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
    let mut idx: HashMap<String, usize> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    let mut syms: Vec<String> = Vec::new();
    let mut bars: Vec<Vec<Option<Bar>>> = Vec::new();
    for (k, f) in files.iter().enumerate() {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if let Some(name) = v.get(7).filter(|x| !x.is_empty()) {
                names.insert(v[0].to_string(), name.to_string());
            }
            let (Some(o), Some(h), Some(l), Some(c), Some(pc), Some(vol)) =
                (n(1), n(2), n(3), n(4), n(5), n(6))
            else {
                continue;
            };
            if o <= 0.0 || l <= 0.0 || c <= 0.0 || pc <= 0.0 || h < l {
                continue;
            }
            let s = *idx.entry(v[0].to_string()).or_insert_with(|| {
                syms.push(v[0].to_string());
                bars.push(vec![None; files.len()]);
                syms.len() - 1
            });
            bars[s][k] = Some(Bar {
                o,
                h,
                l,
                c,
                pc,
                v: vol,
            });
        }
    }
    for (s, sym) in syms.iter().enumerate() {
        if gm_domain::analysis::screen::is_etf(sym, names.get(sym).map(String::as_str)) {
            bars[s].iter_mut().for_each(|b| *b = None);
        }
    }
    Ok((dates, syms, bars))
}

/// The last `n` bars of a share before session `k` (exclusive), if it traded on each of them.
fn before(series: &[Option<Bar>], k: usize, n: usize) -> Option<Vec<Bar>> {
    (k >= n).then_some(())?;
    series[k - n..k].iter().copied().collect()
}

fn main() -> anyhow::Result<()> {
    let holdout = std::env::args().any(|a| a == "--holdout");
    let open = |d: NaiveDate| {
        if holdout {
            d.year() >= 2024
        } else {
            d.year() <= 2023
        }
    };
    if std::env::args().any(|a| a == "minutes") {
        return minutes(holdout);
    }
    if std::env::args().any(|a| a == "flow") {
        return flow_check(holdout);
    }
    if std::env::args().any(|a| a == "orb" || a == "orb4") {
        return orb(holdout);
    }
    let (dates, syms, bars) = load()?;
    eprintln!("{} sessions, {} listings", dates.len(), syms.len());
    if std::env::args().any(|a| a == "ceiling") {
        return ceiling(&dates, &bars, &open);
    }

    // The median share's return each session, for the storm filter.
    let med_ret: Vec<f64> = (0..dates.len())
        .map(|k| {
            let r: Vec<f64> = bars
                .iter()
                .filter_map(|s| s[k])
                .map(|b| b.c / b.pc - 1.0)
                .collect();
            if r.is_empty() { 0.0 } else { median(r) }
        })
        .collect();
    let storm = |k: usize| {
        k >= 6 && (med_ret[k - 1] <= -0.02 || med_ret[k - 5..k].iter().sum::<f64>() <= -0.05)
    };

    // Candidates per rule per session, decided from yesterday (session k−1) and the 20 before it.
    let mut cands: HashMap<(usize, u8), Vec<Cand>> = HashMap::new();
    for k in (MEDIAN_SESSIONS + 2)..dates.len() {
        if !open(dates[k]) {
            continue;
        }
        let mut day: Vec<(usize, Bar, f64, f64)> = Vec::new(); // (sym, yesterday, medvol, medval)
        for (s, series) in bars.iter().enumerate() {
            let (Some(_), Some(y)) = (series[k], series[k - 1]) else {
                continue;
            };
            let Some(hist) = before(series, k - 1, MEDIAN_SESSIONS) else {
                continue;
            };
            let medvol = median(hist.iter().map(|b| b.v).collect());
            let medval = median(hist.iter().map(|b| b.v * b.c).collect());
            if medvol > 0.0 && y.c >= 20.0 {
                day.push((s, y, medvol, medval));
            }
        }
        let mut vals: Vec<f64> = day.iter().map(|d| d.3).collect();
        vals.sort_by(|a, b| b.total_cmp(a));
        let top200 = vals.get(199).copied().unwrap_or(f64::INFINITY);
        for (s, y, medvol, medval) in day {
            let ret = y.c / y.pc - 1.0;
            let mult = y.v / medvol;
            let mut push = |r: u8| {
                cands.entry((k, r)).or_default().push(Cand {
                    sym: s,
                    strength: mult,
                    medval,
                })
            };
            if (1e7..=2e8).contains(&medval) && mult >= 5.0 && ret >= 0.03 {
                push(1);
            }
            let band = [2.0, 5.0, 10.0, 20.0]
                .iter()
                .any(|b| (ret * 100.0 - b).abs() <= 0.1);
            if y.c >= y.h * (1.0 - 1e-4) && band && medval >= 5e6 {
                push(2);
            }
            if medval >= top200 && ret >= 0.05 && mult >= 3.0 {
                push(3);
            }
        }
    }

    let levels: [(&str, Level, f64); 3] = [
        ("Safe", SAFE, 0.10),
        ("Medium", MEDIUM, 0.20),
        ("Aggressive", AGGRESSIVE, 0.30),
    ];
    let rules = [
        (Rule::F1, 1u8, "F1 pump continuation"),
        (Rule::F2, 2, "F2 locked upper circuit"),
        (Rule::F3, 3, "F3 spike reversal (short)"),
    ];
    let bar_t = gm_api::tries::bar();
    let mut md = format!(
        "# §28 Stage 0 ({})\n\nBar: |t| ≥ {bar_t:.2} (tries ledger, {} variants). Cost {:.3}% a round trip × size; `thin` re-costs at {:.1}%.\n\n\
         | Rule | Level | Storm filter | Trades | Target hit | Stopped | Mean/trade cons | opt | t cons | Thin-cost mean | Years up (cons) | Worst month | Growth cons | Median capacity ₹ | Median stop | Median target move |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        if holdout {
            "holdout 2024–26"
        } else {
            "design 2015–2023"
        },
        gm_api::tries::total(),
        EQUITY_INTRADAY.rate * 100.0,
        THIN_COST * 100.0,
    );
    let mut out = Vec::new();
    for (rule, code, rname) in rules {
        for (lname, lv, q) in levels {
            for filter in [false, true] {
                let mut trades: Vec<Trade> = Vec::new();
                let mut ks: Vec<&usize> = cands
                    .keys()
                    .filter(|(_, r)| *r == code)
                    .map(|(k, _)| k)
                    .collect();
                ks.sort();
                for &k in ks {
                    if filter && storm(k) {
                        continue;
                    }
                    let c = cands[&(k, code)]
                        .iter()
                        .max_by(|a, b| a.strength.total_cmp(&b.strength))
                        .expect("non-empty");
                    let series = &bars[c.sym];
                    let Some(hist) = before(series, k, NOISE_SESSIONS) else {
                        continue;
                    };
                    let t = series[k].expect("traded today");
                    let short = rule == Rule::F3;
                    let dips: Vec<f64> = hist
                        .iter()
                        .map(|b| {
                            if short {
                                b.h / b.o - 1.0
                            } else {
                                1.0 - b.l / b.o
                            }
                        })
                        .collect();
                    let d = quantile(dips, 1.0 - q).max(lv.risk_share / lv.leverage);
                    let size = lv.risk_share / d;
                    let g = TARGET / size;
                    let (hit_t, hit_s, close_move) = if short {
                        (
                            t.l <= t.o * (1.0 - g),
                            t.h >= t.o * (1.0 + d),
                            1.0 - t.c / t.o,
                        )
                    } else {
                        (
                            t.h >= t.o * (1.0 + g),
                            t.l <= t.o * (1.0 - d),
                            t.c / t.o - 1.0,
                        )
                    };
                    let gross = |stop_first: bool| match (hit_t, hit_s) {
                        (true, true) => {
                            if stop_first {
                                -lv.risk_share
                            } else {
                                TARGET
                            }
                        }
                        (true, false) => TARGET,
                        (false, true) => -lv.risk_share,
                        _ => size * close_move,
                    };
                    let cost = size * EQUITY_INTRADAY.rate;
                    trades.push(Trade {
                        day: dates[k],
                        cons: gross(true) - cost,
                        opt: gross(false) - cost,
                        cons_thin: gross(true) - size * THIN_COST,
                        hit_target: hit_t && !hit_s,
                        hit_stop: hit_s,
                        capacity: CAPACITY_SHARE * c.medval / size,
                        stop: d,
                        target: g,
                    });
                }
                let n = trades.len();
                if n < 2 {
                    md += &format!(
                        "| {rname} | {lname} | {} | {n} | – | – | – | – | – | – | – | – | – | – | – | – |\n",
                        if filter { "on" } else { "off" }
                    );
                    continue;
                }
                let nf = n as f64;
                let mean = |f: &dyn Fn(&Trade) -> f64| trades.iter().map(f).sum::<f64>() / nf;
                let m_cons = mean(&|t| t.cons);
                let m_opt = mean(&|t| t.opt);
                let sd = (trades
                    .iter()
                    .map(|t| (t.cons - m_cons).powi(2))
                    .sum::<f64>()
                    / (nf - 1.0))
                    .sqrt();
                let t_cons = m_cons / (sd / nf.sqrt());
                let mut by_year: BTreeMap<i32, Vec<f64>> = BTreeMap::new();
                let mut by_month: BTreeMap<(i32, u32), f64> = BTreeMap::new();
                for t in &trades {
                    by_year.entry(t.day.year()).or_default().push(t.cons);
                    *by_month.entry((t.day.year(), t.day.month())).or_default() += t.cons;
                }
                let years_up = by_year
                    .values()
                    .filter(|v| v.iter().sum::<f64>() > 0.0)
                    .count();
                let worst_month = by_month.values().copied().fold(f64::INFINITY, f64::min);
                let growth: f64 = trades.iter().map(|t| 1.0 + t.cons).product();
                let target = trades.iter().filter(|t| t.hit_target).count();
                let stopped = trades.iter().filter(|t| t.hit_stop).count();
                let cap = median(trades.iter().map(|t| t.capacity).collect());
                md += &format!(
                    "| {rname} | {lname} | {} | {n} | {:.1}% | {:.1}% | {:+.3}% | {:+.3}% | {t_cons:.2} | {:+.3}% | {years_up} of {} | {:+.1}% | {growth:.2}× | {cap:.0} | {:.2}% | {:.1}% |\n",
                    if filter { "on" } else { "off" },
                    100.0 * target as f64 / nf,
                    100.0 * stopped as f64 / nf,
                    100.0 * m_cons,
                    100.0 * m_opt,
                    100.0 * mean(&|t| t.cons_thin),
                    by_year.len(),
                    100.0 * worst_month,
                    100.0 * median(trades.iter().map(|t| t.stop).collect()),
                    100.0 * median(trades.iter().map(|t| t.target).collect()),
                );
                out.push(json!({
                    "rule": rname, "level": lname, "filter": filter, "trades": n,
                    "target_hit": target, "stopped": stopped, "mean_cons": m_cons, "mean_opt": m_opt,
                    "t_cons": t_cons, "years_up": years_up, "years": by_year.len(),
                    "worst_month": worst_month, "growth_cons": growth, "median_capacity": cap,
                    "by_year": by_year.iter().map(|(y, v)| (y.to_string(), v.iter().sum::<f64>())).collect::<BTreeMap<_, _>>(),
                }));
            }
        }
    }
    let dir = std::path::Path::new("target/s28");
    std::fs::create_dir_all(dir)?;
    let stem = if holdout { "holdout" } else { "stage0" };
    std::fs::write(dir.join(format!("{stem}.md")), &md)?;
    std::fs::write(
        dir.join(format!("{stem}.json")),
        serde_json::to_string_pretty(&out)?,
    )?;
    println!("{md}");
    Ok(())
}

/// How often any tradeable share-day reaches the level's +10% move from the open at all: the
/// ceiling for every rule in this family. By yesterday's move (tenths) × volume multiple (thirds),
/// the best bucket is the most a selection rule built from yesterday could reach.
fn ceiling(
    dates: &[NaiveDate],
    bars: &[Vec<Option<Bar>>],
    open: &dyn Fn(NaiveDate) -> bool,
) -> anyhow::Result<()> {
    let levels: [(&str, Level, f64); 3] = [
        ("Safe", SAFE, 0.10),
        ("Medium", MEDIUM, 0.20),
        ("Aggressive", AGGRESSIVE, 0.30),
    ];
    // (level, side) → (yesterday's move, volume multiple, reached cons, reached opt)
    let mut obs: Vec<Vec<(f64, f64, bool, bool)>> = vec![Vec::new(); 6];
    for series in bars {
        for k in (NOISE_SESSIONS + 1)..dates.len() {
            if !open(dates[k]) {
                continue;
            }
            let (Some(t), Some(y)) = (series[k], series[k - 1]) else {
                continue;
            };
            let Some(hist) = before(series, k, NOISE_SESSIONS) else {
                continue;
            };
            let recent = &hist[NOISE_SESSIONS - MEDIAN_SESSIONS - 1..NOISE_SESSIONS - 1];
            let medval = median(recent.iter().map(|b| b.v * b.c).collect());
            let medvol = median(recent.iter().map(|b| b.v).collect());
            if medval < 1e7 || y.c < 20.0 || medvol <= 0.0 {
                continue;
            }
            let (yr, mult) = (y.c / y.pc - 1.0, y.v / medvol);
            for (i, (_, lv, q)) in levels.iter().enumerate() {
                for short in [false, true] {
                    let dips: Vec<f64> = hist
                        .iter()
                        .map(|b| {
                            if short {
                                b.h / b.o - 1.0
                            } else {
                                1.0 - b.l / b.o
                            }
                        })
                        .collect();
                    let d = quantile(dips, 1.0 - q).max(lv.risk_share / lv.leverage);
                    let g = TARGET * d / lv.risk_share;
                    let (hit, stop) = if short {
                        (t.l <= t.o * (1.0 - g), t.h >= t.o * (1.0 + d))
                    } else {
                        (t.h >= t.o * (1.0 + g), t.l <= t.o * (1.0 - d))
                    };
                    obs[2 * i + short as usize].push((yr, mult, hit && !stop, hit));
                }
            }
        }
    }
    let mut md = String::from(
        "# §28 ceiling: how often a share-day reaches the level's +10% move at all\n\n\
         Every share-day with a median traded value of at least ₹1 crore and a price of at least ₹20. \
         Buckets: yesterday's move in tenths × the volume multiple in thirds (30 buckets, each with \
         at least 500 share-days).\n\n| Level | Side | Share-days | Needs a move of (median) | Reached, stop not touched | Reached at all | Best bucket (reached at all) | Break-even |\n|---|---|---|---|---|---|---|---|\n",
    );
    for (i, (lname, lv, _)) in levels.iter().enumerate() {
        for short in [false, true] {
            let o = &obs[2 * i + short as usize];
            let n = o.len() as f64;
            let rate = |f: &dyn Fn(&(f64, f64, bool, bool)) -> bool| {
                o.iter().filter(|x| f(x)).count() as f64 / n
            };
            let cuts = |f: &dyn Fn(&(f64, f64, bool, bool)) -> f64, parts: usize| -> Vec<f64> {
                let mut v: Vec<f64> = o.iter().map(f).collect();
                v.sort_by(f64::total_cmp);
                (1..parts).map(|j| v[j * v.len() / parts]).collect()
            };
            let (rc, mc) = (cuts(&|x| x.0, 10), cuts(&|x| x.1, 3));
            let mut buckets: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
            for x in o {
                let b = (
                    rc.iter().filter(|&&c| x.0 >= c).count(),
                    mc.iter().filter(|&&c| x.1 >= c).count(),
                );
                let e = buckets.entry(b).or_default();
                e.0 += 1;
                e.1 += x.3 as usize;
            }
            let best = buckets
                .values()
                .filter(|(n, _)| *n >= 500)
                .map(|(n, h)| *h as f64 / *n as f64)
                .fold(0.0, f64::max);
            let need = TARGET / (TARGET + lv.risk_share);
            md += &format!(
                "| {lname} | {} | {} | {:.0}× the stop | {:.2}% | {:.2}% | {:.2}% | {:.1}% |\n",
                if short { "short" } else { "long" },
                o.len(),
                TARGET / lv.risk_share,
                100.0 * rate(&|x| x.2),
                100.0 * rate(&|x| x.3),
                100.0 * best,
                100.0 * (1.0 - need),
            );
        }
    }
    std::fs::create_dir_all("target/s28")?;
    std::fs::write("target/s28/ceiling.md", &md)?;
    println!("{md}");
    Ok(())
}

/// Round 2 (§28): the tightest stop each level's leverage allows, on 1-minute bars.
fn minutes(holdout: bool) -> anyhow::Result<()> {
    use gm_domain::analysis::learner::{SQUARE_OFF_BAR, day_of, minute_of};
    let dir = std::path::Path::new("target/upstox/1m");
    let open_year = |y: i32| {
        if holdout {
            y >= 2024
        } else {
            (2022..=2023).contains(&y)
        }
    };
    let levels: [(&str, Level); 3] = [
        ("Safe", SAFE),
        ("Medium", MEDIUM),
        ("Aggressive", AGGRESSIVE),
    ];
    // (level, fade) → per share-day results (day, |first move|, account result, outcome 0 stop 1 target 2 close)
    let mut res: Vec<Vec<(i64, f64, f64, u8)>> = vec![Vec::new(); 6];
    let mut shares: Vec<_> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    shares.sort();
    for share in shares {
        let mut files: Vec<_> = std::fs::read_dir(&share)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .collect();
        files.sort();
        // day → minute bars (minute, o, h, l, c)
        let mut days: BTreeMap<i64, Vec<(u32, f64, f64, f64, f64)>> = BTreeMap::new();
        for f in files {
            for line in std::fs::read_to_string(f)?.lines() {
                let x: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
                if x.len() != 6 || x[4] <= 0.0 || x[2] < x[3] {
                    continue;
                }
                let t = x[0] as i64;
                let m = minute_of(t);
                if (555..=SQUARE_OFF_BAR).contains(&m) {
                    days.entry(day_of(t))
                        .or_default()
                        .push((m, x[1], x[2], x[3], x[4]));
                }
            }
        }
        for (day, mut b) in days {
            let date = NaiveDate::from_num_days_from_ce_opt(day as i32 + 719_163).expect("a date");
            if !open_year(date.year()) {
                continue;
            }
            b.sort_by_key(|x| x.0);
            b.dedup_by_key(|x| x.0);
            // The first five minutes must all be there, and the 09:20 bar.
            if b.len() < 300 || b[0].0 != 555 || b[4].0 != 559 || b[5].0 != 560 {
                continue;
            }
            let first = b[4].4 / b[0].1 - 1.0;
            if first == 0.0 {
                continue;
            }
            let entry = b[5].1;
            for (i, (_, lv)) in levels.iter().enumerate() {
                for fade in [false, true] {
                    let long = (first > 0.0) != fade;
                    let d = lv.risk_share / lv.leverage;
                    let g = TARGET / lv.leverage;
                    let (stop, target) = if long {
                        (entry * (1.0 - d), entry * (1.0 + g))
                    } else {
                        (entry * (1.0 + d), entry * (1.0 - g))
                    };
                    let mv = |p: f64| {
                        if long {
                            p / entry - 1.0
                        } else {
                            1.0 - p / entry
                        }
                    };
                    let mut out = (mv(b.last().expect("bars").4), 2u8);
                    for &(_, o, h, l, _) in &b[5..] {
                        let (hit_s, hit_t) = if long {
                            (l <= stop, h >= target)
                        } else {
                            (h >= stop, l <= target)
                        };
                        if hit_s {
                            // A minute that opens past the stop fills at its open.
                            let past = if long { o < stop } else { o > stop };
                            out = (mv(if past { o } else { stop }), 0);
                            break;
                        }
                        if hit_t {
                            out = (g, 1);
                            break;
                        }
                    }
                    let acct = lv.leverage * out.0 - lv.leverage * EQUITY_INTRADAY.rate;
                    res[2 * i + fade as usize].push((day, first.abs(), acct, out.1));
                }
            }
        }
    }
    let mut md = format!(
        "# §28 round 2: the tightest stop, 1-minute bars ({})\n\nBar: |t| ≥ {:.2}.\n\n\
         | Level | Direction | Stop | Target | Share-days | Target first | Stopped | Mean (account) | One a day: trades | mean | t | days ≥ +10% | growth | years up | worst month |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        if holdout {
            "holdout 2024–26"
        } else {
            "design 2022–23"
        },
        gm_api::tries::bar()
    );
    let mut out = Vec::new();
    for (i, (lname, lv)) in levels.iter().enumerate() {
        for fade in [false, true] {
            let r = &res[2 * i + fade as usize];
            let n = r.len() as f64;
            let share = |o: u8| 100.0 * r.iter().filter(|x| x.3 == o).count() as f64 / n;
            let mean_all = r.iter().map(|x| x.2).sum::<f64>() / n;
            // One trade a day: the biggest first-5-minute move.
            let mut best: BTreeMap<i64, (f64, f64, u8)> = BTreeMap::new();
            for &(day, strength, acct, o) in r {
                let e = best.entry(day).or_insert((f64::MIN, 0.0, 0));
                if strength > e.0 {
                    *e = (strength, acct, o);
                }
            }
            let a: Vec<f64> = best.values().map(|x| x.1).collect();
            let m = a.len() as f64;
            let mean = a.iter().sum::<f64>() / m;
            let sd = (a.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
            let t = mean / (sd / m.sqrt());
            let tens = best.values().filter(|x| x.2 == 1).count();
            let growth: f64 = a.iter().map(|x| 1.0 + x).product();
            let mut years: BTreeMap<i32, f64> = BTreeMap::new();
            let mut months: BTreeMap<(i32, u32), f64> = BTreeMap::new();
            for (day, x) in &best {
                let dt =
                    NaiveDate::from_num_days_from_ce_opt(*day as i32 + 719_163).expect("a date");
                *years.entry(dt.year()).or_default() += x.1;
                *months.entry((dt.year(), dt.month())).or_default() += x.1;
            }
            let up = years.values().filter(|v| **v > 0.0).count();
            let worst = months.values().copied().fold(f64::INFINITY, f64::min);
            md += &format!(
                "| {lname} | {} | {:.2}% | {:.0}% | {} | {:.1}% | {:.1}% | {:+.3}% | {} | {:+.3}% | {t:.2} | {tens} ({:.1}%) | {growth:.2}× | {up} of {} | {:+.1}% |\n",
                if fade { "fade" } else { "flow" },
                100.0 * lv.risk_share / lv.leverage,
                100.0 * TARGET / lv.leverage,
                r.len(),
                share(1),
                share(0),
                100.0 * mean_all,
                a.len(),
                100.0 * mean,
                100.0 * tens as f64 / m,
                years.len(),
                100.0 * worst,
            );
            out.push(json!({"level": lname, "fade": fade, "share_days": r.len(), "target_first": share(1), "stopped": share(0), "mean_all": mean_all, "days": a.len(), "mean": mean, "t": t, "tens": tens, "growth": growth, "years": years}));
        }
    }
    std::fs::create_dir_all("target/s28")?;
    let stem = if holdout { "round2_holdout" } else { "round2" };
    std::fs::write(format!("target/s28/{stem}.md"), &md)?;
    std::fs::write(
        format!("target/s28/{stem}.json"),
        serde_json::to_string_pretty(&out)?,
    )?;
    println!("{md}");
    Ok(())
}

/// One share's session minutes by IST day: (minute, open, high, low, close, volume).
type Day = Vec<(u32, f64, f64, f64, f64, f64)>;

fn minute_days(share: &std::path::Path) -> anyhow::Result<BTreeMap<i64, Day>> {
    use gm_domain::analysis::learner::{SQUARE_OFF_BAR, day_of, minute_of};
    let mut files: Vec<_> = std::fs::read_dir(share)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    files.sort();
    let mut days: BTreeMap<i64, Day> = BTreeMap::new();
    for f in files {
        for line in std::fs::read_to_string(f)?.lines() {
            let x: Vec<f64> = line.split('\t').filter_map(|x| x.parse().ok()).collect();
            if x.len() != 6 || x[4] <= 0.0 || x[2] < x[3] {
                continue;
            }
            let m = minute_of(x[0] as i64);
            if (555..=SQUARE_OFF_BAR).contains(&m) {
                days.entry(day_of(x[0] as i64))
                    .or_default()
                    .push((m, x[1], x[2], x[3], x[4], x[5]));
            }
        }
    }
    for b in days.values_mut() {
        b.sort_by_key(|x| x.0);
        b.dedup_by_key(|x| x.0);
    }
    Ok(days)
}

fn date_of(day: i64) -> NaiveDate {
    NaiveDate::from_num_days_from_ce_opt(day as i32 + 719_163).expect("a date")
}

/// Round 3 (§28): the 5-minute opening-range breakout on the share in play.
fn orb(holdout: bool) -> anyhow::Result<()> {
    let round = if std::env::args().any(|a| a == "orb4") {
        "round 4, entered after a minute closes past the range"
    } else {
        "round 3"
    };
    /// The stop as a share of the 14-day ATR (Zarattini, Barbon & Aziz 2024).
    const ATR_STOP: f64 = 0.10;
    /// Sessions in the ATR and the average opening volume (the same paper).
    const ATR_SESSIONS: usize = 14;
    let open_year = |y: i32| {
        if holdout {
            y >= 2024
        } else {
            (2022..=2023).contains(&y)
        }
    };
    let levels: [(&str, Level); 3] = [
        ("Safe", SAFE),
        ("Medium", MEDIUM),
        ("Aggressive", AGGRESSIVE),
    ];
    // day → candidates (relative volume, results per variant: level × exit)
    let mut by_day: BTreeMap<i64, Vec<(f64, [Option<(f64, f64)>; 6])>> = BTreeMap::new();
    let mut shares: Vec<_> = std::fs::read_dir("target/upstox/1m")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    shares.sort();
    for share in shares {
        let days = minute_days(&share)?;
        // Each earlier day's (high, low, close, opening volume), in order.
        let mut past: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (&day, b) in &days {
            let full = b.len() >= 300 && b[0].0 == 555 && b[4].0 == 559;
            let hi = b.iter().map(|x| x.2).fold(f64::MIN, f64::max);
            let lo = b.iter().map(|x| x.3).fold(f64::MAX, f64::min);
            let vol5: f64 = b.iter().take_while(|x| x.0 < 560).map(|x| x.5).sum();
            if full && past.len() > ATR_SESSIONS && open_year(date_of(day).year()) {
                let w = &past[past.len() - ATR_SESSIONS..];
                let atr = (0..ATR_SESSIONS)
                    .map(|i| {
                        let prev_c = past[past.len() - ATR_SESSIONS - 1 + i].2;
                        (w[i].0 - w[i].1)
                            .max((w[i].0 - prev_c).abs())
                            .max((w[i].1 - prev_c).abs())
                    })
                    .sum::<f64>()
                    / ATR_SESSIONS as f64;
                let avg5 = w.iter().map(|x| x.3).sum::<f64>() / ATR_SESSIONS as f64;
                let (o5, c5) = (b[0].1, b[4].4);
                let or_hi = b[..5].iter().map(|x| x.2).fold(f64::MIN, f64::max);
                let or_lo = b[..5].iter().map(|x| x.3).fold(f64::MAX, f64::min);
                let rel = if avg5 > 0.0 { vol5 / avg5 } else { 0.0 };
                if rel >= 1.0 && c5 != o5 {
                    let long = c5 > o5;
                    let level_px = if long { or_hi } else { or_lo };
                    // Round 3: the first later minute that trades past the range, filled there.
                    // Round 4 (`orb4`): the next minute's open after a minute closes past it.
                    let confirm = std::env::args().any(|a| a == "orb4");
                    let fill = if confirm {
                        b[5..b.len() - 1]
                            .iter()
                            .position(|x| if long { x.4 > level_px } else { x.4 < level_px })
                            .map(|i| i + 1)
                    } else {
                        b[5..]
                            .iter()
                            .position(|x| if long { x.2 > level_px } else { x.3 < level_px })
                    };
                    let mut res = [None; 6];
                    if let Some(i) = fill {
                        let i = i + 5;
                        let entry = if confirm {
                            b[i].1
                        } else if long {
                            b[i].1.max(level_px)
                        } else {
                            b[i].1.min(level_px)
                        };
                        let mv = |p: f64| {
                            if long {
                                p / entry - 1.0
                            } else {
                                1.0 - p / entry
                            }
                        };
                        for (li, (_, lv)) in levels.iter().enumerate() {
                            let d = (ATR_STOP * atr / entry).max(lv.risk_share / lv.leverage);
                            let size = (lv.risk_share / d).min(lv.leverage);
                            let stop = if long {
                                entry * (1.0 - d)
                            } else {
                                entry * (1.0 + d)
                            };
                            for (ei, with_target) in [false, true].into_iter().enumerate() {
                                let g = TARGET / size;
                                let tgt = if long {
                                    entry * (1.0 + g)
                                } else {
                                    entry * (1.0 - g)
                                };
                                let mut out = mv(b.last().expect("bars").4);
                                // The entry minute itself can stop the trade after the fill.
                                for (j, x) in b[i..].iter().enumerate() {
                                    // The touch order inside the breakout minute is unknown (GM_S28_TOUCH,
                                    // a bound or an estimate, not a variant): `conservative` lets it stop
                                    // the trade, `optimistic` doesn't, `path` follows the usual bar path
                                    // (green: open, low, high, close; red: open, high, low, close), so
                                    // after a long's fill only the close (green) or the low (red) is left.
                                    let entry_stop = match std::env::var("GM_S28_TOUCH").as_deref()
                                    {
                                        Ok("optimistic") => false,
                                        Ok("path") => {
                                            let green = x.4 >= x.1;
                                            match (long, green) {
                                                (true, true) => x.4 <= stop,
                                                (true, false) => x.3 <= stop,
                                                (false, false) => x.4 >= stop,
                                                (false, true) => x.2 >= stop,
                                            }
                                        }
                                        _ => {
                                            if long {
                                                x.3 <= stop
                                            } else {
                                                x.2 >= stop
                                            }
                                        }
                                    };
                                    let hit_s = if j == 0 && !confirm {
                                        entry_stop
                                    } else if long {
                                        x.3 <= stop
                                    } else {
                                        x.2 >= stop
                                    };
                                    let hit_t =
                                        with_target && if long { x.2 >= tgt } else { x.3 <= tgt };
                                    if hit_s {
                                        let past_stop =
                                            j > 0 && if long { x.1 < stop } else { x.1 > stop };
                                        out = mv(if past_stop { x.1 } else { stop });
                                        break;
                                    }
                                    if hit_t {
                                        out = g;
                                        break;
                                    }
                                }
                                res[li * 2 + ei] = Some((
                                    size * out - size * EQUITY_INTRADAY.rate,
                                    size * out - size * CAPPED_COST,
                                ));
                            }
                        }
                    }
                    by_day.entry(day).or_default().push((rel, res));
                }
            }
            past.push((hi, lo, b.last().map_or(0.0, |x| x.4), vol5));
        }
    }
    let mut md = format!(
        "# §28 {round}: the opening-range breakout on the share in play ({})\n\nBar: |t| ≥ {:.2}. One trade a day: the share with the largest opening-volume multiple; a day whose pick never breaks out has no trade.\n\n\
         | Level | Exit | Days | Trades | Win rate | Mean (account) | t | Days ≥ +10% | Growth | Years up | Worst month | Mean at 0.065% cost |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        if holdout {
            "holdout 2024–26"
        } else {
            "design 2022–23"
        },
        gm_api::tries::bar()
    );
    let mut out = Vec::new();
    for (li, (lname, lv)) in levels.iter().enumerate() {
        for (ei, ename) in ["the close", "+10% or the close"].iter().enumerate() {
            let v = li * 2 + ei;
            let mut a: Vec<(i64, f64)> = Vec::new();
            let mut cheap_sum = 0.0;
            for (&day, c) in &by_day {
                let pick = c
                    .iter()
                    .max_by(|x, y| x.0.total_cmp(&y.0))
                    .expect("non-empty");
                if let Some((r, cheap)) = pick.1[v] {
                    a.push((day, r));
                    cheap_sum += cheap;
                }
            }
            let m = a.len() as f64;
            let mean = a.iter().map(|x| x.1).sum::<f64>() / m;
            let sd = (a.iter().map(|x| (x.1 - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
            let t = mean / (sd / m.sqrt());
            let wins = a.iter().filter(|x| x.1 > 0.0).count() as f64 / m;
            let tens = a
                .iter()
                .filter(|x| x.1 >= TARGET - 1e-9 - lv.leverage * EQUITY_INTRADAY.rate)
                .count();
            let growth: f64 = a.iter().map(|x| 1.0 + x.1).product();
            let mut years: BTreeMap<i32, f64> = BTreeMap::new();
            let mut months: BTreeMap<(i32, u32), f64> = BTreeMap::new();
            for (day, r) in &a {
                let dt = date_of(*day);
                *years.entry(dt.year()).or_default() += r;
                *months.entry((dt.year(), dt.month())).or_default() += r;
            }
            let up = years.values().filter(|x| **x > 0.0).count();
            let worst = months.values().copied().fold(f64::INFINITY, f64::min);
            let cheap = cheap_sum / m;
            md += &format!(
                "| {lname} | {ename} | {} | {} | {:.0}% | {:+.3}% | {t:.2} | {tens} ({:.1}%) | {growth:.2}× | {up} of {} | {:+.1}% | {:+.3}% |\n",
                by_day.len(),
                a.len(),
                100.0 * wins,
                100.0 * mean,
                100.0 * tens as f64 / m,
                years.len(),
                100.0 * worst,
                100.0 * cheap,
            );
            out.push(json!({"level": lname, "exit": ename, "trades": a.len(), "mean": mean, "t": t, "win_rate": wins, "tens": tens, "growth": growth, "years": years, "worst_month": worst}));
        }
    }
    std::fs::create_dir_all("target/s28")?;
    let file = if std::env::args().any(|a| a == "orb4") {
        "round4"
    } else {
        "round3"
    };
    let stem = if holdout {
        format!("{file}_holdout")
    } else {
        file.to_string()
    };
    std::fs::write(format!("target/s28/{stem}.md"), &md)?;
    std::fs::write(
        format!("target/s28/{stem}.json"),
        serde_json::to_string_pretty(&out)?,
    )?;
    println!("{md}");
    Ok(())
}

/// Round 3 through the shared rule (`analysis::flow`, the live record's code) on the same minutes:
/// it should land near the path reading (it counts opening volume from 09:16, as the live feed
/// must, and a minute touching both the stop and the target follows the bar's path).
fn flow_check(holdout: bool) -> anyhow::Result<()> {
    use gm_domain::analysis::flow::{self, Ride};
    use gm_domain::analysis::replay::Candle;
    let open_year = |y: i32| {
        if holdout {
            y >= 2024
        } else {
            (2022..=2023).contains(&y)
        }
    };
    let levels = [
        ("Safe", SAFE),
        ("Medium", MEDIUM),
        ("Aggressive", AGGRESSIVE),
    ];
    // day → (multiple, result per level, without and with the +10% exit … the rule always has it)
    let mut by_day: BTreeMap<i64, Vec<(f64, [Option<f64>; 3])>> = BTreeMap::new();
    let mut shares: Vec<_> = std::fs::read_dir("target/upstox/1m")?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    shares.sort();
    for share in shares {
        let days = minute_days(&share)?;
        let keys: Vec<i64> = days.keys().copied().collect();
        for (i, &day) in keys.iter().enumerate() {
            if !open_year(date_of(day).year()) || i < 20 {
                continue;
            }
            let b = &days[&day];
            if b.len() < 300 {
                continue;
            }
            let candle = |x: &(u32, f64, f64, f64, f64, f64), d: i64| {
                let t = d * 86_400 - 19_800 + x.0 as i64 * 60;
                Candle {
                    t,
                    end: t + 60,
                    open: x.1,
                    high: x.2,
                    low: x.3,
                    close: x.4,
                }
            };
            let (mut hc, mut hv) = (Vec::new(), Vec::new());
            for &d in &keys[i.saturating_sub(flow::ATR_SESSIONS + 2)..i] {
                for x in &days[&d] {
                    hc.push(candle(x, d));
                    hv.push(x.5);
                }
            }
            let Some(setup) = flow::setup(&hc, &hv) else {
                continue;
            };
            let first: Vec<_> = b.iter().take(5).map(|x| candle(x, day)).collect();
            let fv: Vec<f64> = b.iter().take(5).map(|x| x.5).collect();
            let Some(pick) = flow::in_play(&first, &fv, &setup) else {
                continue;
            };
            let mut res = [None; 3];
            for (li, (_, lv)) in levels.iter().enumerate() {
                let mut r = Ride::new(&pick, setup.atr, lv);
                for x in &b[5..] {
                    r.minute(&candle(x, day));
                }
                r.close(b.last().expect("bars").4);
                res[li] = r.result(EQUITY_INTRADAY.rate);
            }
            by_day.entry(day).or_default().push((pick.multiple, res));
        }
    }
    let mut md = format!(
        "# §28 round 3 through `analysis::flow` ({})\n\n| Level | Trades | Mean | t | Days ≥ +10% | Growth |\n|---|---|---|---|---|---|\n",
        if holdout {
            "holdout 2024–26"
        } else {
            "design 2022–23"
        }
    );
    for (li, (lname, lv)) in levels.iter().enumerate() {
        let a: Vec<f64> = by_day
            .values()
            .filter_map(|c| {
                c.iter()
                    .max_by(|x, y| x.0.total_cmp(&y.0))
                    .and_then(|p| p.1[li])
            })
            .collect();
        let m = a.len() as f64;
        let mean = a.iter().sum::<f64>() / m;
        let sd = (a.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (m - 1.0)).sqrt();
        let tens = a
            .iter()
            .filter(|x| **x >= TARGET - lv.leverage * EQUITY_INTRADAY.rate - 1e-9)
            .count();
        let growth: f64 = a.iter().map(|x| 1.0 + x).product();
        md += &format!(
            "| {lname} | {} | {:+.3}% | {:.2} | {tens} | {growth:.2}× |\n",
            a.len(),
            100.0 * mean,
            mean / (sd / m.sqrt())
        );
    }
    println!("{md}");
    Ok(())
}
