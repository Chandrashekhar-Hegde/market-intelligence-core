//! Does the partner's 5-Star Setup make money on NSE? (#229) `cargo run --release -p gm-api --bin
//! five_star -- [out_dir]` (default `target/five_star`).
//!
//! - **Data:** NSE's own daily file for every trading day from mid-2015 (every EQ listing that
//!   day, so stocks later delisted are in: no survivorship bias), adjusted for splits and bonuses
//!   from the file's own previous close. NIFTY 50 and NIFTY Smallcap 100 closes come from NSE's
//!   daily index file (Yahoo has no Smallcap 100 history). Files are cached under
//!   `<out_dir>/days`, so a rerun reads nothing from NSE.
//! - **Setup and exits:** `gm_domain::analysis::setup`, the same code the app's Setup check
//!   runs. Rules were fixed before this ran (docs/CONSTANTS.md).
//! - **Benchmark:** for each setup trade, 20 random NSE listings bought on the same day with the
//!   same stop distance and the same exit: what buying anything that day would have done.
//! - **Luck:** the deflated Sharpe ratio over every exit and filter tried (Bailey & López de
//!   Prado 2014), and the two halves of the sample separately.
//!
//! Writes `results.json` and `results.md` in the output directory.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use gm_domain::analysis::setup::{
    COST, Exit, MAX_DEPTH, Ohlcv, TIGHT_RATIO, Trade, breakeven_win, breakouts, deflated_sharpe,
    no_edge_win, simulate,
};
use gm_domain::indicators::ema_series;
use gm_integrations::bhavcopy;
use serde_json::{Value, json};

const NSE_ARCHIVES: &str = "https://nsearchives.nseindia.com";
/// Enough history before 2016 for the 200-day trend and a 170-session base.
const FIRST_DAY: (i32, u32, u32) = (2015, 1, 1);
/// Liquid enough to trade at the open: ₹1 crore traded a day over the last 20 sessions.
const MIN_VALUE: f64 = 1e7;
const RANDOM_PER_TRADE: usize = 20;
const EXITS: [Exit; 9] = [
    Exit::Book,
    Exit::Quick,
    Exit::Fixed(1.0),
    Exit::Fixed(1.5),
    Exit::Fixed(2.0),
    Exit::Fixed(3.0),
    Exit::Fixed(4.0),
    Exit::Fixed(5.0),
    Exit::Fixed(8.0),
];
const FILTERS: [&str; 3] = [
    "none",
    "NIFTY above its 10 EMA",
    "NIFTY and Smallcap above their 10 EMA",
];

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/five_star".into()),
    );
    std::fs::create_dir_all(out.join("days"))?;
    let days = load_days(&out.join("days")).await?;
    eprintln!(
        "{} trading days, {} to {}",
        days.len(),
        days[0].0,
        days[days.len() - 1].0
    );
    let series = build_series(&days);
    eprintln!("{} listings", series.len());
    // Each index above its 10-day EMA, by date (read at the breakout close).
    let above = |k: usize| -> HashMap<NaiveDate, bool> {
        let closes: Vec<(NaiveDate, f64)> = days
            .iter()
            .filter_map(|(d, _, ix)| Some((*d, ix.as_ref()?[k])))
            .collect();
        let values: Vec<f64> = closes.iter().map(|(_, c)| *c).collect();
        let ema = ema_series(&values, 10);
        closes
            .iter()
            .zip(ema)
            .filter(|(_, e)| e.is_finite())
            .map(|((d, c), e)| (*d, *c > e))
            .collect()
    };
    let (nifty, small) = (above(0), above(1));
    eprintln!(
        "market filter: {} days for NIFTY, {} for Smallcap",
        nifty.len(),
        small.len()
    );
    let split = days[days.len() / 2].0;
    let first_trade_day = NaiveDate::from_ymd_opt(2016, 1, 1).expect("date");

    // Every first breakout of a base, with its checklist, on liquid listings.
    struct Candidate {
        symbol: usize,
        /// Index of the entry day in that listing's series.
        entry: usize,
        date: NaiveDate,
        stop: f64,
        depth: f64,
        passes: bool,
        tightness: f64,
        /// Which checklist items held: trend, shallow, tight, mother or touches, volume.
        items: [bool; 5],
    }
    let mut candidates = Vec::new();
    for (k, s) in series.iter().enumerate() {
        for (t, c) in breakouts(&s.bars) {
            let date = s.dates[t + 1];
            let value = (t.saturating_sub(19)..=t)
                .map(|d| s.bars[d].close * s.bars[d].volume)
                .sum::<f64>()
                / 20.0;
            if date < first_trade_day || value < MIN_VALUE {
                continue;
            }
            candidates.push(Candidate {
                symbol: k,
                entry: t + 1,
                date,
                stop: c.stop,
                depth: c.depth,
                passes: c.passes,
                tightness: c.tightness,
                items: [
                    c.above_trend,
                    c.depth <= MAX_DEPTH,
                    c.tightness <= TIGHT_RATIO,
                    c.mother_low.is_some() || c.touches >= 2,
                    c.volume_ratio > 1.0,
                ],
            });
        }
    }
    let held: Vec<usize> = (0..5)
        .map(|i| candidates.iter().filter(|c| c.items[i]).count())
        .collect();
    eprintln!("items held (trend, shallow, tight, mother/touches, volume): {held:?}");
    let mut by_year: BTreeMap<i32, [usize; 3]> = BTreeMap::new();
    for c in &candidates {
        let y = by_year.entry(c.date.year()).or_default();
        y[0] += 1;
        y[1] += usize::from(c.passes);
    }
    for (d, _, ix) in &days {
        if ix.is_some() {
            by_year.entry(d.year()).or_default()[2] += 1;
        }
    }
    eprintln!("by year [breakouts, passing, days with index closes]: {by_year:?}");
    let mut tight: Vec<f64> = candidates.iter().map(|c| c.tightness).collect();
    tight.sort_by(f64::total_cmp);
    let q = |p: f64| {
        tight
            .get((p * tight.len() as f64) as usize)
            .copied()
            .unwrap_or(f64::NAN)
    };
    eprintln!(
        "tightness at breakouts: 10% {:.2}, 33% {:.2}, 50% {:.2}, 67% {:.2}",
        q(0.1),
        q(1.0 / 3.0),
        q(0.5),
        q(2.0 / 3.0)
    );
    eprintln!(
        "{} breakouts on liquid listings; {} pass the whole checklist",
        candidates.len(),
        candidates.iter().filter(|c| c.passes).count()
    );

    // Who traded on each date, for the random benchmark.
    let mut on_day: BTreeMap<NaiveDate, Vec<(usize, usize)>> = BTreeMap::new();
    for (k, s) in series.iter().enumerate() {
        for (i, d) in s.dates.iter().enumerate().skip(200) {
            on_day.entry(*d).or_default().push((k, i));
        }
    }
    let mut rng = SplitMix(42);
    let filter_ok = |f: usize, d: NaiveDate| match f {
        0 => true,
        1 => nifty.get(&d).copied().unwrap_or(false),
        _ => nifty.get(&d).copied().unwrap_or(false) && small.get(&d).copied().unwrap_or(false),
    };
    // The market filter is read at the breakout close, the day before entry.
    let day_before = |c: &Candidate| series[c.symbol].dates[c.entry - 1];

    let mut rows = Vec::new();
    for (f, fname) in FILTERS.iter().enumerate() {
        for exit in EXITS {
            let picked: Vec<&Candidate> = candidates
                .iter()
                .filter(|c| c.passes && filter_ok(f, day_before(c)))
                .collect();
            let mut trades = Vec::new();
            let mut random = Vec::new();
            for c in &picked {
                let s = &series[c.symbol];
                let Some(t) = simulate(&s.bars, c.entry, c.stop, exit) else {
                    continue;
                };
                trades.push((c.date, t));
                let pool = &on_day[&c.date];
                for _ in 0..RANDOM_PER_TRADE {
                    let (k, i) = pool[rng.below(pool.len())];
                    let b = &series[k].bars;
                    if let Some(r) = simulate(b, i, b[i].open * (1.0 - t.risk), exit) {
                        random.push(r);
                    }
                }
            }
            rows.push(summarise(fname, exit, &trades, &random, split));
        }
    }
    // Luck: every combination tried counts as a trial.
    let srs: Vec<f64> = rows
        .iter()
        .filter_map(|r| r["sharpe_per_trade"].as_f64())
        .collect();
    let var_sr = variance(&srs);
    for r in &mut rows {
        let (Some(sr), Some(n)) = (r["sharpe_per_trade"].as_f64(), r["trades"].as_u64()) else {
            continue;
        };
        let dsr = deflated_sharpe(
            sr,
            n as usize,
            r["skew"].as_f64().unwrap_or(0.0),
            r["kurtosis"].as_f64().unwrap_or(3.0),
            srs.len(),
            var_sr,
        );
        r["deflated_sharpe"] = json!(dsr);
    }

    // How much the two judged items matter (book exit, no filter): every other item holds.
    let vary = |item: usize, keep: &dyn Fn(&Candidate) -> bool| {
        let trades: Vec<Trade> = candidates
            .iter()
            .filter(|c| (0..5).all(|i| i == item || c.items[i]) && keep(c))
            .filter_map(|c| simulate(&series[c.symbol].bars, c.entry, c.stop, Exit::Book))
            .collect();
        let rs: Vec<f64> = trades.iter().map(|t| t.r).collect();
        json!({ "trades": trades.len(), "mean_r": mean(&rs) })
    };
    let depth = [0.15, MAX_DEPTH, 0.35].map(|limit| {
        let mut v = vary(1, &|c| c.depth <= limit);
        v["max_depth"] = json!(limit);
        v
    });
    let tightness = [0.84, TIGHT_RATIO, f64::INFINITY].map(|limit| {
        let mut v = vary(2, &|c| c.tightness <= limit);
        v["max_tightness"] = json!(if limit.is_finite() { Some(limit) } else { None });
        v
    });

    // The book's claim: breakouts fail more when NIFTY is under its 10 EMA. A failure is a
    // stop hit before the trade was ever up one risk unit.
    let failures = [true, false].map(|is_above| {
        let ts: Vec<Trade> = candidates
            .iter()
            .filter(|c| c.passes && nifty.get(&day_before(c)).copied() == Some(is_above))
            .filter_map(|c| simulate(&series[c.symbol].bars, c.entry, c.stop, Exit::Fixed(2.0)))
            .collect();
        let failed = ts.iter().filter(|t| !t.reached_1r).count();
        (ts.len(), failed)
    });
    let (na, fa) = failures[0];
    let (nb, fb) = failures[1];
    let (pa, pb) = (fa as f64 / na.max(1) as f64, fb as f64 / nb.max(1) as f64);
    let pooled = (fa + fb) as f64 / (na + nb).max(1) as f64;
    let z = (pb - pa)
        / (pooled * (1.0 - pooled) * (1.0 / na.max(1) as f64 + 1.0 / nb.max(1) as f64)).sqrt();

    let result = json!({
        "run_on": chrono::Utc::now().date_naive().to_string(),
        "days": { "first": days[0].0.to_string(), "last": days[days.len() - 1].0.to_string(), "count": days.len(), "split": split.to_string() },
        "listings": series.len(),
        "breakouts": candidates.len(),
        "passing": candidates.iter().filter(|c| c.passes).count(),
        "rows": rows,
        "depth": depth,
        "tightness": tightness,
        "failure_when_nifty_above_10ema": { "trades": na, "failed": fa, "rate": pa },
        "failure_when_nifty_below_10ema": { "trades": nb, "failed": fb, "rate": pb, "z_vs_above": z },
    });
    std::fs::write(
        out.join("results.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    std::fs::write(out.join("results.md"), markdown(&result))?;
    println!("{}", markdown(&result));
    Ok(())
}

struct Listing {
    dates: Vec<NaiveDate>,
    bars: Vec<Ohlcv>,
}

/// Every day's file (weekends answer 404 unless NSE traded) from `FIRST_DAY` to yesterday, from the cache or NSE (4 at a time).
type Day = (NaiveDate, Vec<bhavcopy::Row>, Option<[f64; 2]>);

async fn load_days(cache: &Path) -> anyhow::Result<Vec<Day>> {
    let (y, m, d) = FIRST_DAY;
    let mut day = NaiveDate::from_ymd_opt(y, m, d).expect("date");
    let today = chrono::Utc::now().date_naive();
    let mut wanted = Vec::new();
    while day < today {
        // Weekends too: a missed Muhurat or Budget-day session would read as a split.
        wanted.push(day);
        day += chrono::Duration::days(1);
    }
    let http = bhavcopy::client();
    let mut out = Vec::new();
    for chunk in wanted.chunks(4) {
        let got = futures_util::future::join_all(chunk.iter().map(|d| async {
            let rows = one_day(&http, cache, *d).await?;
            let index = if rows.is_empty() {
                None
            } else {
                indices(&http, cache, *d).await?
            };
            anyhow::Ok((rows, index))
        }))
        .await;
        for (d, got) in chunk.iter().zip(got) {
            let (rows, index) = got?;
            if !rows.is_empty() {
                out.push((*d, rows, index));
            }
        }
        if out.len() % 250 == 0 && !out.is_empty() {
            eprintln!("… {} days read", out.len());
        }
    }
    Ok(out)
}

async fn one_day(
    http: &reqwest::Client,
    cache: &Path,
    d: NaiveDate,
) -> anyhow::Result<Vec<bhavcopy::Row>> {
    let file = cache.join(format!("{d}.tsv"));
    if let Ok(text) = std::fs::read_to_string(&file) {
        return Ok(text
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                let n = |i: usize| f.get(i)?.parse().ok();
                Some(bhavcopy::Row {
                    symbol: f.first()?.to_string(),
                    open: n(1)?,
                    high: n(2)?,
                    low: n(3)?,
                    close: n(4)?,
                    prev_close: n(5)?,
                    volume: n(6)?,
                    name: f.get(7).filter(|x| !x.is_empty()).map(|x| x.to_string()),
                })
            })
            .collect());
    }
    let mut last = None;
    for _ in 0..3 {
        match bhavcopy::fetch(http, NSE_ARCHIVES, d).await {
            Ok(rows) => {
                let text: String = rows
                    .iter()
                    .map(|r| {
                        // The 8th column is NSE's name for the listing (newer files only), so
                        // the studies can tell an ETF whose symbol carries no marker.
                        format!(
                            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                            r.symbol,
                            r.open,
                            r.high,
                            r.low,
                            r.close,
                            r.prev_close,
                            r.volume,
                            r.name.as_deref().unwrap_or_default()
                        )
                    })
                    .collect();
                std::fs::write(&file, text)?;
                return Ok(rows);
            }
            // A 403 is NSE throttling a fast client, not a missing file (that is a 404, which
            // `fetch` turns into an empty day): wait and try again.
            Err(e) => {
                last = Some(e);
                tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            }
        }
    }
    Err(anyhow::anyhow!("{d}: {:?}", last))
}

/// NIFTY 50 and Smallcap 100 closes from NSE's daily index file (cached; None if absent).
async fn indices(
    http: &reqwest::Client,
    cache: &Path,
    d: NaiveDate,
) -> anyhow::Result<Option<[f64; 2]>> {
    let file = cache.join(format!("{d}.idx"));
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(_) => {
            // A refused day is left uncached (a later run tries again) and counts as missing.
            let Ok(t) = bhavcopy::fetch_indices(http, NSE_ARCHIVES, d).await else {
                return Ok(None);
            };
            std::fs::write(&file, &t)?;
            t
        }
    };
    Ok(bhavcopy::parse_indices(&text))
}

/// Each listing's days, adjusted backwards for splits and bonuses: where the file's previous
/// close differs from the last close, earlier prices are scaled by the ratio.
fn build_series(days: &[Day]) -> Vec<Listing> {
    let mut by_symbol: HashMap<&str, Vec<(NaiveDate, &bhavcopy::Row)>> = HashMap::new();
    for (d, rows, _) in days {
        for r in rows {
            by_symbol
                .entry(r.symbol.as_str())
                .or_default()
                .push((*d, r));
        }
    }
    let mut out: Vec<Listing> = by_symbol
        .into_values()
        .filter(|v| v.len() > 400)
        .map(|v| {
            let mut factor = vec![1.0; v.len()];
            for i in (1..v.len()).rev() {
                let ratio = v[i].1.prev_close / v[i - 1].1.close;
                // NSE adjusted the previous close (a split it recorded), or didn't and the day's
                // move is beyond any price band (`quality::real_move`): either way, rescale.
                let step = if (ratio - 1.0).abs() > 0.001 && ratio > 0.0 {
                    ratio
                } else if gm_domain::quality::real_move(v[i].1.close, v[i].1.prev_close) == 0.0
                    && v[i].1.close > 0.0
                    && v[i].1.prev_close > 0.0
                {
                    v[i].1.close / v[i].1.prev_close
                } else {
                    1.0
                };
                factor[i - 1] = factor[i] * step;
            }
            Listing {
                dates: v.iter().map(|(d, _)| *d).collect(),
                bars: v
                    .iter()
                    .zip(&factor)
                    .map(|((_, r), f)| Ohlcv {
                        open: r.open * f,
                        high: r.high * f,
                        low: r.low * f,
                        close: r.close * f,
                        volume: r.volume / f,
                    })
                    .collect(),
            }
        })
        .collect();
    out.sort_by_key(|l| l.dates[0]);
    out
}

fn summarise(
    filter: &str,
    exit: Exit,
    trades: &[(NaiveDate, Trade)],
    random: &[Trade],
    split: NaiveDate,
) -> Value {
    let rs: Vec<f64> = trades.iter().map(|(_, t)| t.r).collect();
    let rets: Vec<f64> = trades.iter().map(|(_, t)| t.ret).collect();
    let random_r: Vec<f64> = random.iter().map(|t| t.r).collect();
    let half = |first: bool| -> Vec<f64> {
        trades
            .iter()
            .filter(|(d, _)| (*d < split) == first)
            .map(|(_, t)| t.r)
            .collect()
    };
    let (sd, n) = (variance(&rets).sqrt(), rets.len() as f64);
    let m = mean(&rets);
    let moment = |k: i32| rets.iter().map(|r| ((r - m) / sd).powi(k)).sum::<f64>() / n;
    let dates = || trades.iter().map(|(d, _)| *d);
    let years = dates()
        .min()
        .zip(dates().max())
        .map_or(1.0, |(a, b)| ((b - a).num_days() as f64 / 365.25).max(1.0));
    let mean_risk = mean(&trades.iter().map(|(_, t)| t.risk).collect::<Vec<_>>());
    let diff = mean(&rs) - mean(&random_r);
    let se = (variance(&rs) / n.max(1.0) + variance(&random_r) / (random_r.len() as f64).max(1.0))
        .sqrt();
    json!({
        "filter": filter,
        "exit": match exit { Exit::Book => "book".to_string(), Exit::Quick => "call (+10% in 2 days)".to_string(), Exit::Fixed(k) => format!("1:{k}") },
        "trades": trades.len(),
        "per_year": trades.len() as f64 / years,
        "win_rate": rs.iter().filter(|r| **r > 0.0).count() as f64 / n.max(1.0),
        "no_edge_win": match exit { Exit::Fixed(k) => Some(no_edge_win(k)), _ => None },
        "breakeven_win": match exit { Exit::Fixed(k) => Some(breakeven_win(k, COST / mean_risk.max(1e-9))), _ => None },
        "mean_r": mean(&rs),
        "median_r": median(&rs),
        "mean_return": m,
        "mean_days": mean(&trades.iter().map(|(_, t)| t.days as f64).collect::<Vec<_>>()),
        "random_mean_r": mean(&random_r),
        "beat_random_by_r": diff,
        "beat_random_se": se,
        "first_half_mean_r": mean(&half(true)),
        "second_half_mean_r": mean(&half(false)),
        "sharpe_per_trade": (sd > 0.0).then_some(m / sd),
        "skew": moment(3),
        "kurtosis": moment(4),
    })
}

fn markdown(r: &Value) -> String {
    let pct = |v: &Value| {
        v.as_f64()
            .map_or("–".into(), |x| format!("{:.0}%", x * 100.0))
    };
    let num = |v: &Value| v.as_f64().map_or("–".into(), |x| format!("{x:+.2}"));
    let mut s = format!(
        "# The 5-Star Setup on NSE ({} to {}, run {})\n\n{} listings, {} first breakouts of a base on liquid listings, {} passing the whole checklist.\n\n| Market filter | Exit | Trades | A year | Won | No-edge win | Break-even win | Mean R | Random entries' mean R | Beat random by (±2 SE) | 1st half R | 2nd half R | Deflated Sharpe |\n|---|---|---|---|---|---|---|---|---|---|---|---|---|\n",
        r["days"]["first"].as_str().unwrap_or(""),
        r["days"]["last"].as_str().unwrap_or(""),
        r["run_on"].as_str().unwrap_or(""),
        r["listings"],
        r["breakouts"],
        r["passing"],
    );
    for row in r["rows"].as_array().into_iter().flatten() {
        s.push_str(&format!(
            "| {} | {} | {} | {:.0} | {} | {} | {} | {} | {} | {} (±{:.2}) | {} | {} | {} |\n",
            row["filter"].as_str().unwrap_or(""),
            row["exit"].as_str().unwrap_or(""),
            row["trades"],
            row["per_year"].as_f64().unwrap_or(0.0),
            pct(&row["win_rate"]),
            pct(&row["no_edge_win"]),
            pct(&row["breakeven_win"]),
            num(&row["mean_r"]),
            num(&row["random_mean_r"]),
            num(&row["beat_random_by_r"]),
            2.0 * row["beat_random_se"].as_f64().unwrap_or(0.0),
            num(&row["first_half_mean_r"]),
            num(&row["second_half_mean_r"]),
            pct(&row["deflated_sharpe"]),
        ));
    }
    s.push_str("\n**How shallow (book exit, no filter):** ");
    for d in r["depth"].as_array().into_iter().flatten() {
        s.push_str(&format!(
            "at most {} deep: {} trades, mean R {}; ",
            pct(&d["max_depth"]),
            d["trades"],
            num(&d["mean_r"])
        ));
    }
    s.push_str("\n**How tight (book exit, no filter):** ");
    for d in r["tightness"].as_array().into_iter().flatten() {
        s.push_str(&format!(
            "{}: {} trades, mean R {}; ",
            d["max_tightness"]
                .as_f64()
                .map_or("no tightness rule".into(), |x| format!(
                    "right side at most {x:.2} of the base"
                )),
            d["trades"],
            num(&d["mean_r"])
        ));
    }
    let a = &r["failure_when_nifty_above_10ema"];
    let b = &r["failure_when_nifty_below_10ema"];
    s.push_str(&format!(
        "\n\n**Breakouts that failed** (stopped before ever being up 1R, 1:2 exit): {} of {} with NIFTY above its 10 EMA, {} of {} below it (z = {:.1}).\n",
        pct(&a["rate"]),
        a["trades"],
        pct(&b["rate"]),
        b["trades"],
        b["z_vs_above"].as_f64().unwrap_or(0.0)
    ));
    s
}

fn mean(x: &[f64]) -> f64 {
    if x.is_empty() {
        f64::NAN
    } else {
        x.iter().sum::<f64>() / x.len() as f64
    }
}

fn median(x: &[f64]) -> f64 {
    let mut v = x.to_vec();
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn variance(x: &[f64]) -> f64 {
    let m = mean(x);
    if x.len() < 2 {
        0.0
    } else {
        x.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (x.len() - 1) as f64
    }
}

/// Seeded and dependency-free: the random benchmark is the same on every run.
struct SplitMix(u64);
impl SplitMix {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 1:2 split on day 3: prices before it are halved, so the series has no false crash.
    #[test]
    fn a_split_is_adjusted_out_of_the_history() {
        let row = |close: f64, prev: f64| bhavcopy::Row {
            symbol: "X".into(),
            open: close,
            high: close,
            low: close,
            close,
            prev_close: prev,
            volume: 10.0,
            name: None,
        };
        let d = |n: u32| NaiveDate::from_ymd_opt(2020, 1, n).unwrap();
        let mut days: Vec<Day> = vec![
            (d(1), vec![row(200.0, 198.0)], None),
            (d(2), vec![row(202.0, 200.0)], None),
            (d(3), vec![row(102.0, 101.0)], None),
        ];
        for i in 4..500u32 {
            days.push((
                d(1) + chrono::Duration::days(i as i64),
                vec![row(102.0, 102.0)],
                None,
            ));
        }
        let s = build_series(&days);
        assert!(
            (s[0].bars[0].close - 100.0).abs() < 1e-9 && (s[0].bars[1].close - 101.0).abs() < 1e-9
        );
        assert!((s[0].bars[0].volume - 20.0).abs() < 1e-9);
        assert_eq!(s[0].bars[2].close, 102.0);
    }
}
