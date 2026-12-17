//! Should a penny share that has gone nowhere for 5 years, in an industry that has too, be left
//! off the penny and multibagger lists? (0.34) CHART-TO-QUANT §25, fixed on 17 Dec 2026 before
//! this ran. `cargo run --release -p gm-api --bin stagnant` reads NSE's daily files
//! (`target/five_star/days`) and Yahoo's 10-year bars and company profiles (cached in
//! `target/potential/stagnant`), and writes `target/potential/stagnant.{md,json}`.
//!
//! - NSE: every tradeable penny share at each 1 January 2021–2025, followed 12 months (the last
//!   start to the latest day).
//! - US (NYSE, NASDAQ): every tradeable penny share at 2024-07-01 and 2025-01-01, to the latest
//!   day. Which shares were penny shares comes from `bin/penny`'s 5-year bars
//!   (`target/potential/cache`); 10-year bars are fetched for them and for the S&P 500 and S&P
//!   600, which give each industry its median (S&P 500 bars reused from `bin/us_reversal`).
//! - Gone nowhere: the close at the start not above its close 5 years before. Its industry: the
//!   median 5-year return of the market's shares with Yahoo's same industry (5 or more) ≤ 0.
//! - Excluded: both. The share alone is reported too.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use gm_domain::analysis::potential::{Market, Quote, is_penny};
use gm_integrations::yahoo::{ChartData, YahooClient, parse_chart};
use serde_json::{Value, json};

const YEARS: i64 = 5;
const MIN_PEERS: usize = 5;

#[derive(Default)]
struct Track {
    dates: Vec<NaiveDate>,
    level: Vec<f64>,
    close: Vec<f64>,
    value: Vec<f64>,
}

impl Track {
    /// The last session on or before `day`, if it traded within the week before.
    fn at(&self, day: NaiveDate) -> Option<usize> {
        let i = self.dates.partition_point(|d| *d <= day).checked_sub(1)?;
        ((day - self.dates[i]).num_days() <= 7).then_some(i)
    }

    fn quote(&self, i: usize) -> Option<Quote> {
        if i < 250 {
            return None;
        }
        let mut v = self.value[i - 19..=i].to_vec();
        v.sort_by(f64::total_cmp);
        Some(Quote {
            price: self.close[i],
            traded: v[10],
            swing: 0.0,
            from_high: 0.0,
        })
    }

    /// The 5-year return to session `i`, when there is a session within a week of 5 years back.
    fn five_year(&self, i: usize) -> Option<f64> {
        let back = self.dates[i] - chrono::Days::new(365 * YEARS as u64 + 1);
        let j = self.at(back)?;
        let r = self.level[i] / self.level[j] - 1.0;
        r.is_finite().then_some(r)
    }

    /// From session `i` to `end` (or the last session): the multiple at the end and the peak.
    fn outcome(&self, i: usize, end: Option<NaiveDate>) -> (f64, f64) {
        let last = end
            .and_then(|e| self.dates.partition_point(|d| *d <= e).checked_sub(1))
            .unwrap_or(self.level.len() - 1)
            .max(i);
        let base = self.level[i];
        let peak = self.level[i..=last]
            .iter()
            .copied()
            .fold(f64::MIN, f64::max);
        (self.level[last] / base, peak / base)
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
    for b in c
        .bars
        .iter()
        .filter(|b| b.close > 0.0 && b.adjusted_close() > 0.0)
    {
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
        return serde_json::from_str(&text).ok().flatten();
    }
    let got = fetch.await;
    let _ = std::fs::write(&path, serde_json::to_string(&got).unwrap_or_default());
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    got
}

/// Count, median multiple, touched 2×, lost half or more.
fn stats(v: &[(f64, f64)]) -> Value {
    let n = v.len().max(1) as f64;
    let mut ends: Vec<f64> = v.iter().map(|x| x.0).collect();
    ends.sort_by(f64::total_cmp);
    json!({
        "n": v.len(),
        "median": ends.get(ends.len() / 2),
        "touched_2x": v.iter().filter(|x| x.1 >= 2.0).count() as f64 / n,
        "lost_half": v.iter().filter(|x| x.0 <= 0.5).count() as f64 / n,
    })
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = Path::new("target/potential/stagnant");
    std::fs::create_dir_all(dir)?;
    let yahoo = YahooClient::new("https://query1.finance.yahoo.com");
    let industry_of = |sym: String| {
        let yahoo = &yahoo;
        async move {
            cached(dir.join(format!("{sym}.p.json")), async {
                yahoo.company(&sym).await.ok().map(|p| p.industry.clone())
            })
            .await
            .flatten()
        }
    };
    let ymd = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap_or_default();

    eprintln!("NSE: the daily files");
    let nse = nse_tracks();
    eprintln!("US: penny shares at the starts (from bin/penny's 5-year bars), then 10-year bars");
    let listings =
        gm_integrations::us_listings::fetch(&gm_integrations::bhavcopy::client()).await?;
    let us_days = [ymd(2024, 7, 1), ymd(2025, 1, 1)];
    let mut wanted: Vec<String> = listings
        .iter()
        .filter(|l| {
            std::fs::read_to_string(format!("target/potential/cache/{}.c.json", l.symbol))
                .ok()
                .and_then(|t| serde_json::from_str::<Option<ChartData>>(&t).ok().flatten())
                .is_some_and(|c| {
                    let t = us_track(&c);
                    us_days.iter().any(|d| {
                        t.at(*d)
                            .and_then(|i| t.quote(i))
                            .is_some_and(|q| is_penny(&q, Market::Us))
                    })
                })
        })
        .map(|l| l.symbol.clone())
        .collect();
    let pennies = wanted.len();
    // Industry medians also need ordinary shares: the S&P 500 and S&P 600.
    wanted.extend(
        include_str!("../index_members/us.txt")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
            .filter_map(|l| l.split('\t').next().map(String::from)),
    );
    wanted.extend(
        std::fs::read_to_string("target/potential/sp600.txt")
            .unwrap_or_default()
            .lines()
            .map(String::from),
    );
    wanted.sort();
    wanted.dedup();
    eprintln!(
        "  {pennies} penny shares at a start; {} shares in all",
        wanted.len()
    );
    let http = reqwest::Client::new();
    let mut us: BTreeMap<String, (Track, &'static str)> = BTreeMap::new();
    for (k, sym) in wanted.iter().enumerate() {
        // Daily bars since 2000 from bin/us_reversal where it has them, else 10 years.
        let path = dir.join(format!("{sym}.r.json"));
        let body = match std::fs::read_to_string(format!("target/us_reversal/bars/{sym}.json"))
            .or_else(|_| std::fs::read_to_string(&path))
        {
            Ok(b) => b,
            Err(_) => {
                let url = format!(
                    "https://query1.finance.yahoo.com/v8/finance/chart/{sym}?range=10y&interval=1d"
                );
                let got = async {
                    http.get(&url)
                        .header("user-agent", "Mozilla/5.0")
                        .send()
                        .await?
                        .text()
                        .await
                }
                .await
                .unwrap_or_default();
                let _ = std::fs::write(&path, &got);
                tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                got
            }
        };
        if let Ok(c) = parse_chart(&body, chrono::Utc::now()) {
            let board = listings
                .iter()
                .find(|l| &l.symbol == sym)
                .map_or("other", |l| l.board);
            us.insert(sym.clone(), (us_track(&c), board));
        }
        if k % 250 == 0 {
            eprintln!("  US bars {k}/{}", wanted.len());
        }
    }

    // (market label, penny line, tracks by Yahoo symbol, starts with their end)
    let nse_tracks: Vec<(String, &Track)> =
        nse.iter().map(|(s, t)| (format!("{s}.NS"), t)).collect();
    let us_tracks: Vec<(String, &Track)> = us.iter().map(|(s, v)| (s.clone(), &v.0)).collect();
    let nse_starts: Vec<(NaiveDate, Option<NaiveDate>)> = (2021..=2025)
        .map(|y| (ymd(y, 1, 1), (y < 2025).then(|| ymd(y + 1, 1, 1))))
        .collect();
    let us_starts = vec![(ymd(2024, 7, 1), None), (ymd(2025, 1, 1), None)];
    let mut md = String::from(
        "# Penny shares that went nowhere for 5 years, in an industry that did too (CHART-TO-QUANT §25)\n\n| Market | Start | Group | Shares | Median multiple | Touched 2× | Lost half or more |\n|---|---|---|---|---|---|---|\n",
    );
    let mut out = Vec::new();
    for (label, market, tracks, starts) in [
        ("NSE", Market::Nse, nse_tracks, nse_starts),
        ("US", Market::Us, us_tracks, us_starts),
    ] {
        // Industries: only for shares with a 5-year return at some start (peers and pennies).
        let mut five: Vec<(String, usize, NaiveDate, f64)> = Vec::new();
        for (sym, t) in &tracks {
            for (d, _) in &starts {
                if let Some(i) = t.at(*d)
                    && let Some(r) = t.five_year(i)
                {
                    five.push((sym.clone(), i, *d, r));
                }
            }
        }
        let mut need: Vec<String> = five.iter().map(|x| x.0.clone()).collect();
        need.sort();
        need.dedup();
        eprintln!("{label}: industries for {} shares (cached)", need.len());
        let mut industry: HashMap<String, String> = HashMap::new();
        for (k, sym) in need.iter().enumerate() {
            if let Some(ind) = industry_of(sym.clone()).await {
                industry.insert(sym.clone(), ind);
            }
            if k % 500 == 0 {
                eprintln!("  {label} profiles {k}/{}", need.len());
            }
        }
        // Each start: every industry's median 5-year return.
        let mut medians: HashMap<(NaiveDate, String), (usize, f64)> = HashMap::new();
        for (d, _) in &starts {
            let mut by: HashMap<&String, Vec<f64>> = HashMap::new();
            for (sym, _, _, r) in five.iter().filter(|x| x.2 == *d) {
                if let Some(ind) = industry.get(sym) {
                    by.entry(ind).or_default().push(*r);
                }
            }
            for (ind, mut v) in by {
                v.sort_by(f64::total_cmp);
                medians.insert((*d, ind.clone()), (v.len(), v[v.len() / 2]));
            }
        }
        // Pooled over the starts: excluded (both), the share alone, and kept.
        let (mut both, mut alone, mut kept) = (Vec::new(), Vec::new(), Vec::new());
        let mut per_start = Vec::new();
        for (d, end) in &starts {
            let (mut b, mut a, mut k) = (Vec::new(), Vec::new(), Vec::new());
            for (sym, t) in &tracks {
                let Some(i) = t.at(*d) else { continue };
                let Some(q) = t.quote(i) else { continue };
                if !is_penny(&q, market) {
                    continue;
                }
                let o = t.outcome(i, *end);
                let share_flat = t.five_year(i).is_some_and(|r| r <= 0.0);
                let industry_flat = industry
                    .get(sym)
                    .and_then(|ind| medians.get(&(*d, ind.clone())))
                    .is_some_and(|(n, m)| *n >= MIN_PEERS && *m <= 0.0);
                if share_flat {
                    a.push(o);
                }
                if share_flat && industry_flat {
                    b.push(o);
                } else {
                    k.push(o);
                }
            }
            for (group, v) in [
                ("excluded: gone nowhere, and so has its industry", &b),
                ("the share alone gone nowhere", &a),
                ("kept", &k),
            ] {
                let s = stats(v);
                md += &format!(
                    "| {label} | {d} | {group} | {} | {} | {:.0}% | {:.0}% |\n",
                    s["n"],
                    s["median"]
                        .as_f64()
                        .map_or("–".into(), |x| format!("{x:.2}×")),
                    s["touched_2x"].as_f64().unwrap_or(0.0) * 100.0,
                    s["lost_half"].as_f64().unwrap_or(0.0) * 100.0
                );
            }
            per_start.push(
                json!({"start": d, "excluded": stats(&b), "alone": stats(&a), "kept": stats(&k)}),
            );
            both.extend(b);
            alone.extend(a);
            kept.extend(k);
        }
        let (sb, sa, sk) = (stats(&both), stats(&alone), stats(&kept));
        let worse = |x: &Value| {
            x["median"].as_f64().unwrap_or(f64::NAN) < sk["median"].as_f64().unwrap_or(f64::NAN)
                && x["lost_half"].as_f64().unwrap_or(0.0) > sk["lost_half"].as_f64().unwrap_or(0.0)
        };
        md += &format!(
            "| {label} | pooled | excluded / alone / kept | {} / {} / {} | {} / {} / {} | | {} / {} / {} |\n",
            sb["n"],
            sa["n"],
            sk["n"],
            sb["median"]
                .as_f64()
                .map_or("–".into(), |x| format!("{x:.2}×")),
            sa["median"]
                .as_f64()
                .map_or("–".into(), |x| format!("{x:.2}×")),
            sk["median"]
                .as_f64()
                .map_or("–".into(), |x| format!("{x:.2}×")),
            format!("{:.0}%", sb["lost_half"].as_f64().unwrap_or(0.0) * 100.0),
            format!("{:.0}%", sa["lost_half"].as_f64().unwrap_or(0.0) * 100.0),
            format!("{:.0}%", sk["lost_half"].as_f64().unwrap_or(0.0) * 100.0),
        );
        out.push(json!({"market": label, "starts": per_start, "pooled": {"excluded": sb, "alone": sa, "kept": sk},
            "excluded_worse": worse(&sb), "alone_worse": worse(&sa), "industries_known": industry.len()}));
    }
    let apply = out.iter().all(|m| m["excluded_worse"] == true);
    md += &format!(
        "\nThe rule written beforehand: apply only if the excluded did worse than the kept (lower median multiple and more losing half) in both NSE and the US. **{}**\n",
        if apply {
            "It did: apply."
        } else {
            "It did not: don't apply; the owner decides."
        }
    );
    let result = json!({"rules": "CHART-TO-QUANT §25", "apply": apply, "markets": out});
    std::fs::write(
        "target/potential/stagnant.json",
        serde_json::to_string_pretty(&result)?,
    )?;
    std::fs::write("target/potential/stagnant.md", &md)?;
    println!("{md}");
    Ok(())
}
