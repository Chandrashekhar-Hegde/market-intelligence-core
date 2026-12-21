//! Penny shares whose business is turning up: the test (0.29). `cargo run --release -p gm-api
//! --bin penny` (cached in `target/potential/cache`; writes `target/potential/penny.{md,json}`;
//! copy the JSON to `crates/gm-api/src/penny.json` for the app).
//!
//! The rule (`gm_domain::analysis::potential`) was written in CHART-TO-QUANT §15 step 8 before
//! this ran. At each start, every tradeable penny share with company statements is followed to
//! the latest day; those passing the rule are set against all of them.
//! - **NSE:** prices from NSE's own daily files (`target/five_star/days`, splits taken out with
//!   `quality::real_move`), so shares that crashed or stopped trading stay in; a share that
//!   stopped ends at its last trade.
//! - **US (NYSE, NASDAQ):** today's listings (Nasdaq Trader) with Yahoo's adjusted bars. Shares
//!   that left the exchange are missing, so US losses are understated.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use gm_api::penny::business_of;
use gm_domain::analysis::potential::{Market, Quote, check, is_penny};
use gm_integrations::yahoo::{ChartData, Fundamentals, YahooClient};
use serde_json::{Value, json};

const STARTS: [(i32, u32, u32); 2] = [(2024, 7, 1), (2025, 1, 1)];

/// At one start: every penny share's (end, peak) multiples, those passing, and the picks.
type Groups = (Vec<(f64, f64)>, Vec<(f64, f64)>, Vec<Value>);

/// A share that was a penny share at a start or is today: when, at which session, its quote.
type Wanted<'a> = (&'a String, &'a Track, Vec<(NaiveDate, usize, Quote)>);

/// One share's sessions, oldest first.
#[derive(Default)]
struct Track {
    dates: Vec<NaiveDate>,
    /// Split-adjusted level (for returns and multiples).
    level: Vec<f64>,
    /// The price as traded (for the penny line).
    close: Vec<f64>,
    /// Traded value that day, in the market's currency.
    value: Vec<f64>,
}

impl Track {
    /// The last session on or before `day`, if it traded within the week before.
    fn at(&self, day: NaiveDate) -> Option<usize> {
        let i = self.dates.partition_point(|d| *d <= day).checked_sub(1)?;
        ((day - self.dates[i]).num_days() <= 7).then_some(i)
    }

    /// `year`: the market's sessions a year, to give the swing as a yearly figure.
    fn quote(&self, i: usize, year: f64) -> Option<Quote> {
        if i < 250 {
            return None;
        }
        let mut v = self.value[i - 19..=i].to_vec();
        v.sort_by(f64::total_cmp);
        let r: Vec<f64> = (i - 249..=i)
            .map(|k| (self.level[k] / self.level[k - 1]).ln())
            .filter(|x| x.is_finite())
            .collect();
        let m = r.iter().sum::<f64>() / r.len() as f64;
        let sd = (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (r.len() - 1) as f64).sqrt();
        let high = self.level[i.saturating_sub(499)..=i]
            .iter()
            .copied()
            .fold(f64::MIN, f64::max);
        Some(Quote {
            price: self.close[i],
            traded: v[10],
            swing: sd * year.sqrt(),
            from_high: self.level[i] / high - 1.0,
        })
    }

    /// From session `i` to the last: the multiple at the end and the highest on the way.
    fn outcome(&self, i: usize) -> (f64, f64) {
        let base = self.level[i];
        let peak = self.level[i..].iter().copied().fold(f64::MIN, f64::max);
        (
            self.level.last().copied().unwrap_or(base) / base,
            peak / base,
        )
    }
}

fn nse_tracks() -> BTreeMap<String, Track> {
    let mut files: Vec<PathBuf> = std::fs::read_dir("target/five_star/days")
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| {
        p.extension().is_some_and(|x| x == "tsv") && std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
    });
    files.sort();
    let mut tracks: BTreeMap<String, Track> = BTreeMap::new();
    for f in &files {
        let Some(day) = f
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        for line in std::fs::read_to_string(f).unwrap_or_default().lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |k: usize| v.get(k).and_then(|x| x.parse::<f64>().ok());
            let (Some(close), Some(prev), Some(vol)) = (n(4), n(5), n(6)) else {
                continue;
            };
            if close <= 0.0 || prev <= 0.0 || v[0].contains("BEES") || v[0].contains("ETF") {
                continue;
            }
            let t = tracks.entry(v[0].to_string()).or_default();
            let step = gm_domain::quality::real_move(close, prev).exp();
            let level = t.level.last().map_or(close, |l| {
                l * if step.is_finite() && step > 0.0 {
                    step
                } else {
                    1.0
                }
            });
            t.dates.push(day);
            t.level.push(level);
            t.close.push(close);
            t.value.push(close * vol);
        }
    }
    tracks
}

fn us_track(c: &ChartData) -> Track {
    let mut t = Track::default();
    for b in c.bars.iter().filter(|b| b.close > 0.0) {
        t.dates.push(b.date);
        t.level.push(b.adjusted_close());
        t.close.push(b.close);
        t.value.push(b.close * b.volume as f64);
    }
    t
}

async fn cached<T: serde::Serialize + serde::de::DeserializeOwned>(
    path: PathBuf,
    fetch: impl std::future::Future<Output = Option<T>>,
) -> Option<T> {
    if let Ok(text) = std::fs::read_to_string(&path) {
        return serde_json::from_str(&text).ok();
    }
    let got = fetch.await;
    let _ = std::fs::write(&path, serde_json::to_string(&got).unwrap_or_default());
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    got
}

fn stats(v: &[(f64, f64)]) -> Value {
    let n = v.len().max(1) as f64;
    let share = |f: &dyn Fn(&(f64, f64)) -> bool| v.iter().filter(|x| f(x)).count() as f64 / n;
    let mut ends: Vec<f64> = v.iter().map(|x| x.0).collect();
    ends.sort_by(f64::total_cmp);
    json!({
        "n": v.len(), "median": ends.get(ends.len() / 2),
        "touched_2x": share(&|x| x.1 >= 2.0), "touched_5x": share(&|x| x.1 >= 5.0),
        "touched_10x": share(&|x| x.1 >= 10.0), "lost_half": share(&|x| x.0 <= 0.5),
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = Path::new("target/potential");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache)?;
    let yahoo = YahooClient::new("https://query1.finance.yahoo.com");
    let today = chrono::Utc::now().date_naive();
    let starts: Vec<NaiveDate> = STARTS
        .iter()
        .filter_map(|s| NaiveDate::from_ymd_opt(s.0, s.1, s.2))
        .collect();

    eprintln!("NSE: reading the daily files");
    let nse = nse_tracks();
    eprintln!("US: today's listings, then Yahoo's bars (cached)");
    let listings =
        gm_integrations::us_listings::fetch(&gm_integrations::bhavcopy::client()).await?;
    let mut us: BTreeMap<String, (Track, &'static str)> = BTreeMap::new();
    for (k, l) in listings.iter().enumerate() {
        let c: Option<ChartData> = cached(cache.join(format!("{}.c.json", l.symbol)), async {
            yahoo
                .chart(&l.symbol, "5y")
                .await
                .ok()
                .map(|a| (*a).clone())
        })
        .await;
        if let Some(c) = c {
            us.insert(l.symbol.clone(), (us_track(&c), l.board));
        }
        if k % 500 == 0 {
            eprintln!("  US bars {k}/{}", listings.len());
        }
    }

    let mut markets: Vec<Value> = Vec::new();
    let mut md = String::from(
        "# Penny shares whose business is turning up: the test\n\nRule: CHART-TO-QUANT §15 step 8. Each start against every tradeable penny share with statements then; outcomes to the latest day.\n\n| Market | Start | Group | Shares | Median now | Touched 2× | 5× | 10× | Lost half or more |\n|---|---|---|---|---|---|---|---|---|\n",
    );
    // (label, market, yahoo symbol and track)
    type Row<'a> = (String, &'a Track);
    let nse_rows: Vec<Row> = nse.iter().map(|(s, t)| (format!("{s}.NS"), t)).collect();
    let nyse_rows: Vec<Row> = us
        .iter()
        .filter(|(_, v)| v.1 == "nyse")
        .map(|(s, v)| (s.clone(), &v.0))
        .collect();
    let nasdaq_rows: Vec<Row> = us
        .iter()
        .filter(|(_, v)| v.1 == "nasdaq")
        .map(|(s, v)| (s.clone(), &v.0))
        .collect();
    for (label, market, rows) in [
        ("NSE", Market::Nse, nse_rows),
        ("NYSE", Market::Us, nyse_rows),
        ("NASDAQ", Market::Us, nasdaq_rows),
    ] {
        let mut tests = Vec::new();
        let mut now_passing = Vec::new();
        let mut now_penny = 0usize;
        // Statements only for shares that were penny shares at a start or are today.
        let mut wanted: Vec<Wanted> = Vec::new();
        for (sym, t) in &rows {
            let mut at: Vec<(NaiveDate, usize, Quote)> = Vec::new();
            for d in starts.iter().copied().chain([today]) {
                if let Some(i) = t.at(d)
                    && let Some(q) = t.quote(
                        i,
                        if market == Market::Nse {
                            gm_domain::asset::NSE_SESSIONS_A_YEAR
                        } else {
                            gm_domain::asset::US_SESSIONS_A_YEAR
                        },
                    )
                    && is_penny(&q, market)
                {
                    at.push((d, i, q));
                }
            }
            if !at.is_empty() {
                wanted.push((sym, t, at));
            }
        }
        eprintln!("{label}: {} penny shares at a start or today", wanted.len());
        let mut by_start: BTreeMap<NaiveDate, Groups> = BTreeMap::new();
        for (k, (sym, t, at)) in wanted.iter().enumerate() {
            let f: Option<Fundamentals> = cached(cache.join(format!("{sym}.f.json")), async {
                yahoo.fundamentals(sym).await.ok().map(|a| (*a).clone())
            })
            .await;
            if k % 200 == 0 {
                eprintln!("  {label} statements {k}/{}", wanted.len());
            }
            for (d, i, q) in at {
                let b = f.as_ref().and_then(|f| business_of(f, *d));
                if *d == today {
                    now_penny += 1;
                    if b.is_some() && check(q, b.as_ref(), market).is_ok() {
                        now_passing.push(json!({"symbol": sym, "price": q.price, "traded": q.traded,
                            "swing": q.swing, "from_high": q.from_high, "business": b.map(|b| json!({
                                "sales_now": b.sales_now, "sales_before": b.sales_before, "profit_now": b.profit_now,
                                "cash_flow": b.cash_flow, "equity": b.equity, "debt": b.debt}))}));
                    }
                    continue;
                }
                let Some(b) = b else { continue };
                let e = by_start.entry(*d).or_default();
                let o = t.outcome(*i);
                e.0.push(o);
                if check(q, Some(&b), market).is_ok() {
                    e.1.push(o);
                    e.2.push(json!({"symbol": sym, "price": q.price, "end": o.0, "peak": o.1}));
                }
            }
        }
        for (d, (all, pass, picks)) in &by_start {
            for (group, v) in [
                ("every penny share with statements", all),
                ("passing the rule", pass),
            ] {
                let s = stats(v);
                let pc = |k: &str| format!("{:.0}%", s[k].as_f64().unwrap_or(0.0) * 100.0);
                md += &format!(
                    "| {label} | {d} | {group} | {} | {} | {} | {} | {} | {} |\n",
                    s["n"],
                    s["median"]
                        .as_f64()
                        .map_or("–".into(), |x| format!("{x:.2}×")),
                    pc("touched_2x"),
                    pc("touched_5x"),
                    pc("touched_10x"),
                    pc("lost_half")
                );
            }
            tests
                .push(json!({"start": d, "all": stats(all), "rule": stats(pass), "picked": picks}));
        }
        md += &format!(
            "| {label} | today | penny shares / passing now | {now_penny} / {} | | | | | |\n",
            now_passing.len()
        );
        markets.push(json!({"market": label, "tests": tests, "penny_now": now_penny, "passing_now": now_passing}));
    }
    let out = json!({"to": today, "starts": starts, "markets": markets});
    std::fs::write(dir.join("penny.json"), serde_json::to_string_pretty(&out)?)?;
    std::fs::write(dir.join("penny.md"), &md)?;
    println!("{md}");
    Ok(())
}
