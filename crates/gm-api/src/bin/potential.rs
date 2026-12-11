//! Possible multibaggers: does a business rule, fixed in advance, pick small companies that grow
//! more? (0.28) `cargo run --release -p gm-api --bin potential` (Yahoo statements and prices,
//! cached in `target/potential`; writes `results.md` and `results.json`; copy the JSON to
//! `crates/gm-api/src/potential.json` for the app).
//!
//! **The rule**, from Yartseva (2025, "The Alchemy of Multibagger Stocks": small, cheap,
//! profitable and cash-rich companies) and fixed before any result was seen:
//! - small: worth under ₹5,000 crore (NSE) or $2 billion (US);
//! - profitable, with a free-cash-flow yield of 5% or more;
//! - price-to-book of 3 or less;
//! - sales and profit each up 15% or more on the year before;
//! - debt at most half of equity.
//!
//! Banks, lenders and investment companies are left out, as such studies do: free cash flow means
//! nothing for a lender. Their statements have no current assets (no current/non-current split),
//! which is how they are told apart. (Added after the first run, whose picks were mostly banks;
//! both runs are in METHODOLOGY.)
//!
//! **The test:** Yahoo's statements reach back about four years, so the first start with a year
//! and the year before it, both published, is 1 July 2024 (results dated at least 90 days
//! earlier). Each company passing the rule then is followed to the latest price and set against
//! every small company with the same data. Companies Yahoo no longer has (delisted) are missing:
//! survivorship flatters both groups. **Today's candidates** apply the same rule to the latest
//! published year and today's price.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::{Duration, NaiveDate};
use gm_integrations::yahoo::{ChartData, Fundamentals, YahooClient};

const START: (i32, u32, u32) = (2024, 7, 1);
const PUBLISHED_DAYS: i64 = 90;
const SMALL_INR: f64 = 5.0e10;
const SMALL_USD: f64 = 2.0e9;
const FCF_YIELD: f64 = 0.05;
const MAX_PB: f64 = 3.0;
const GROWTH: f64 = 0.15;
const MAX_DE: f64 = 0.5;

struct Year {
    revenue: f64,
    profit: f64,
    fcf: f64,
    debt: f64,
    equity: f64,
    shares: f64,
}

fn year(values: &BTreeMap<String, f64>) -> Option<Year> {
    let v = |k: &str| values.get(k).copied();
    Some(Year {
        revenue: v("TotalRevenue")?,
        profit: v("NetIncome")?,
        fcf: v("FreeCashFlow")?,
        debt: v("TotalDebt").unwrap_or(0.0),
        equity: v("StockholdersEquity")?,
        shares: v("OrdinarySharesNumber")?,
    })
}

/// The rule on the last two years published by `as_of`, at `price`. Some(pass) when the data
/// is there; the reasons it passes or fails.
fn rule(f: &Fundamentals, as_of: NaiveDate, price: f64, small: f64) -> Option<(bool, f64)> {
    let cutoff = as_of - Duration::days(PUBLISHED_DAYS);
    let years: Vec<&_> = f.annual.iter().filter(|p| p.end <= cutoff).collect();
    let (prev, last) = (years.get(years.len().checked_sub(2)?)?, years.last()?);
    // Lenders and investment companies (no current assets in their statements): out.
    if !last.values.contains_key("CurrentAssets") {
        return None;
    }
    let (a, b) = (year(&prev.values)?, year(&last.values)?);
    let cap = price * b.shares;
    if !(cap > 0.0 && b.equity > 0.0 && a.revenue > 0.0 && a.profit > 0.0) {
        return None;
    }
    let pass = cap < small
        && b.profit > 0.0
        && b.fcf / cap >= FCF_YIELD
        && cap / b.equity <= MAX_PB
        && b.revenue / a.revenue - 1.0 >= GROWTH
        && b.profit / a.profit - 1.0 >= GROWTH
        && b.debt / b.equity <= MAX_DE;
    Some((pass, cap))
}

fn price_on(c: &ChartData, day: NaiveDate) -> Option<f64> {
    c.bars
        .iter()
        .rfind(|b| b.date <= day)
        .map(|b| b.adjusted_close())
}

async fn cached<T: serde::Serialize + serde::de::DeserializeOwned>(
    path: PathBuf,
    fetch: impl std::future::Future<Output = Option<T>>,
) -> Option<T> {
    if let Ok(text) = std::fs::read_to_string(&path) {
        return serde_json::from_str(&text).ok();
    }
    let got = fetch.await;
    // An empty answer is remembered too, so a rerun doesn't ask again.
    let _ = std::fs::write(&path, serde_json::to_string(&got).unwrap_or_default());
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    got
}

/// S&P SmallCap 600 members from Wikipedia (the same source as `index_members/*.txt`).
async fn sp600(dir: &Path) -> Vec<String> {
    let path = dir.join("sp600.txt");
    if let Ok(t) = std::fs::read_to_string(&path) {
        return t.lines().map(String::from).collect();
    }
    let html = reqwest::Client::new()
        .get("https://en.wikipedia.org/wiki/List_of_S%26P_600_companies")
        .header("user-agent", "market-intelligence-core study (research)")
        .send()
        .await
        .ok();
    let html = match html {
        Some(r) => r.text().await.unwrap_or_default(),
        None => String::new(),
    };
    // Each ticker is the text of an `external text` link in the members table.
    let mut syms: Vec<String> = html
        .split(r#"class="external text""#)
        .skip(1)
        .filter_map(|part| {
            let t = part.split_once('>')?.1.split_once("</a>")?.0;
            (!t.is_empty() && t.len() <= 6 && t.chars().all(|c| c.is_ascii_uppercase() || c == '.'))
                .then(|| t.replace('.', "-"))
        })
        .collect();
    syms.sort();
    syms.dedup();
    let _ = std::fs::write(&path, syms.join("\n"));
    syms
}

/// NSE shares (no ETFs) that traded ₹1 crore or more on the last day of NSE's files.
fn nse_symbols() -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir("target/five_star/days")
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.path()).collect())
        .unwrap_or_else(|_| Vec::new());
    files.retain(|p: &PathBuf| {
        p.extension().is_some_and(|x| x == "tsv") && std::fs::metadata(p).is_ok_and(|m| m.len() > 0)
    });
    files.sort();
    let Some(last) = files.last() else {
        return Vec::new();
    };
    std::fs::read_to_string(last)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let v: Vec<&str> = l.split('\t').collect();
            let (c, vol) = (
                v.get(4)?.parse::<f64>().ok()?,
                v.get(6)?.parse::<f64>().ok()?,
            );
            (c * vol >= 1e7 && !v[0].contains("BEES") && !v[0].contains("ETF"))
                .then(|| format!("{}.NS", v[0]))
        })
        .collect()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let dir = Path::new("target/potential");
    std::fs::create_dir_all(dir.join("cache"))?;
    let yahoo = YahooClient::new("https://query1.finance.yahoo.com");
    let start = NaiveDate::from_ymd_opt(START.0, START.1, START.2).expect("date");
    let today = chrono::Utc::now().date_naive();
    let markets = [
        ("NSE", nse_symbols(), SMALL_INR),
        ("US", sp600(dir).await, SMALL_USD),
    ];
    let mut json_markets = Vec::new();
    let mut md = format!(
        "# Possible multibaggers: the business rule from {start}, to {today}\n\nRule (banks, lenders and investment companies left out): small (under ₹5,000 cr / $2 bn), profitable, free-cash-flow yield ≥ 5%, price-to-book ≤ 3, sales and profit each up ≥ 15% on the year, debt ≤ half of equity. Prices adjusted for splits and dividends.\n\n| Market | Group | Companies | Median multiple | Doubled | 5× | 10× | Lost half or more |\n|---|---|---|---|---|---|---|---|\n"
    );
    for (market, symbols, small) in markets {
        eprintln!("{market}: {} companies", symbols.len());
        let (mut all, mut picked, mut now_list) = (Vec::new(), Vec::new(), Vec::new());
        for (k, sym) in symbols.iter().enumerate() {
            let safe = sym.replace(['^', '='], "_");
            let f: Option<Fundamentals> =
                cached(dir.join("cache").join(format!("{safe}.f.json")), async {
                    yahoo.fundamentals(sym).await.ok().map(|a| (*a).clone())
                })
                .await;
            let Some(f) = f else { continue };
            let c: Option<ChartData> =
                cached(dir.join("cache").join(format!("{safe}.c.json")), async {
                    yahoo.chart(sym, "5y").await.ok().map(|a| (*a).clone())
                })
                .await;
            let Some(c) = c else { continue };
            if k % 200 == 0 {
                eprintln!("  {k}/{}", symbols.len());
            }
            let (Some(p0), Some(p1)) = (
                price_on(&c, start),
                c.bars.last().map(|b| b.adjusted_close()),
            ) else {
                continue;
            };
            if let Some((pass, cap)) = rule(&f, start, p0, small)
                && cap < small
            {
                let m = p1 / p0;
                all.push(m);
                if pass {
                    picked.push((sym.clone(), m));
                }
            }
            if let Some((true, cap)) = rule(&f, today, p1, small) {
                now_list.push(serde_json::json!({"symbol": sym, "name": c.meta.name, "cap": cap, "price": p1, "currency": c.meta.currency}));
            }
        }
        let stats = |v: &[f64]| {
            let mut s = v.to_vec();
            s.sort_by(f64::total_cmp);
            let n = s.len().max(1) as f64;
            let share = |f: &dyn Fn(f64) -> bool| s.iter().filter(|x| f(**x)).count() as f64 / n;
            serde_json::json!({
                "n": s.len(), "median": s.get(s.len() / 2).copied(),
                "doubled": share(&|x| x >= 2.0), "five": share(&|x| x >= 5.0), "ten": share(&|x| x >= 10.0),
                "lost_half": share(&|x| x <= 0.5),
            })
        };
        let picks: Vec<f64> = picked.iter().map(|p| p.1).collect();
        for (name, s) in [
            ("every small company", stats(&all)),
            ("passing the rule", stats(&picks)),
        ] {
            let pct = |k: &str| {
                s[k].as_f64()
                    .map_or("–".into(), |x| format!("{:.0}%", x * 100.0))
            };
            md += &format!(
                "| {market} | {name} | {} | {} | {} | {} | {} | {} |\n",
                s["n"],
                s["median"]
                    .as_f64()
                    .map_or("–".into(), |x| format!("{x:.2}×")),
                pct("doubled"),
                pct("five"),
                pct("ten"),
                pct("lost_half")
            );
        }
        json_markets.push(serde_json::json!({
            "market": market, "all": stats(&all), "rule": stats(&picks),
            "picked_then": picked.iter().map(|(s, m)| serde_json::json!({"symbol": s, "multiple": m})).collect::<Vec<_>>(),
            "candidates_now": now_list,
        }));
    }
    let json = serde_json::json!({"start": start, "to": today, "markets": json_markets,
        "rule": "not a bank, lender or investment company; small (under ₹5,000 cr / $2 bn), profitable, free-cash-flow yield ≥ 5%, price-to-book ≤ 3, sales and profit each up ≥ 15% on the year, debt ≤ half of equity"});
    std::fs::write(
        dir.join("results.json"),
        serde_json::to_string_pretty(&json)?,
    )?;
    std::fs::write(dir.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
