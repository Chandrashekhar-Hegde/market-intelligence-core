//! Does the lean, or any one of its votes, beat the average NSE share? (0.26) `cargo run
//! --release -p gm-api --bin lean_study` (reads `target/five_star/days`; writes
//! `target/lean_study/results.{json,md}`).
//!
//! `-- --market us` (0.28) runs the same test on today's S&P 500 members from Yahoo's adjusted
//! daily bars (10 years, cached in `target/lean_study_us/bars`; writes `target/lean_study_us`).
//! Survivorship: only today's members, so falling shares that left the index are missing; the
//! benchmark is the average of the same members, which takes most of that bias out of the gaps.
//!
//! Fixes the 0.20 study's weak points:
//! - **Universe:** at each date, the shares that traded ₹1 crore on a typical day of the 20
//!   before it (not today's list).
//! - **Outcomes:** crashes and delistings are kept: a share that stops trading ends at its last
//!   trade.
//! - **Independence:** only the first session of each month, so windows barely overlap. t is the
//!   mean of each month's average over its standard error.
//! - **Benchmark:** each result is measured against the average eligible share that day (equal
//!   weight), so a rising market isn't counted as skill.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::lean::{self, State};
use serde_json::{Value, json};

const MIN_VALUE: f64 = 1e7;
const HORIZON: usize = lean::HORIZON;
const COST: f64 = gm_domain::analysis::signals::ROUND_TRIP_COST;
/// The recent window reported beside the halves: the last three years of month starts.
const RECENT_MONTHS: usize = 36;
/// A spread of monthly gaps under this is rounding, not data (a real group's is about 0.03).
const NO_SPREAD: f64 = 1e-9;

struct Row {
    session: usize,
    close: f64,
    prev_close: f64,
    value: f64,
}

/// Session dates, and each share's rows by symbol.
type Sessions = (Vec<NaiveDate>, HashMap<String, Vec<Row>>);

/// Today's S&P 500 members' adjusted daily bars as the NSE files' shape: session dates, and per
/// share its rows (previous close is the previous adjusted close, so splits and dividends are in).
fn us_series(dir: &Path) -> anyhow::Result<Sessions> {
    use gm_integrations::yahoo::{ChartData, YahooClient};
    std::fs::create_dir_all(dir)?;
    let symbols: Vec<String> = include_str!("../index_members/us.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split('\t').next().map(String::from))
        .collect();
    let yahoo = YahooClient::new("https://query1.finance.yahoo.com");
    let rt = tokio::runtime::Runtime::new()?;
    let mut charts: Vec<(String, ChartData)> = Vec::new();
    for (k, sym) in symbols.iter().enumerate() {
        let path = dir.join(format!("{sym}.json"));
        let chart = match std::fs::read_to_string(&path) {
            Ok(t) => serde_json::from_str(&t).ok(),
            Err(_) => {
                let c = rt
                    .block_on(yahoo.chart(sym, "10y"))
                    .ok()
                    .map(|c| (*c).clone());
                if let Some(c) = &c {
                    std::fs::write(&path, serde_json::to_string(c)?)?;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
                c
            }
        };
        if k % 100 == 0 {
            eprintln!("  {k}/{}", symbols.len());
        }
        if let Some(c) = chart {
            charts.push((sym.clone(), c));
        }
    }
    let mut dates: Vec<NaiveDate> = charts
        .iter()
        .flat_map(|(_, c)| c.bars.iter().map(|b| b.date))
        .collect();
    dates.sort();
    dates.dedup();
    let index: HashMap<NaiveDate, usize> = dates.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    let mut series = HashMap::new();
    for (sym, c) in charts {
        let rows: Vec<Row> = c
            .bars
            .windows(2)
            .filter(|w| w[0].adjusted_close() > 0.0 && w[1].adjusted_close() > 0.0)
            .map(|w| Row {
                session: index[&w[1].date],
                close: w[1].adjusted_close(),
                prev_close: w[0].adjusted_close(),
                value: w[1].close * w[1].volume as f64,
            })
            .collect();
        series.insert(sym, rows);
    }
    Ok((dates, series))
}

/// NSE's daily files as session dates and each share's rows.
fn nse_series() -> anyhow::Result<Sessions> {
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
    // NSE's name for each listing, from the files that carry one (8th column, newer files):
    // many ETFs' symbols carry no marker (MON100, HDFCGOLD, MOSILVER), only their names do.
    let mut names: HashMap<String, String> = HashMap::new();
    for (k, f) in files.iter().enumerate() {
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if let Some(name) = v.get(7).filter(|x| !x.is_empty()) {
                names.insert(v[0].to_string(), name.to_string());
            }
            if let (Some(close), Some(prev_close), Some(volume)) = (n(4), n(5), n(6))
                && close > 0.0
                && prev_close > 0.0
            {
                series.entry(v[0].to_string()).or_default().push(Row {
                    session: k,
                    close,
                    prev_close,
                    value: close * volume,
                });
            }
        }
    }
    let before = series.len();
    series.retain(|sym, _| {
        !gm_domain::analysis::screen::is_etf(sym, names.get(sym).map(String::as_str))
    });
    eprintln!(
        "{} listings, {} ETFs left out ({} named)",
        series.len(),
        before - series.len(),
        names.len()
    );
    Ok((dates, series))
}

fn main() -> anyhow::Result<()> {
    let us = std::env::args().any(|a| a == "us");
    let out = Path::new(if us {
        "target/lean_study_us"
    } else {
        "target/lean_study"
    });
    std::fs::create_dir_all(out)?;
    let (dates, series) = if us {
        us_series(&out.join("bars"))?
    } else {
        nse_series()?
    };
    let month_starts: Vec<usize> = (1..dates.len())
        .filter(|&i| dates[i].month() != dates[i - 1].month() && dates[i].year() >= 2016)
        .collect();
    let last = dates.len() - 1;
    // (session, pattern, forward net return)
    let mut obs: Vec<(usize, lean::Pattern, f64)> = Vec::new();
    // (session, 12-1 momentum, forward net return): for the top-tenth test (0.29).
    let mut mom: Vec<(usize, f64, f64)> = Vec::new();
    // 0.32: (session, pattern, forward net return, the share's own record agrees). "Agrees":
    // on its own past days with today's pattern, the share rose more than costs within a month
    // at least as often as on any of its days, counting only days whose month had ended by then
    // (no look-ahead), with the app's fallback to trend and momentum below 10 months of days.
    let mut own: Vec<(usize, lean::Pattern, f64, bool)> = Vec::new();
    for rows in series.values() {
        if rows.len() < 300 {
            continue;
        }
        let mut level = vec![rows[0].close; rows.len()];
        for k in 1..rows.len() {
            let r = gm_domain::quality::real_move(rows[k].close, rows[k].prev_close).exp();
            level[k] = level[k - 1] * if r.is_finite() && r > 0.0 { r } else { 1.0 };
        }
        let pats = lean::patterns(&level);
        // Whether each day's next HORIZON sessions rose more than costs (known HORIZON days on).
        let rose: Vec<Option<bool>> = (0..level.len())
            .map(|k| level.get(k + HORIZON).map(|l| l / level[k] - 1.0 > COST))
            .collect();
        let at: HashMap<usize, usize> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.session, i))
            .collect();
        for &s in &month_starts {
            let Some(&i) = at.get(&s) else { continue };
            let Some(p) = pats[i] else { continue };
            if i < 20 || s + HORIZON > last {
                continue;
            }
            let mut v: Vec<f64> = rows[i - 20..i].iter().map(|r| r.value).collect();
            v.sort_by(f64::total_cmp);
            if v[10] < MIN_VALUE {
                continue;
            }
            // The level HORIZON sessions on, or at the last trade if it stopped before then.
            let end = rows[i + 1..]
                .iter()
                .zip(&level[i + 1..])
                .take_while(|(r, _)| r.session <= s + HORIZON)
                .last();
            let fwd = end.map_or(0.0, |(_, l)| l / level[i] - 1.0);
            obs.push((s, p, fwd - COST));
            {
                let (mut full, mut part, mut any) =
                    ((0usize, 0usize), (0usize, 0usize), (0usize, 0usize));
                for k in 0..i.saturating_sub(HORIZON) {
                    let (Some(q), Some(up)) = (pats[k], rose[k]) else {
                        continue;
                    };
                    any.0 += 1;
                    any.1 += usize::from(up);
                    if q == p {
                        full.0 += 1;
                        full.1 += usize::from(up);
                    }
                    if q[..2] == p[..2] {
                        part.0 += 1;
                        part.1 += usize::from(up);
                    }
                }
                let mine = if full.0 >= lean::MIN_MONTHS * HORIZON {
                    full
                } else {
                    part
                };
                if mine.0 > 0 && any.0 > 0 {
                    let agrees = mine.1 as f64 / mine.0 as f64 >= any.1 as f64 / any.0 as f64;
                    own.push((s, p, fwd - COST, agrees));
                }
            }
            if i >= gm_domain::analysis::lean::MOMENTUM_DAYS {
                mom.push((
                    s,
                    level[i - gm_domain::analysis::lean::SKIP_DAYS]
                        / level[i - gm_domain::analysis::lean::MOMENTUM_DAYS]
                        - 1.0,
                    fwd - COST,
                ));
            }
        }
    }
    // 0.29: Buy now in a falling market. Absolute money after costs (what a buyer keeps), by
    // NIFTY's state at the month start: under its 200-day average, or down 3% or more over the
    // last 5 sessions. NSE only (the index files sit beside the day files).
    if !us {
        let nifty: Vec<f64> = dates
            .iter()
            .map(|d| {
                std::fs::read_to_string(format!("target/five_star/days/{d}.idx"))
                    .ok()
                    .and_then(|t| gm_integrations::bhavcopy::parse_indices(&t))
                    .map_or(f64::NAN, |v| v[0])
            })
            .collect();
        let state = |s: usize| -> Option<(bool, bool)> {
            let w: Vec<f64> = nifty[s.checked_sub(199)?..=s]
                .iter()
                .copied()
                .filter(|x| x.is_finite())
                .collect();
            let (now, before) = (nifty[s], nifty[s.checked_sub(5)?]);
            (w.len() >= 150 && now.is_finite() && before.is_finite()).then(|| {
                (
                    now < w.iter().sum::<f64>() / w.len() as f64,
                    now / before - 1.0 <= -0.03,
                )
            })
        };
        let buy = |p: &lean::Pattern| {
            p[0] == State::For && p[1] == State::For && p[2] == State::For && p[3] != State::Against
        };
        type Pick = fn((bool, bool)) -> bool;
        let cases: [(&str, Pick); 4] = [
            ("NIFTY above its 200-day average", |m| !m.0),
            ("NIFTY under its 200-day average", |m| m.0),
            ("NIFTY down 3% or more in 5 sessions", |m| m.1),
            ("Any market", |_| true),
        ];
        let mut md = String::from(
            "| Buy now, when | Share-months | Months | Rose after costs | Month after costs | t (months) |\n|---|---|---|---|---|---|\n",
        );
        for (name, pick) in cases {
            let mut by_month: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
            for (s, p, r) in &obs {
                if buy(p) && state(*s).is_some_and(pick) {
                    by_month.entry(*s).or_default().push(*r);
                }
            }
            let all: Vec<f64> = by_month.values().flatten().copied().collect();
            let means: Vec<f64> = by_month
                .values()
                .map(|v| v.iter().sum::<f64>() / v.len() as f64)
                .collect();
            let n = means.len() as f64;
            let m = means.iter().sum::<f64>() / n.max(1.0);
            let sd =
                (means.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
            md += &format!(
                "| {name} | {} | {} | {:.1}% | {:+.2}% | {:.1} |\n",
                all.len(),
                means.len(),
                all.iter().filter(|x| **x > 0.0).count() as f64 / all.len().max(1) as f64 * 100.0,
                m * 100.0,
                if sd > 0.0 { m / (sd / n.sqrt()) } else { 0.0 }
            );
        }
        std::fs::write(out.join("market_state.md"), &md)?;
        println!("{md}");
    }
    // 0.29: the momentum list's test, as on NSE (bin/physics): each month the top tenth of
    // eligible shares by 12-1 momentum against the average eligible share, t over months.
    {
        let mut months: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
        for (s, m, r) in &mom {
            if m.is_finite() {
                months.entry(*s).or_default().push((*m, *r));
            }
        }
        let gaps: Vec<(usize, f64)> = months
            .iter()
            .filter(|(_, v)| v.len() >= 50)
            .map(|(s, v)| {
                let mut v = v.clone();
                v.sort_by(|a, b| b.0.total_cmp(&a.0));
                let avg = v.iter().map(|x| x.1).sum::<f64>() / v.len() as f64;
                let top = &v[..v.len() / 10];
                (
                    *s,
                    top.iter().map(|x| x.1).sum::<f64>() / top.len() as f64 - avg,
                )
            })
            .collect();
        let stat = |g: &[f64]| {
            let n = g.len() as f64;
            let m = g.iter().sum::<f64>() / n.max(1.0);
            let sd = (g.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
            (m, if sd > 0.0 { m / (sd / n.sqrt()) } else { 0.0 })
        };
        let all: Vec<f64> = gaps.iter().map(|g| g.1).collect();
        let half = |early: bool| -> Vec<f64> {
            gaps.iter()
                .filter(|(s, _)| (dates[*s].year() <= 2020) == early)
                .map(|g| g.1)
                .collect()
        };
        let (m, t) = stat(&all);
        let (a, ta) = stat(&half(true));
        let (b, tb) = stat(&half(false));
        let line = format!(
            "| Top tenth by 12-1 momentum, against the average share | {} months | {:+.2}% a month (t {:.1}) | 2016-20 {:+.2}% (t {:.1}) | 2021-26 {:+.2}% (t {:.1}) |\n",
            all.len(),
            m * 100.0,
            t,
            a * 100.0,
            ta,
            b * 100.0,
            tb
        );
        std::fs::write(out.join("momentum.md"), &line)?;
        println!("{line}");
    }
    // The average eligible share each month.
    let mut market: HashMap<usize, (f64, usize)> = HashMap::new();
    for (s, _, r) in &obs {
        let e = market.entry(*s).or_default();
        e.0 += r;
        e.1 += 1;
    }
    let avg = |s: usize| market.get(&s).map_or(0.0, |(t, n)| t / *n as f64);
    // 0.32: does the share's own record add anything to the pooled lean? Each group split by
    // whether its own record agrees, against the average eligible share the same month.
    {
        fn buy(p: &lean::Pattern) -> bool {
            p[0] == State::For && p[1] == State::For && p[2] == State::For && p[3] != State::Against
        }
        fn avoid(p: &lean::Pattern) -> bool {
            p[0] == State::Against && (p[1] == State::Against || p[3] == State::Against)
        }
        type Pick = fn(&(usize, lean::Pattern, f64, bool)) -> bool;
        let mut md = String::from(
            "| Group | Own record | Share-months | Months | Against the average share | t (months) | 2016-20 | 2021-26 |\n|---|---|---|---|---|---|---|---|\n",
        );
        let rows: [(&str, &str, Pick); 6] = [
            ("Buy now", "agrees (at or above its any-day rate)", |o| {
                buy(&o.1) && o.3
            }),
            ("Buy now", "disagrees (below its any-day rate)", |o| {
                buy(&o.1) && !o.3
            }),
            ("Buy now", "either", |o| buy(&o.1)),
            ("Avoid", "agrees (below its any-day rate)", |o| {
                avoid(&o.1) && !o.3
            }),
            ("Avoid", "disagrees (at or above its any-day rate)", |o| {
                avoid(&o.1) && o.3
            }),
            ("Avoid", "either", |o| avoid(&o.1)),
        ];
        for (group, which, pick) in rows {
            let mut by: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
            for o in own.iter().filter(|o| pick(o)) {
                by.entry(o.0).or_default().push(o.2 - avg(o.0));
            }
            let stat = |early: Option<bool>| {
                let m: Vec<f64> = by
                    .iter()
                    .filter(|(s, _)| early.is_none_or(|e| (dates[**s].year() <= 2020) == e))
                    .map(|(_, v)| v.iter().sum::<f64>() / v.len() as f64)
                    .collect();
                let n = m.len() as f64;
                let mean = m.iter().sum::<f64>() / n.max(1.0);
                let sd =
                    (m.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
                (
                    mean,
                    if sd > 0.0 {
                        mean / (sd / n.sqrt())
                    } else {
                        0.0
                    },
                )
            };
            let (m, t) = stat(None);
            let (a, ta) = stat(Some(true));
            let (b, tb) = stat(Some(false));
            md += &format!(
                "| {group} | {which} | {} | {} | {:+.2}% a month | {t:.1} | {:+.2}% (t {ta:.1}) | {:+.2}% (t {tb:.1}) |\n",
                by.values().map(Vec::len).sum::<usize>(),
                by.len(),
                m * 100.0,
                a * 100.0,
                b * 100.0
            );
        }
        std::fs::write(out.join("own_record.md"), &md)?;
        println!("{md}");
    }
    type Test = fn(&lean::Pattern) -> bool;
    let groups: [(&str, Test); 12] = [
        ("Every share (the benchmark)", |_| true),
        ("Trend: above its 200-day average", |p| p[0] == State::For),
        ("Trend: below its 200-day average", |p| {
            p[0] == State::Against
        }),
        ("Momentum: up over the year", |p| p[1] == State::For),
        ("Momentum: down over the year", |p| p[1] == State::Against),
        ("Swings: calm", |p| p[2] == State::For),
        ("Swings: stormy", |p| p[2] == State::Against),
        ("A big fall this month", |p| p[3] == State::Against),
        ("Rising (trend and momentum up), any swings", |p| {
            p[0] == State::For && p[1] == State::For
        }),
        ("Rising and calm: the lean's Buy now", |p| {
            p[0] == State::For && p[1] == State::For && p[2] == State::For && p[3] != State::Against
        }),
        ("Rising but stormy or after a fall", |p| {
            p[0] == State::For
                && p[1] == State::For
                && (p[2] != State::For || p[3] == State::Against)
        }),
        ("Falling: the lean's Avoid", |p| {
            p[0] == State::Against && (p[1] == State::Against || p[3] == State::Against)
        }),
    ];
    let mut rows = Vec::new();
    for (name, test) in groups {
        let mut by_month: BTreeMap<usize, (f64, f64, usize)> = BTreeMap::new();
        for (s, _, r) in obs.iter().filter(|o| test(&o.1)) {
            let e = by_month.entry(*s).or_default();
            e.0 += r;
            e.1 += r - avg(*s);
            e.2 += 1;
        }
        let n: usize = by_month.values().map(|v| v.2).sum();
        let ex: Vec<(usize, f64)> = by_month
            .iter()
            .map(|(s, v)| (*s, v.1 / v.2 as f64))
            .collect();
        let stat = |xs: &[f64]| -> (f64, f64) {
            let m = xs.iter().sum::<f64>() / xs.len().max(1) as f64;
            let sd = (xs.iter().map(|x| (x - m).powi(2)).sum::<f64>()
                / (xs.len() as f64 - 1.0).max(1.0))
            .sqrt();
            // The benchmark row is every share against itself: its gaps are rounding noise
            // (about 1e-18), and noise over noise read as t 3.6. No real spread, no t.
            (
                m,
                if sd > NO_SPREAD {
                    m / sd * (xs.len() as f64).sqrt()
                } else {
                    0.0
                },
            )
        };
        let all: Vec<f64> = ex.iter().map(|x| x.1).collect();
        let first: Vec<f64> = ex
            .iter()
            .filter(|x| dates[x.0].year() <= 2020)
            .map(|x| x.1)
            .collect();
        let second: Vec<f64> = ex
            .iter()
            .filter(|x| dates[x.0].year() >= 2021)
            .map(|x| x.1)
            .collect();
        // The last RECENT_MONTHS months: does the edge still hold now, not only on average?
        let recent: Vec<f64> = ex.iter().rev().take(RECENT_MONTHS).map(|x| x.1).collect();
        let (m, t) = stat(&all);
        let (m1, t1) = stat(&first);
        let (m2, t2) = stat(&second);
        let (mr, tr) = stat(&recent);
        let net = by_month.values().map(|v| v.0).sum::<f64>() / n.max(1) as f64;
        let rose = obs.iter().filter(|o| test(&o.1) && o.2 > 0.0).count() as f64 / n.max(1) as f64;
        rows.push(json!({
            "group": name, "n": n, "months": by_month.len(), "rose_after_costs": rose,
            "net_month": net, "over_average_month": m, "t": t,
            "over_average_2016_20": m1, "t_2016_20": t1,
            "over_average_2021_26": m2, "t_2021_26": t2,
            "over_average_recent": mr, "t_recent": tr, "recent_months": recent.len(),
        }));
    }
    // Sell signals (0.26): on every eligible day, does a share that (a) fell more than twice
    // its usual daily move while under its 200-day average, or (b) closed 10% or more under its
    // highest close of the last 21 sessions, do worse than the average share over the next 5
    // and 21 sessions? Selling is worth it only if it keeps doing worse.
    let mut daily: HashMap<usize, Vec<(f64, f64, bool, bool)>> = HashMap::new();
    for rows in series.values() {
        if rows.len() < 300 {
            continue;
        }
        let mut level = vec![rows[0].close; rows.len()];
        for k in 1..rows.len() {
            let r = gm_domain::quality::real_move(rows[k].close, rows[k].prev_close).exp();
            level[k] = level[k - 1] * if r.is_finite() && r > 0.0 { r } else { 1.0 };
        }
        let mut sum200 = 0.0;
        for i in 0..rows.len() {
            sum200 += level[i];
            if i >= 200 {
                sum200 -= level[i - 200];
            }
            let s = rows[i].session;
            if i < 250 || dates[s].year() < 2016 || s + HORIZON > last {
                continue;
            }
            let mut v: Vec<f64> = rows[i - 20..i].iter().map(|r| r.value).collect();
            v.sort_by(f64::total_cmp);
            if v[10] < MIN_VALUE {
                continue;
            }
            let r: Vec<f64> = (i - 249..=i)
                .map(|k| (level[k] / level[k - 1]).ln())
                .collect();
            let sd = (r[..249].iter().map(|x| x * x).sum::<f64>() / 249.0).sqrt();
            let urgent = r[249] <= -2.0 * sd && level[i] < sum200 / 200.0;
            let high = level[i - 20..=i].iter().copied().fold(0.0, f64::max);
            let trail = level[i] <= 0.9 * high;
            let fwd = |h: usize| {
                rows[i + 1..]
                    .iter()
                    .zip(&level[i + 1..])
                    .take_while(|(x, _)| x.session <= s + h)
                    .last()
                    .map_or(0.0, |(_, l)| l / level[i] - 1.0)
            };
            daily
                .entry(s)
                .or_default()
                .push((fwd(5), fwd(HORIZON), urgent, trail));
        }
    }
    let mut sells = Vec::new();
    for (name, pick) in [
        ("Fell 2× its usual day, under its 200-day average", 0usize),
        ("10% or more under its highest close of the last month", 1),
    ] {
        let mut ex5: Vec<(usize, f64)> = Vec::new();
        let mut ex21: Vec<(usize, f64)> = Vec::new();
        let mut n = 0;
        for (s, v) in &daily {
            let m5 = v.iter().map(|x| x.0).sum::<f64>() / v.len() as f64;
            let m21 = v.iter().map(|x| x.1).sum::<f64>() / v.len() as f64;
            let hit: Vec<&(f64, f64, bool, bool)> = v
                .iter()
                .filter(|x| if pick == 0 { x.2 } else { x.3 })
                .collect();
            if hit.is_empty() {
                continue;
            }
            n += hit.len();
            ex5.push((
                *s,
                hit.iter().map(|x| x.0).sum::<f64>() / hit.len() as f64 - m5,
            ));
            ex21.push((
                *s,
                hit.iter().map(|x| x.1).sum::<f64>() / hit.len() as f64 - m21,
            ));
        }
        // By month: each month's average of its days, then t over months.
        let monthly = |e: &[(usize, f64)]| -> (f64, f64, f64, f64) {
            let mut by: BTreeMap<(i32, u32), (f64, usize)> = BTreeMap::new();
            for (s, x) in e {
                let k = by.entry((dates[*s].year(), dates[*s].month())).or_default();
                k.0 += x;
                k.1 += 1;
            }
            let xs: Vec<((i32, u32), f64)> =
                by.into_iter().map(|(k, v)| (k, v.0 / v.1 as f64)).collect();
            let all: Vec<f64> = xs.iter().map(|x| x.1).collect();
            let m = all.iter().sum::<f64>() / all.len().max(1) as f64;
            let sd = (all.iter().map(|x| (x - m).powi(2)).sum::<f64>()
                / (all.len() as f64 - 1.0).max(1.0))
            .sqrt();
            let half = |f: &dyn Fn(i32) -> bool| {
                let v: Vec<f64> = xs.iter().filter(|x| f(x.0.0)).map(|x| x.1).collect();
                v.iter().sum::<f64>() / v.len().max(1) as f64
            };
            (
                m,
                if sd > 0.0 {
                    m / sd * (all.len() as f64).sqrt()
                } else {
                    0.0
                },
                half(&|y| y <= 2020),
                half(&|y| y >= 2021),
            )
        };
        let (m5, t5, a5, b5) = monthly(&ex5);
        let (m21, t21, a21, b21) = monthly(&ex21);
        sells.push(json!({ "signal": name, "days": n, "over_average_5": m5, "t_5": t5, "over_average_21": m21, "t_21": t21,
            "over_average_21_2016_20": a21, "over_average_21_2021_26": b21, "over_average_5_2016_20": a5, "over_average_5_2021_26": b5 }));
    }
    let result = json!({ "first": dates.first(), "last": dates.last(), "horizon": HORIZON, "cost": COST, "rows": rows, "sell_signals": sells });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    let pct = |v: &Value| format!("{:+.2}%", v.as_f64().unwrap_or(0.0) * 100.0);
    let mut md = String::from(
        "| Group | Share-months | Rose after costs | Month after costs | Over the average share | t (months) | 2016-20 | 2021-26 |\n|---|---|---|---|---|---|---|---|\n",
    );
    for r in &rows {
        md.push_str(&format!(
            "| {} | {} | {:.1}% | {} | {} | {:.1} | {} | {} |\n",
            r["group"].as_str().unwrap_or(""),
            r["n"],
            r["rose_after_costs"].as_f64().unwrap_or(0.0) * 100.0,
            pct(&r["net_month"]),
            pct(&r["over_average_month"]),
            r["t"].as_f64().unwrap_or(0.0),
            pct(&r["over_average_2016_20"]),
            pct(&r["over_average_2021_26"])
        ));
    }
    md.push_str("\n## Sell signals: what the next sessions did against the average share\n\n| Signal | Days | Next 5 sessions | t | Next 21 sessions | t | 21: 2016-20 | 21: 2021-26 |\n|---|---|---|---|---|---|---|---|\n");
    for r in result["sell_signals"].as_array().into_iter().flatten() {
        md.push_str(&format!(
            "| {} | {} | {} | {:.1} | {} | {:.1} | {} | {} |\n",
            r["signal"].as_str().unwrap_or(""),
            r["days"],
            pct(&r["over_average_5"]),
            r["t_5"].as_f64().unwrap_or(0.0),
            pct(&r["over_average_21"]),
            r["t_21"].as_f64().unwrap_or(0.0),
            pct(&r["over_average_21_2016_20"]),
            pct(&r["over_average_21_2021_26"])
        ));
    }
    std::fs::write(out.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
