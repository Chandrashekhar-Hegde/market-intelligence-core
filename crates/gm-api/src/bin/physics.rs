//! Markets as a physical system, measured on every liquid NSE share (0.19). Reads NSE's daily
//! files from the 5-Star study's cache (`cargo run --release -p gm-api --bin five_star` fills
//! `target/five_star/days` first) and writes `target/physics/results.json` and `results.md`.
//!
//! Topics 1 and 2 (#263): how many liquid shares pass each of a random walk's three tests, their
//! diffusion exponents, and how often √t-scaled ranges held.
use std::{collections::HashMap, path::Path};

use chrono::NaiveDate;
use gm_domain::analysis::{diffusion, distribution, predictability, tails};

/// Liquid: a median of at least ₹1 crore traded a day over the last year (the screen's own rule,
/// `screen::MIN_TRADED_VALUE`), and at least four years of days.
const MIN_VALUE: f64 = 1e7;
const MIN_DAYS: usize = 1_000;
/// The pooled losses' x_min is searched among this many largest.
const POOLED_TAIL: usize = 20_000;

struct Row {
    close: f64,
    prev_close: f64,
    value: f64,
}

fn main() -> anyhow::Result<()> {
    let cache = Path::new("target/five_star/days");
    let mut files: Vec<_> = std::fs::read_dir(cache)
        .map_err(|e| anyhow::anyhow!("{}: {e}; run the five_star study first", cache.display()))?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "tsv"))
        .collect();
    files.sort();
    // symbol -> (date, row), in date order.
    let mut series: HashMap<String, Vec<(NaiveDate, Row)>> = HashMap::new();
    for f in &files {
        let Some(date) = f
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<NaiveDate>().ok())
        else {
            continue;
        };
        for line in std::fs::read_to_string(f)?.lines() {
            let v: Vec<&str> = line.split('\t').collect();
            let n = |i: usize| v.get(i).and_then(|x| x.parse::<f64>().ok());
            if let (Some(close), Some(prev_close), Some(volume)) = (n(4), n(5), n(6)) {
                series.entry(v[0].to_string()).or_default().push((
                    date,
                    Row {
                        close,
                        prev_close,
                        value: close * volume,
                    },
                ));
            }
        }
    }
    let mut stats = Vec::new();
    let mut tail_stats: Vec<tails::Tails> = Vec::new();
    let mut pooled: Vec<f64> = Vec::new();
    for (symbol, rows) in &series {
        if rows.len() < MIN_DAYS {
            continue;
        }
        let mut values: Vec<f64> = rows[rows.len() - 250..].iter().map(|r| r.1.value).collect();
        values.sort_by(f64::total_cmp);
        if values[values.len() / 2] < MIN_VALUE {
            continue;
        }
        // Returns from NSE's own previous close: split- and bonus-adjusted by the exchange.
        let returns: Vec<f64> = rows
            .windows(2)
            .map(|w| (w[1].1.close / w[1].1.prev_close).ln())
            .filter(|r| r.is_finite() && r.abs() < std::f64::consts::LN_2)
            .collect();
        let mut level = 0.0;
        let log_prices: Vec<f64> = std::iter::once(0.0)
            .chain(returns.iter().map(|r| {
                level += r;
                level
            }))
            .collect();
        let p = predictability::test(&returns, &log_prices);
        let d = distribution::describe(&returns, 250.0);
        stats.push((symbol.clone(), diffusion::diffusion(&returns, &p, &d)));
        // Fat tails (#264): each share's tail, and its returns in units of its own swing for
        // the pooled test of the inverse cubic law.
        let sd = (returns.iter().map(|r| r * r).sum::<f64>() / returns.len() as f64).sqrt();
        pooled.extend(returns.iter().filter(|r| **r < 0.0).map(|r| -r / sd));
        tail_stats.push(tails::tails(&returns));
    }
    stats.sort_by(|a, b| a.0.cmp(&b.0));
    let n = stats.len() as f64;
    let share = |f: &dyn Fn(&diffusion::Diffusion) -> bool| {
        stats.iter().filter(|(_, d)| f(d)).count() as f64 / n
    };
    let quantiles = |xs: Vec<f64>| -> [f64; 3] {
        let mut xs = xs;
        xs.sort_by(f64::total_cmp);
        let q = |p: f64| xs[((p * (xs.len() - 1) as f64).round() as usize).min(xs.len() - 1)];
        [q(0.1), q(0.5), q(0.9)]
    };
    let h_returns = quantiles(stats.iter().filter_map(|(_, d)| d.h_returns).collect());
    let h_size = quantiles(stats.iter().filter_map(|(_, d)| d.h_size).collect());
    let sqrt_t: Vec<serde_json::Value> = diffusion::SQRT_T_HORIZONS
        .iter()
        .map(|&h| {
            let held: Vec<f64> = stats
                .iter()
                .filter_map(|(_, d)| d.sqrt_t.iter().find(|c| c.horizon == h).map(|c| c.held))
                .collect();
            let mean = held.iter().sum::<f64>() / held.len().max(1) as f64;
            serde_json::json!({"horizon": h, "stocks": held.len(), "mean_held": mean})
        })
        .collect();
    let first = files
        .first()
        .and_then(|f| f.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let last = files
        .last()
        .and_then(|f| f.file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let zetas = quantiles(
        tail_stats
            .iter()
            .filter_map(|t| t.power_law.as_ref().map(|p| p.zeta))
            .collect(),
    );
    let tested: Vec<&tails::Tails> = tail_stats
        .iter()
        .filter(|t| t.backtest_evt.is_some())
        .collect();
    let pass = |f: &dyn Fn(&tails::Tails) -> bool| {
        tested.iter().filter(|t| f(t)).count() as f64 / tested.len().max(1) as f64
    };
    let evt_pass = pass(&|t| t.backtest_evt.as_ref().is_some_and(|b| b.pass));
    let hist_pass = pass(&|t| t.backtest_hist.as_ref().is_some_and(|b| b.pass));
    // The pooled losses number over a million and the x_min search is quadratic: search the
    // largest 20,000 (about the worst 1%), where the tail is.
    pooled.sort_by(|a, b| b.total_cmp(a));
    pooled.truncate(POOLED_TAIL);
    let pooled_fit = tails::power_law(&pooled);
    let out = serde_json::json!({
        "run_on": chrono::Utc::now().date_naive(),
        "days": {"first": first, "last": last, "files": files.len()},
        "liquid_shares": stats.len(),
        "brownian": {
            "independent": share(&|d| d.brownian.independent),
            "bell_shaped": share(&|d| d.brownian.bell_shaped),
            "steady": share(&|d| d.brownian.steady),
            "all_three": share(&|d| d.brownian.independent && d.brownian.bell_shaped && d.brownian.steady),
        },
        "h_returns_p10_p50_p90": h_returns,
        "h_size_p10_p50_p90": h_size,
        "sqrt_t": sqrt_t,
        "tails": {
            "zeta_p10_p50_p90": zetas,
            "pooled": pooled_fit,
            "backtested_shares": tested.len(),
            "evt_99_pass": evt_pass,
            "historical_99_pass": hist_pass,
        },
    });
    let dir = Path::new("target/physics");
    std::fs::create_dir_all(dir)?;
    std::fs::write(
        dir.join("results.json"),
        serde_json::to_string_pretty(&out)?,
    )?;
    let pct = |x: f64| format!("{:.0}%", x * 100.0);
    let md = format!(
        "# Markets as a physical system on NSE ({first} to {last}, run {})\n\n{} liquid shares (₹1 crore a day or more, four years or more).\n\n**A random walk's three tests** (5%): independent steps {}, bell-shaped {}, steady size {}, all three {}.\n\n**Diffusion exponent (DFA), 10th / 50th / 90th percentile across shares:** moves {:.2} / {:.2} / {:.2}; size of moves {:.2} / {:.2} / {:.2}.\n\n**√t ranges (90% aimed):** {}.\n",
        out["run_on"].as_str().unwrap_or(""),
        stats.len(),
        pct(out["brownian"]["independent"].as_f64().unwrap_or(0.0)),
        pct(out["brownian"]["bell_shaped"].as_f64().unwrap_or(0.0)),
        pct(out["brownian"]["steady"].as_f64().unwrap_or(0.0)),
        pct(out["brownian"]["all_three"].as_f64().unwrap_or(0.0)),
        h_returns[0],
        h_returns[1],
        h_returns[2],
        h_size[0],
        h_size[1],
        h_size[2],
        sqrt_t
            .iter()
            .map(|s| format!(
                "{} days held {} on average across {} shares",
                s["horizon"],
                pct(s["mean_held"].as_f64().unwrap_or(0.0)),
                s["stocks"]
            ))
            .collect::<Vec<_>>()
            .join("; "),
    );
    let md = format!(
        "{md}\n**Fat tails:** tail exponent ζ across shares, 10th / 50th / 90th percentile {:.1} / {:.1} / {:.1}; all shares' losses pooled in units of their own swing: ζ = {} above {} swings ({} points). The 1-in-100-day limit passed its backtest for {} of {} shares with extreme value theory and {} by replaying the past.\n",
        zetas[0],
        zetas[1],
        zetas[2],
        pooled_fit
            .as_ref()
            .map_or("–".into(), |p| format!("{:.2}", p.zeta)),
        pooled_fit
            .as_ref()
            .map_or("–".into(), |p| format!("{:.1}", p.xmin)),
        pooled_fit.as_ref().map_or(0, |p| p.n_tail),
        pct(evt_pass),
        tested.len(),
        pct(hist_pass),
    );
    std::fs::write(dir.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}
