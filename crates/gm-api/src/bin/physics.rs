//! Markets as a physical system, measured on every liquid NSE share (0.19). Reads NSE's daily
//! files from the 5-Star study's cache (`cargo run --release -p gm-api --bin five_star` fills
//! `target/five_star/days` first) and writes `target/physics/results.json` and `results.md`.
//!
//! Topics 1 and 2 (#263): how many liquid shares pass each of a random walk's three tests, their
//! diffusion exponents, and how often √t-scaled ranges held.
use std::{collections::HashMap, path::Path};

use chrono::NaiveDate;
use gm_domain::analysis::{diffusion, distribution, impact, multi, predictability, rmt, tails};

/// Liquid: a median of at least ₹1 crore traded a day over the last year (the screen's own rule,
/// `screen::MIN_TRADED_VALUE`), and at least four years of days.
const MIN_VALUE: f64 = 1e7;
const MIN_DAYS: usize = 1_000;
/// The pooled losses' x_min is searched among this many largest.
const POOLED_TAIL: usize = 20_000;

struct Row {
    high: f64,
    low: f64,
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
            if let (Some(high), Some(low), Some(close), Some(prev_close), Some(volume)) =
                (n(2), n(3), n(4), n(5), n(6))
            {
                series.entry(v[0].to_string()).or_default().push((
                    date,
                    Row {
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
    let mut stats = Vec::new();
    let mut liquid: Vec<String> = Vec::new();
    let mut tail_stats: Vec<tails::Tails> = Vec::new();
    let mut pooled: Vec<f64> = Vec::new();
    // (daily swing, median daily value, Amihud, Corwin-Schultz spread) per liquid share.
    let mut mech: Vec<(f64, f64, f64, f64)> = Vec::new();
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
        liquid.push(symbol.clone());
        // Fat tails (#264): each share's tail, and its returns in units of its own swing for
        // the pooled test of the inverse cubic law.
        let sd = (returns.iter().map(|r| r * r).sum::<f64>() / returns.len() as f64).sqrt();
        pooled.extend(returns.iter().filter(|r| **r < 0.0).map(|r| -r / sd));
        tail_stats.push(tails::tails(&returns));
        // Mechanics (#266): the last year's swing, traded value, Amihud and spread.
        let year = &rows[rows.len() - 250..];
        let yr: Vec<f64> = year
            .windows(2)
            .map(|w| (w[1].1.close / w[1].1.prev_close).ln())
            .collect();
        let yv: Vec<f64> = year[1..].iter().map(|r| r.1.value).collect();
        let m = yr.iter().sum::<f64>() / yr.len() as f64;
        let sd = (yr.iter().map(|x| (x - m).powi(2)).sum::<f64>() / yr.len() as f64).sqrt();
        let hi: Vec<f64> = year.iter().map(|r| r.1.high).collect();
        let lo: Vec<f64> = year.iter().map(|r| r.1.low).collect();
        if let (Some(a), Some(c)) = (impact::amihud(&yr, &yv), impact::corwin_schultz(&hi, &lo)) {
            mech.push((sd, values[values.len() / 2], a, c));
        }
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
        "random_matrices": rmt_study(&series),
        "mechanics": mechanics(&mech),
        "temperature": temperature(&series, &liquid),
        "aftershocks": aftershocks(&series, &liquid),
        "lean": lean_study(&series, &liquid),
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
    let me = &out["mechanics"];
    let md = format!(
        "{md}\n**Mechanics (square-root law, Y = 1):** median impact of buying ₹1 lakh {}, ₹10 lakh {}, ₹1 crore {} across {} liquid shares; Amihud illiquidity and the high-low spread estimate rank shares alike (Spearman {:.2}).\n",
        me["impact_median"]["1e5"]
            .as_f64()
            .map_or("–".into(), |x| format!("{:.3}%", x * 100.0)),
        me["impact_median"]["1e6"]
            .as_f64()
            .map_or("–".into(), |x| format!("{:.3}%", x * 100.0)),
        me["impact_median"]["1e7"]
            .as_f64()
            .map_or("–".into(), |x| format!("{:.2}%", x * 100.0)),
        me["shares"],
        me["amihud_vs_spread_spearman"].as_f64().unwrap_or(f64::NAN),
    );
    let te = &out["temperature"];
    let md = format!(
        "{md}\n**Statistical mechanics:** the market's temperature (each day's spread of returns across liquid shares) averages {} a day, and on a typical day {} of shares move with the market. Forecasting next month's market swing out of sample ({} months), adding temperature to the market's own last month changed the squared error by {} (Diebold-Mariano p {:.2}).\n",
        te["mean_dispersion"]
            .as_f64()
            .map_or("–".into(), |x| format!("{:.2}%", x * 100.0)),
        pct(te["mean_herding"].as_f64().unwrap_or(0.0)),
        te["forecasts"],
        te["mse_change"]
            .as_f64()
            .map_or("–".into(), |x| format!("{:+.0}%", x * 100.0)),
        te["dm_p"].as_f64().unwrap_or(f64::NAN),
    );
    let af = &out["aftershocks"];
    let md = format!(
        "{md}\n**Aftershocks:** after {} big falls in {} liquid shares, moves stay larger than usual for weeks. Fitted on the earlier falls and judged on the later ones, the excess decays like t^-{:.2} (Omori); the power law's error is {:.2} against {:.2} for exponential fading (GARCH's shape) on the log scale, {:.3} against {:.3} on the plain scale, so {}.\n",
        af["falls"],
        af["shares"],
        af["p"].as_f64().unwrap_or(f64::NAN),
        af["sse_power"].as_f64().unwrap_or(f64::NAN),
        af["sse_exp"].as_f64().unwrap_or(f64::NAN),
        af["sse_power_lin"].as_f64().unwrap_or(f64::NAN),
        af["sse_exp_lin"].as_f64().unwrap_or(f64::NAN),
        if af["power_wins"].as_bool().unwrap_or(false) {
            "the power law describes the calming better"
        } else if af["exp_wins"].as_bool().unwrap_or(false) {
            "exponential fading describes it better"
        } else {
            "neither shape wins on both scales"
        },
    );
    let le = &out["lean"];
    let line = |k: &str| {
        let x = &le["all"][k];
        format!(
            "{} rose more than costs within a month on {} of {} days (average {:+.2}% after costs)",
            k,
            pct(x["rose"].as_f64().unwrap_or(0.0)),
            x["days"],
            x["mean_net"].as_f64().unwrap_or(0.0) * 100.0
        )
    };
    let md = format!(
        "{md}\n**The lean (0.20):** across liquid shares, {}; {}; {}; {}.\n",
        line("buy_now"),
        line("wait"),
        line("avoid"),
        line("any_day"),
    );
    let rm = &out["random_matrices"];
    let md = format!(
        "{md}\n**Random matrices:** the {} most liquid shares over {} days: {} of {} correlation patterns are above the noise band (λ+ = {:.2}); the whole market moves together for {} of the variance. Lowest-risk portfolio held for a quarter after a year's estimate, {} windows: realised risk {} a year with raw correlations, {} with Ledoit-Wolf, {} with noise clipped.\n",
        rm["spectrum"]["n"],
        rm["spectrum"]["t"],
        rm["spectrum"]["n_signal"],
        rm["spectrum"]["n"],
        rm["spectrum"]["lambda_plus"].as_f64().unwrap_or(0.0),
        pct(rm["spectrum"]["market_share"].as_f64().unwrap_or(0.0)),
        rm["windows"],
        pct(rm["realised_vol"]["raw"].as_f64().unwrap_or(0.0)),
        pct(rm["realised_vol"]["ledoit_wolf"].as_f64().unwrap_or(0.0)),
        pct(rm["realised_vol"]["clipped"].as_f64().unwrap_or(0.0)),
    );
    std::fs::write(dir.join("results.md"), &md)?;
    println!("{md}");
    Ok(())
}

/// Shares in the random-matrix study: the most liquid with a return on every day of the window.
const RMT_N: usize = 200;
/// The spectrum's window: three years of days.
const RMT_SPECTRUM_DAYS: usize = 750;
/// Out of sample: a year to estimate, the next quarter to hold.
const RMT_FIT_DAYS: usize = 250;
const RMT_HOLD_DAYS: usize = 63;

/// Returns of the `RMT_N` most liquid shares with a return on every one of `days`, in the
/// same order (rows: shares).
fn panel(series: &HashMap<String, Vec<(NaiveDate, Row)>>, days: &[NaiveDate]) -> Vec<Vec<f64>> {
    let mut cands: Vec<(f64, Vec<f64>)> = series
        .values()
        .filter_map(|rows| {
            let by: HashMap<NaiveDate, &Row> = rows.iter().map(|(d, r)| (*d, r)).collect();
            let r: Option<Vec<f64>> = days
                .iter()
                .map(|d| {
                    by.get(d)
                        .map(|r| (r.close / r.prev_close).ln())
                        .filter(|x| x.is_finite() && x.abs() < std::f64::consts::LN_2)
                })
                .collect();
            let mut v: Vec<f64> = days
                .iter()
                .filter_map(|d| by.get(d).map(|r| r.value))
                .collect();
            v.sort_by(f64::total_cmp);
            // A share stuck at its price limit or suspended shows no move: a zero-variance row
            // would look riskless to a minimum-variance portfolio. At most 5% still days.
            r.filter(|r| r.iter().filter(|x| **x == 0.0).count() * 20 <= r.len())
                .map(|r| (v[v.len() / 2], r))
        })
        .collect();
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    cands.into_iter().take(RMT_N).map(|c| c.1).collect()
}

fn rmt_study(series: &HashMap<String, Vec<(NaiveDate, Row)>>) -> serde_json::Value {
    let mut all: Vec<NaiveDate> = series
        .values()
        .flat_map(|r| r.iter().map(|x| x.0))
        .collect();
    all.sort();
    all.dedup();
    // Trading days: those on which at least half the largest day's listings traded.
    let mut count: HashMap<NaiveDate, usize> = HashMap::new();
    for rows in series.values() {
        for (d, _) in rows {
            *count.entry(*d).or_default() += 1;
        }
    }
    let busiest = count.values().copied().max().unwrap_or(0);
    let days: Vec<NaiveDate> = all
        .into_iter()
        .filter(|d| count[d] * 2 >= busiest)
        .collect();
    let recent = &days[days.len().saturating_sub(RMT_SPECTRUM_DAYS)..];
    let x = panel(series, recent);
    let spectrum = rmt::spectrum(&rmt::correlation(&x), recent.len());
    // Rolling out of sample.
    let sd = |r: &[f64]| {
        let m = r.iter().sum::<f64>() / r.len() as f64;
        (r.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (r.len() - 1) as f64).sqrt()
    };
    let (mut raw, mut lw, mut clipped, mut windows) = (0.0, 0.0, 0.0, 0usize);
    let mut start = 0;
    while start + RMT_FIT_DAYS + RMT_HOLD_DAYS <= days.len() {
        let w = &days[start..start + RMT_FIT_DAYS + RMT_HOLD_DAYS];
        let x = panel(series, w);
        start += RMT_HOLD_DAYS;
        if x.len() < RMT_N {
            continue;
        }
        let fit: Vec<Vec<f64>> = x.iter().map(|r| r[..RMT_FIT_DAYS].to_vec()).collect();
        let hold: Vec<Vec<f64>> = x.iter().map(|r| r[RMT_FIT_DAYS..].to_vec()).collect();
        let sds: Vec<f64> = fit.iter().map(|r| sd(r)).collect();
        let corr = rmt::correlation(&fit);
        let realised = |cov: &[Vec<f64>]| -> Option<f64> {
            let wts = rmt::min_variance(cov)?;
            let port: Vec<f64> = (0..RMT_HOLD_DAYS)
                .map(|t| wts.iter().zip(&hold).map(|(w, r)| w * r[t]).sum())
                .collect();
            Some(sd(&port) * 250f64.sqrt())
        };
        let (Some(a), Some(b), Some(c)) = (
            realised(&rmt::covariance(&corr, &sds)),
            realised(&multi::ledoit_wolf(&fit).0),
            realised(&rmt::covariance(&rmt::clip(&corr, RMT_FIT_DAYS), &sds)),
        ) else {
            continue;
        };
        raw += a;
        lw += b;
        clipped += c;
        windows += 1;
    }
    let k = windows.max(1) as f64;
    serde_json::json!({
        "spectrum": {
            "n": spectrum.n,
            "t": spectrum.t,
            "n_signal": spectrum.n_signal,
            "lambda_plus": spectrum.lambda_plus,
            "market_share": spectrum.market_share,
            "top_eigenvalues": spectrum.eigenvalues.iter().take(10).collect::<Vec<_>>(),
            "ipr": spectrum.ipr,
        },
        "windows": windows,
        "realised_vol": {"raw": raw / k, "ledoit_wolf": lw / k, "clipped": clipped / k},
    })
}

/// Ranks 1..n (ties broken by order): for a Spearman correlation.
fn ranks(x: &[f64]) -> Vec<f64> {
    let mut idx: Vec<usize> = (0..x.len()).collect();
    idx.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut r = vec![0.0; x.len()];
    for (k, &i) in idx.iter().enumerate() {
        r[i] = k as f64;
    }
    r
}

fn mechanics(m: &[(f64, f64, f64, f64)]) -> serde_json::Value {
    let median = |mut v: Vec<f64>| -> f64 {
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
    };
    let at = |q: f64| {
        median(
            m.iter()
                .filter_map(|(sd, v, _, _)| impact::impact(q, *v, *sd))
                .collect(),
        )
    };
    let (a, c): (Vec<f64>, Vec<f64>) = m.iter().map(|x| (x.2, x.3)).unzip();
    let (ra, rc) = (ranks(&a), ranks(&c));
    let n = ra.len() as f64;
    let mean = (n - 1.0) / 2.0;
    let cov: f64 = ra
        .iter()
        .zip(&rc)
        .map(|(x, y)| (x - mean) * (y - mean))
        .sum();
    let var: f64 = ra.iter().map(|x| (x - mean).powi(2)).sum();
    serde_json::json!({
        "shares": m.len(),
        "impact_median": {"1e5": at(1e5), "1e6": at(1e6), "1e7": at(1e7)},
        "amihud_vs_spread_spearman": cov / var,
    })
}

/// Months ahead and behind in the temperature test, and the history before the first forecast.
const MONTH: usize = 21;
const WARMUP: usize = 500;

/// The market as a physical ensemble (#267): each day's equal-weighted market move across the
/// liquid shares, its cross-sectional spread ("temperature") and the share moving with it
/// ("herding"); then whether temperature helps forecast next month's market swing out of sample.
fn temperature(
    series: &HashMap<String, Vec<(NaiveDate, Row)>>,
    liquid: &[String],
) -> serde_json::Value {
    let mut by_day: std::collections::BTreeMap<NaiveDate, Vec<f64>> = Default::default();
    for s in liquid {
        for (d, r) in &series[s] {
            let x = (r.close / r.prev_close).ln();
            if x.is_finite() && x.abs() < std::f64::consts::LN_2 {
                by_day.entry(*d).or_default().push(x);
            }
        }
    }
    let mut m = Vec::new();
    let mut disp = Vec::new();
    let mut herd = Vec::new();
    for v in by_day.values().filter(|v| v.len() >= 100) {
        let n = v.len() as f64;
        let mean = v.iter().sum::<f64>() / n;
        let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
        m.push(mean);
        disp.push(sd);
        herd.push(v.iter().filter(|x| x.signum() == mean.signum()).count() as f64 / n);
    }
    let vol = |a: &[f64]| a.iter().map(|x| x * x).sum::<f64>().sqrt();
    // Non-overlapping months: features from the month behind, target the month ahead.
    let mut rows = Vec::new();
    let mut t = WARMUP;
    while t + MONTH <= m.len() {
        let past = vol(&m[t - MONTH..t]);
        let temp = disp[t - MONTH..t].iter().sum::<f64>() / MONTH as f64;
        rows.push((past, temp, vol(&m[t..t + MONTH])));
        t += MONTH;
    }
    let mut diff = Vec::new();
    let (mut sse_base, mut sse_model) = (0.0, 0.0);
    for k in 30..rows.len() {
        let fit = &rows[..k];
        let y: Vec<f64> = fit.iter().map(|r| r.2).collect();
        let base = gm_domain::analysis::numeric::ols(
            &fit.iter().map(|r| vec![1.0, r.0]).collect::<Vec<_>>(),
            &y,
        );
        let model = gm_domain::analysis::numeric::ols(
            &fit.iter().map(|r| vec![1.0, r.0, r.1]).collect::<Vec<_>>(),
            &y,
        );
        let (Some(b), Some(mo)) = (base, model) else {
            continue;
        };
        let (x0, x1, yy) = rows[k];
        let eb = yy - (b.coef[0] + b.coef[1] * x0);
        let em = yy - (mo.coef[0] + mo.coef[1] * x0 + mo.coef[2] * x1);
        sse_base += eb * eb;
        sse_model += em * em;
        diff.push(em * em - eb * eb);
    }
    let dm = gm_domain::analysis::validation::diebold_mariano(&diff);
    serde_json::json!({
        "days": m.len(),
        "mean_dispersion": disp.iter().sum::<f64>() / disp.len().max(1) as f64,
        "mean_herding": herd.iter().sum::<f64>() / herd.len().max(1) as f64,
        "forecasts": diff.len(),
        "mse_change": sse_model / sse_base - 1.0,
        "dm_stat": dm.statistic,
        "dm_p": dm.p_value,
    })
}

/// Aftershocks (#268): each liquid share's big falls, the excess size of moves on each of the
/// next days in units of the share's own average |move|, pooled; the earlier half of the falls
/// fits the Omori and exponential laws, the later half judges them.
fn aftershocks(
    series: &HashMap<String, Vec<(NaiveDate, Row)>>,
    liquid: &[String],
) -> serde_json::Value {
    use gm_domain::analysis::aftershock;
    let mut falls: Vec<(NaiveDate, Vec<f64>)> = Vec::new();
    for s in liquid {
        let rows = &series[s];
        let r: Vec<f64> = rows
            .iter()
            .map(|(_, x)| (x.close / x.prev_close).ln())
            .map(|x| {
                if x.is_finite() && x.abs() < std::f64::consts::LN_2 {
                    x
                } else {
                    0.0
                }
            })
            .collect();
        let base = r.iter().map(|x| x.abs()).sum::<f64>() / r.len().max(1) as f64;
        if base <= 0.0 {
            continue;
        }
        for i in aftershock::shocks(&r) {
            let e = aftershock::excess_profile(&r, &[i]);
            falls.push((rows[i].0, e.iter().map(|x| x / base).collect()));
        }
    }
    falls.sort_by_key(|f| f.0);
    let avg = |part: &[(NaiveDate, Vec<f64>)]| -> Vec<f64> {
        (0..aftershock::HORIZON)
            .map(|t| part.iter().map(|f| f.1[t]).sum::<f64>() / part.len().max(1) as f64)
            .collect()
    };
    let (early, late) = falls.split_at(falls.len() / 2);
    let d = aftershock::decay(&avg(early), &avg(late));
    serde_json::json!({
        "shares": liquid.len(),
        "falls": falls.len(),
        "split": late.first().map(|f| f.0.to_string()),
        "profile_early": avg(early),
        "profile_late": avg(late),
        "p": d.as_ref().map(|d| d.p),
        "lambda": d.as_ref().map(|d| d.lambda),
        "sse_power": d.as_ref().map(|d| d.sse_power),
        "sse_exp": d.as_ref().map(|d| d.sse_exp),
        "sse_power_lin": d.as_ref().map(|d| d.sse_power_lin),
        "sse_exp_lin": d.as_ref().map(|d| d.sse_exp_lin),
        "power_wins": d.as_ref().map(|d| d.power_wins()),
        "exp_wins": d.as_ref().map(|d| d.exp_wins()),
    })
}

/// The lean (0.20) on every past day of every liquid share: how often the next month rose more
/// than the round-trip cost after Buy now, Wait and Avoid days, against any day; overall, before
/// 2021 and from 2021.
/// Per (lean, period): days, months that rose, sum of net months, trades in profit, sum of
/// trade results.
type Tally = (usize, usize, f64, usize, f64);

/// Holding a month from day t, after costs (days before the stop rule has an average).
fn net_of(closes: &[f64], t: usize) -> f64 {
    use gm_domain::analysis::{lean, signals::ROUND_TRIP_COST};
    closes[t + lean::HORIZON] / closes[t] - 1.0 - ROUND_TRIP_COST
}

fn lean_study(
    series: &HashMap<String, Vec<(NaiveDate, Row)>>,
    liquid: &[String],
) -> serde_json::Value {
    use gm_domain::analysis::{lean, signals::ROUND_TRIP_COST};
    let split = NaiveDate::from_ymd_opt(2021, 1, 1).expect("date");
    let mut acc: HashMap<(&str, &str), Tally> = HashMap::new();
    for s in liquid {
        let rows = &series[s];
        let mut p = 1.0;
        let closes: Vec<f64> = rows
            .iter()
            .map(|(_, x)| {
                let r = (x.close / x.prev_close).ln();
                if r.is_finite() && r.abs() < std::f64::consts::LN_2 {
                    p *= r.exp();
                }
                p
            })
            .collect();
        let acts = lean::history(&closes);
        let trades = lean::replay(&closes);
        for t in 0..closes.len().saturating_sub(lean::HORIZON) {
            let Some(a) = acts[t] else { continue };
            // The trade the app offers: the stop, else out after a month.
            let trade = trades[t].map_or(net_of(&closes, t), |x| x.0);
            let net = closes[t + lean::HORIZON] / closes[t] - 1.0 - ROUND_TRIP_COST;
            let key = match a {
                lean::Action::BuyNow => "buy_now",
                lean::Action::Wait => "wait",
                lean::Action::Avoid => "avoid",
            };
            let period = if rows[t].0 < split {
                "before_2021"
            } else {
                "from_2021"
            };
            for k in [key, "any_day"] {
                for per in [period, "all"] {
                    let e = acc.entry((k, per)).or_default();
                    e.0 += 1;
                    e.1 += usize::from(net > 0.0);
                    e.2 += net;
                    e.3 += usize::from(trade > 0.0);
                    e.4 += trade;
                }
            }
        }
    }
    let mut out = serde_json::Map::new();
    for per in ["all", "before_2021", "from_2021"] {
        let mut m = serde_json::Map::new();
        for k in ["buy_now", "wait", "avoid", "any_day"] {
            let (d, r, sum, won, traded) = acc.get(&(k, per)).copied().unwrap_or_default();
            m.insert(
                k.into(),
                serde_json::json!({
                    "days": d,
                    "rose": r as f64 / d.max(1) as f64,
                    "mean_net": sum / d.max(1) as f64,
                    "trade_profit": won as f64 / d.max(1) as f64,
                    "trade_mean": traded / d.max(1) as f64,
                }),
            );
        }
        out.insert(per.into(), m.into());
    }
    out.into()
}
