//! Does any day trade pay on NSE after costs? (0.24) `cargo run --release -p gm-api --bin
//! day_trade -- [out_dir]` (default `target/day_trade`; reads `target/five_star/days`, so run the
//! five_star study first).
//!
//! - **Data:** NSE's daily file for every session from 2015 (every EQ listing that day, delisted
//!   ones included), each listing's open, high, low, close and previous close.
//! - **Who:** shares that traded ₹10 crore or more on a typical day of the last 20 sessions and
//!   cost ₹50 or more; no ETFs (their official open is the pre-open auction price, which runs
//!   high: METHODOLOGY, day trading).
//! - **Trade:** decided from what is known at 09:15 (yesterday's bars and today's open); in at
//!   the open, out at the close; a stop sells (or buys back a short) at `stop` from the open when
//!   the day's low (high) reached it, which needs no intraday order of events. Costs
//!   `asset::EQUITY_INTRADAY` (0.126% a round trip).
//! - **Luck:** about 70 variants are tried, so a rule passes only with t ≥ 3 (days clustered:
//!   the t of each day's average result), a positive average in both halves of the decade and
//!   in the last two years.
//!
//! Writes `results.json` (the app's `day_trade.json`) and `results.md`.
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};

const MIN_VALUE: f64 = 1e8;
const MIN_PRICE: f64 = 50.0;
const COST: f64 = gm_domain::asset::EQUITY_INTRADAY.rate;
const STOPS: [Option<f64>; 3] = [None, Some(0.01), Some(0.02)];
const T_PASS: f64 = 3.0;

/// A bar of Yahoo's: minute of day (IST), open, high, low, close.
type FiveMin = (u32, f64, f64, f64, f64);

#[derive(Clone, Copy)]
struct Bar {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    prev_close: f64,
    value: f64,
}

/// What is known at 09:15 for one share on one day.
struct Ctx<'a> {
    today: &'a Bar,
    yday: &'a Bar,
    /// Yesterday's close over its 50-day average (adjusted with each day's previous close).
    trend: Option<f64>,
    /// Yesterday's range was the narrowest of the last 7 sessions.
    nr7: bool,
    /// NIFTY 50's opening gap today.
    nifty_gap: Option<f64>,
}

impl Ctx<'_> {
    fn gap(&self) -> f64 {
        self.today.open / self.yday.close - 1.0
    }
    fn uptrend(&self) -> bool {
        self.trend.is_some_and(|t| t > 1.0)
    }
    fn yday_ret(&self) -> f64 {
        self.yday.close / self.yday.prev_close - 1.0
    }
    fn yday_closed_high(&self) -> bool {
        let r = self.yday.high - self.yday.low;
        r > 0.0 && (self.yday.close - self.yday.low) / r >= 0.9
    }
}

/// Long (+1) or short (−1) at the open, or no trade.
type Rule = (&'static str, fn(&Ctx) -> Option<f64>);

const RULES: [Rule; 13] = [
    ("Every day (buy at the open)", |_| Some(1.0)),
    ("Opened 1% or more lower, in an uptrend", |c| {
        (c.gap() <= -0.01 && c.uptrend()).then_some(1.0)
    }),
    ("Opened 2% or more lower, in an uptrend", |c| {
        (c.gap() <= -0.02 && c.uptrend()).then_some(1.0)
    }),
    ("Opened 2% or more lower", |c| {
        (c.gap() <= -0.02).then_some(1.0)
    }),
    ("Opened 1% or more higher (buy)", |c| {
        (c.gap() >= 0.01).then_some(1.0)
    }),
    ("Opened 2% or more higher (short)", |c| {
        (c.gap() >= 0.02).then_some(-1.0)
    }),
    ("Opened 1% or more higher (short)", |c| {
        (c.gap() >= 0.01).then_some(-1.0)
    }),
    ("Fell 3% or more yesterday, in an uptrend", |c| {
        (c.yday_ret() <= -0.03 && c.uptrend()).then_some(1.0)
    }),
    ("Rose 2% or more yesterday, closing near its high", |c| {
        (c.yday_ret() >= 0.02 && c.yday_closed_high()).then_some(1.0)
    }),
    (
        "Quiet day yesterday (narrowest of 7), opened above its high",
        |c| (c.nr7 && c.today.open > c.yday.high).then_some(1.0),
    ),
    (
        "Quiet day yesterday (narrowest of 7), opened below its low (short)",
        |c| (c.nr7 && c.today.open < c.yday.low).then_some(-1.0),
    ),
    (
        "NIFTY opened 0.5% or more lower; the share in an uptrend",
        |c| (c.nifty_gap.is_some_and(|g| g <= -0.005) && c.uptrend()).then_some(1.0),
    ),
    (
        "NIFTY opened 0.5% or more higher; the share in an uptrend",
        |c| (c.nifty_gap.is_some_and(|g| g >= 0.005) && c.uptrend()).then_some(1.0),
    ),
];

/// One trade's result after costs, as a share of the price paid.
fn read_json(path: &str) -> Value {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn result(b: &Bar, side: f64, stop: Option<f64>) -> f64 {
    let gross = match stop {
        Some(s) if side > 0.0 && b.low <= b.open * (1.0 - s) => -s,
        Some(s) if side < 0.0 && b.high >= b.open * (1.0 + s) => -s,
        _ => side * (b.close / b.open - 1.0),
    };
    gross - COST
}

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("intraday") {
        let hourly = std::env::args().nth(2).as_deref() == Some("1h");
        return intraday_check(hourly);
    }
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/day_trade".into()),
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
    let mut series: HashMap<String, Vec<(NaiveDate, Bar)>> = HashMap::new();
    let mut nifty: HashMap<NaiveDate, f64> = HashMap::new();
    let mut last_nifty: Option<f64> = None;
    for f in &files {
        let Some(date) = f
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        // NIFTY 50's open against its previous close, from the day's index file.
        if let Ok(idx) = std::fs::read_to_string(f.with_extension("idx"))
            && let Some(line) = idx.lines().find(|l| l.starts_with("Nifty 50,"))
        {
            let v: Vec<f64> = line
                .split(',')
                .skip(2)
                .take(4)
                .filter_map(|x| x.parse().ok())
                .collect();
            if let (Some(open), Some(close)) = (v.first(), v.get(3)) {
                if let Some(prev) = last_nifty {
                    nifty.insert(date, open / prev - 1.0);
                }
                last_nifty = Some(*close);
            }
        }
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            let sym = v[0];
            if sym.contains("BEES") || sym.contains("ETF") {
                continue;
            }
            if let (Some(open), Some(high), Some(low), Some(close), Some(prev_close), Some(volume)) =
                (n(1), n(2), n(3), n(4), n(5), n(6))
                && open > 0.0
                && low > 0.0
                && low <= open.min(close)
                && high >= open.max(close)
            {
                series.entry(sym.to_string()).or_default().push((
                    date,
                    Bar {
                        open,
                        high,
                        low,
                        close,
                        prev_close,
                        value: close * volume,
                    },
                ));
            }
        }
    }
    eprintln!("{} files, {} listings", files.len(), series.len());

    // Every trade of every rule and stop: (day, result).
    let mut trades: Vec<Vec<(NaiveDate, f64)>> = vec![Vec::new(); RULES.len() * STOPS.len()];
    for rows in series.values() {
        if rows.len() < 60 {
            continue;
        }
        // Adjusted closes: each day's close over its previous close, chained.
        let mut level = vec![1.0f64; rows.len()];
        for k in 1..rows.len() {
            level[k] = level[k - 1]
                * gm_domain::quality::real_move(rows[k].1.close, rows[k].1.prev_close).exp();
        }
        for k in 51..rows.len() {
            let (date, today) = (&rows[k].0, &rows[k].1);
            let yday = &rows[k - 1].1;
            // Consecutive in the file and no split overnight (the previous close is yesterday's).
            if (today.prev_close / yday.close - 1.0).abs() > 0.001 {
                continue;
            }
            let mut v: Vec<f64> = rows[k - 20..k].iter().map(|r| r.1.value).collect();
            v.sort_by(f64::total_cmp);
            if v[10] < MIN_VALUE || yday.close < MIN_PRICE {
                continue;
            }
            let avg50 = level[k - 50..k].iter().sum::<f64>() / 50.0;
            let ranges: Vec<f64> = rows[k - 7..k].iter().map(|r| r.1.high - r.1.low).collect();
            let ctx = Ctx {
                today,
                yday,
                trend: Some(level[k - 1] / avg50),
                nr7: ranges[6] <= ranges.iter().copied().fold(f64::INFINITY, f64::min),
                nifty_gap: nifty.get(date).copied(),
            };
            for (r, (_, rule)) in RULES.iter().enumerate() {
                if let Some(side) = rule(&ctx) {
                    for (s, stop) in STOPS.iter().enumerate() {
                        trades[r * STOPS.len() + s].push((*date, result(today, side, *stop)));
                    }
                }
            }
        }
    }

    let summary = |t: &[(NaiveDate, f64)]| -> Value {
        let mut by_day: HashMap<NaiveDate, (f64, usize)> = HashMap::new();
        for (d, x) in t {
            let e = by_day.entry(*d).or_default();
            e.0 += x;
            e.1 += 1;
        }
        let daily: Vec<f64> = by_day.values().map(|(s, n)| s / *n as f64).collect();
        let nd = daily.len().max(1) as f64;
        let m = daily.iter().sum::<f64>() / nd;
        let sd = (daily.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (nd - 1.0).max(1.0)).sqrt();
        let n = t.len().max(1) as f64;
        let mean = |f: &dyn Fn(&NaiveDate) -> bool| {
            let v: Vec<f64> = t.iter().filter(|(d, _)| f(d)).map(|x| x.1).collect();
            (v.iter().sum::<f64>() / v.len().max(1) as f64, v.len())
        };
        let (first, n1) = mean(&|d| d.year() <= 2020);
        let (second, n2) = mean(&|d| d.year() >= 2021);
        let (recent, n3) = mean(&|d| d.year() >= 2025);
        json!({
            "trades": t.len(),
            "days": by_day.len(),
            "win": t.iter().filter(|x| x.1 > 0.0).count() as f64 / n,
            "mean": t.iter().map(|x| x.1).sum::<f64>() / n,
            "t": if sd > 0.0 { m / sd * nd.sqrt() } else { 0.0 },
            "mean_2015_2020": first, "trades_2015_2020": n1,
            "mean_2021_2026": second, "trades_2021_2026": n2,
            "mean_2025_2026": recent, "trades_2025_2026": n3,
        })
    };
    let mut rows = Vec::new();
    for (r, (name, _)) in RULES.iter().enumerate() {
        for (s, stop) in STOPS.iter().enumerate() {
            let mut v = summary(&trades[r * STOPS.len() + s]);
            let pass = v["t"].as_f64().unwrap_or(0.0) >= T_PASS
                && ["mean_2015_2020", "mean_2021_2026", "mean_2025_2026"]
                    .iter()
                    .all(|k| v[k].as_f64().unwrap_or(0.0) > 0.0);
            v["rule"] = json!(name);
            v["stop"] = json!(stop);
            v["passes"] = json!(pass);
            rows.push(v);
        }
    }
    let last = files
        .last()
        .and_then(|f| f.file_stem()?.to_str().map(String::from));
    let result = json!({
        "as_of": last,
        "cost": COST,
        "min_value": MIN_VALUE,
        "t_pass": T_PASS,
        "rows": rows,
        // The same trades at a price you could get (`day_trade intraday [1h]`), when run first.
        "at_5m": read_json("target/day_trade/intraday-5m.json"),
        "at_1h": read_json("target/day_trade/intraday-1h.json"),
    });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    let mut md = format!(
        "# Day trades on NSE, {} to {}\n\nIn at the open, out at the close (or at the stop), after {:.3}% costs. Shares trading ₹10 crore+ a day, no ETFs. Passes: t ≥ {T_PASS} (days clustered) and a positive average in 2015-20, 2021-26 and 2025-26.\n\n| Rule | Stop | Trades | Won | Average | t | 2015-20 | 2021-26 | 2025-26 | Passes |\n|---|---|---|---|---|---|---|---|---|---|\n",
        files
            .first()
            .and_then(|f| f.file_stem()?.to_str())
            .unwrap_or(""),
        last.as_deref().unwrap_or(""),
        COST * 100.0
    );
    for v in &rows {
        let p = |k: &str| format!("{:+.3}%", v[k].as_f64().unwrap_or(0.0) * 100.0);
        md.push_str(&format!(
            "| {} | {} | {} | {:.1}% | {} | {:.1} | {} | {} | {} | {} |\n",
            v["rule"].as_str().unwrap_or(""),
            v["stop"]
                .as_f64()
                .map_or("none".into(), |s| format!("{:.0}%", s * 100.0)),
            v["trades"],
            v["win"].as_f64().unwrap_or(0.0) * 100.0,
            p("mean"),
            v["t"].as_f64().unwrap_or(0.0),
            p("mean_2015_2020"),
            p("mean_2021_2026"),
            p("mean_2025_2026"),
            if v["passes"] == true { "yes" } else { "no" },
        ));
    }
    std::fs::write(out.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}

/// The same gap trades on Yahoo's 5-minute bars (the last 60 sessions), for the `TOP` most
/// traded shares: in at the official open, at 09:15's first trade, or at 09:20; out at the last
/// bar's close; a stop from the entry, hit by any later bar's low (high). Does the gap trade
/// survive a price you could actually get? `day_trade intraday`.
fn intraday_check(hourly: bool) -> anyhow::Result<()> {
    const TOP: usize = 300;
    // 5-minute bars cover 60 sessions; hourly bars two years (the third entry is then 10:15).
    let (range, interval) = if hourly {
        ("730d", "1h")
    } else {
        ("60d", "5m")
    };
    let dir = PathBuf::from(format!("target/day_trade/{interval}"));
    let dir = dir.as_path();
    std::fs::create_dir_all(dir)?;
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .collect();
    files.sort();
    let recent = &files[files.len().saturating_sub(if hourly { 760 } else { 90 })..];
    let mut official: HashMap<(String, NaiveDate), Bar> = HashMap::new();
    let mut value: HashMap<String, f64> = HashMap::new();
    for f in recent {
        let date: NaiveDate = f
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .parse()?;
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            if let (Some(open), Some(high), Some(low), Some(close), Some(prev_close), Some(vol)) =
                (n(1), n(2), n(3), n(4), n(5), n(6))
            {
                *value.entry(v[0].to_string()).or_default() += close * vol;
                official.insert(
                    (v[0].to_string(), date),
                    Bar {
                        open,
                        high,
                        low,
                        close,
                        prev_close,
                        value: close * vol,
                    },
                );
            }
        }
    }
    let mut top: Vec<(String, f64)> = value.into_iter().collect();
    top.sort_by(|a, b| b.1.total_cmp(&a.1));
    top.truncate(TOP);
    // Breadth each day: the share of the top shares whose official open was 1%+ lower.
    let top_set: std::collections::HashSet<&String> = top.iter().map(|t| &t.0).collect();
    let mut breadth: HashMap<NaiveDate, (usize, usize)> = HashMap::new();
    for ((sym, d), b) in &official {
        if top_set.contains(sym) {
            let e = breadth.entry(*d).or_default();
            e.1 += 1;
            // An unadjusted split or bonus is not a gap (`quality::real_move`).
            if b.open / b.prev_close - 1.0 <= -0.01
                && gm_domain::quality::real_move(b.open, b.prev_close) != 0.0
            {
                e.0 += 1;
            }
        }
    }
    let wide = |d: &NaiveDate| {
        breadth
            .get(d)
            .is_some_and(|(n, all)| *all > 0 && *n as f64 / *all as f64 >= 0.3)
    };
    let rt = tokio::runtime::Runtime::new()?;
    let http = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; market-intelligence-core)")
        .build()?;
    // (rule, entry, stop) → results; entries: 0 official open, 1 first trade, 2 09:20.
    let mut out: HashMap<(usize, usize, usize), Vec<(NaiveDate, f64)>> = HashMap::new();
    let ist = chrono::FixedOffset::east_opt(19_800).expect("IST");
    for (k, (sym, _)) in top.iter().enumerate() {
        let file = dir.join(format!("{sym}.json"));
        let body = match std::fs::read_to_string(&file) {
            Ok(b) => b,
            Err(_) => {
                let url = format!(
                    "https://query1.finance.yahoo.com/v8/finance/chart/{sym}.NS?range={range}&interval={interval}"
                );
                let b = rt.block_on(async { http.get(&url).send().await?.text().await })?;
                std::fs::write(&file, &b)?;
                std::thread::sleep(std::time::Duration::from_millis(400));
                b
            }
        };
        let Ok(j) = serde_json::from_str::<Value>(&body) else {
            continue;
        };
        let r = &j["chart"]["result"][0];
        let (Some(ts), Some(q)) = (
            r["timestamp"].as_array(),
            r["indicators"]["quote"][0].as_object(),
        ) else {
            continue;
        };
        let col = |name: &str| -> Vec<Option<f64>> {
            q.get(name)
                .and_then(|v| v.as_array())
                .map(|a| a.iter().map(|x| x.as_f64()).collect())
                .unwrap_or_default()
        };
        let (o, h, l, c) = (col("open"), col("high"), col("low"), col("close"));
        // Each session's 5-minute bars, in order: (minute of day, open, high, low, close).
        let mut days: std::collections::BTreeMap<NaiveDate, Vec<FiveMin>> = Default::default();
        for (i, t) in ts.iter().enumerate() {
            let get = |v: &Vec<Option<f64>>| v.get(i).copied().flatten();
            let (Some(t), Some(o), Some(h), Some(l), Some(c)) =
                (t.as_i64(), get(&o), get(&h), get(&l), get(&c))
            else {
                continue;
            };
            use chrono::Timelike;
            let at = chrono::DateTime::from_timestamp(t, 0)
                .expect("time")
                .with_timezone(&ist);
            days.entry(at.date_naive()).or_default().push((
                at.hour() * 60 + at.minute(),
                o,
                h,
                l,
                c,
            ));
        }
        for (date, bars) in &days {
            let Some(off) = official.get(&(sym.clone(), *date)) else {
                continue;
            };
            if bars.len() < if hourly { 6 } else { 60 } || bars[0].0 != 555 {
                continue;
            }
            let close = bars.last().expect("bars").4;
            // Yahoo adjusts past bars for later splits and NSE's file doesn't; a day whose last
            // bar isn't within 1% of the official close is on another scale (or a bad print).
            if (close / off.close - 1.0).abs() > 0.01 {
                continue;
            }
            // The gap is measured at the official open, as it is known at 09:15; an unadjusted
            // split or bonus is not one.
            if gm_domain::quality::real_move(off.open, off.prev_close) == 0.0 {
                continue;
            }
            let gap = off.open / off.prev_close - 1.0;
            for (e, entry) in [off.open, bars[0].1, bars[0].4].into_iter().enumerate() {
                // Bars after the entry decide the stop: all of them for the opens, from 09:20 on.
                let after = if e == 2 { &bars[1..] } else { &bars[..] };
                let lo = after.iter().map(|b| b.3).fold(f64::INFINITY, f64::min);
                let hi = after.iter().map(|b| b.2).fold(0.0, f64::max);
                let day = Bar {
                    open: entry,
                    high: hi.max(entry),
                    low: lo.min(entry),
                    close,
                    prev_close: off.prev_close,
                    value: 0.0,
                };
                let market_wide = wide(date);
                let rules: [(usize, Option<f64>); 6] = [
                    (0, Some(1.0)),
                    (1, (gap <= -0.02).then_some(1.0)),
                    (2, (gap >= 0.02).then_some(-1.0)),
                    (3, (gap >= 0.01).then_some(-1.0)),
                    (4, (gap <= -0.02 && market_wide).then_some(1.0)),
                    (5, (gap <= -0.02 && !market_wide).then_some(1.0)),
                ];
                for (rule, side) in rules {
                    if let Some(side) = side {
                        for (s, stop) in STOPS.iter().enumerate() {
                            out.entry((rule, e, s))
                                .or_default()
                                .push((*date, result(&day, side, *stop)));
                        }
                    }
                }
            }
        }
        if k % 50 == 49 {
            eprintln!("… {} shares", k + 1);
        }
    }
    let names = [
        "Every day (buy)",
        "Opened 2%+ lower (buy)",
        "Opened 2%+ higher (short)",
        "Opened 1%+ higher (short)",
        "Opened 2%+ lower, market-wide gap-down (buy)",
        "Opened 2%+ lower, on its own (buy)",
    ];
    let entries = [
        "official open",
        "09:15 first trade",
        if hourly { "10:15" } else { "09:20" },
    ];
    let mut md = String::from(
        "| Rule | Entry | Stop | Trades | Days | Won | Average | t (days) |\n|---|---|---|---|---|---|---|---|\n",
    );
    let mut rows = Vec::new();
    for (rule, name) in names.iter().enumerate() {
        for (e, entry) in entries.iter().enumerate() {
            for (s, stop) in STOPS.iter().enumerate() {
                let Some(t) = out.get(&(rule, e, s)) else {
                    continue;
                };
                let mut by_day: HashMap<NaiveDate, Vec<f64>> = HashMap::new();
                for (d, x) in t {
                    by_day.entry(*d).or_default().push(*x);
                }
                let daily: Vec<f64> = by_day
                    .values()
                    .map(|v| v.iter().sum::<f64>() / v.len() as f64)
                    .collect();
                let nd = daily.len() as f64;
                let m = daily.iter().sum::<f64>() / nd;
                let sd = (daily.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (nd - 1.0).max(1.0))
                    .sqrt();
                let mean = t.iter().map(|x| x.1).sum::<f64>() / t.len() as f64;
                let win = t.iter().filter(|x| x.1 > 0.0).count() as f64 / t.len() as f64;
                rows.push(json!({
                    "rule": name, "entry": entry, "stop": stop, "trades": t.len(),
                    "days": by_day.len(), "win": win, "mean": mean, "day_mean": m,
                    "t": if sd > 0.0 { m / sd * nd.sqrt() } else { 0.0 },
                    "first": t.iter().map(|x| x.0).min(), "last": t.iter().map(|x| x.0).max(),
                }));
                md.push_str(&format!(
                    "| {name} | {entry} | {} | {} | {} | {:.1}% | {:+.3}% | {:.1} |\n",
                    stop.map_or("none".into(), |s| format!("{:.0}%", s * 100.0)),
                    t.len(),
                    by_day.len(),
                    win * 100.0,
                    mean * 100.0,
                    if sd > 0.0 { m / sd * nd.sqrt() } else { 0.0 }
                ));
            }
        }
    }
    std::fs::write(format!("target/day_trade/intraday-{interval}.md"), &md)?;
    std::fs::write(
        format!("target/day_trade/intraday-{interval}.json"),
        serde_json::to_string_pretty(&rows)?,
    )?;
    println!("{md}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_hit_from_the_days_low_or_high() {
        let b = Bar {
            open: 100.0,
            high: 103.0,
            low: 98.5,
            close: 102.0,
            prev_close: 99.0,
            value: 0.0,
        };
        // Long, no stop: +2% less costs. Long, 1% stop: the low reached 99, so −1%.
        assert!((result(&b, 1.0, None) - (0.02 - COST)).abs() < 1e-12);
        assert!((result(&b, 1.0, Some(0.01)) - (-0.01 - COST)).abs() < 1e-12);
        // Long, 2% stop: never reached. Short, 2% stop: the high reached 102, so −2%.
        assert!((result(&b, 1.0, Some(0.02)) - (0.02 - COST)).abs() < 1e-12);
        assert!((result(&b, -1.0, Some(0.02)) - (-0.02 - COST)).abs() < 1e-12);
        assert!((result(&b, -1.0, Some(0.05)) - (-0.02 - COST)).abs() < 1e-12);
    }
}
