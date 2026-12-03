//! Is production really doing the maths? (#227) `cargo run --release -p gm-api --bin audit_live`
//! with `GM_ACCESS_TOKEN` set (and `BASE_URL` for another server).
//!
//! For each instrument it takes production's own 10-year bars, recomputes the whole analysis on
//! this computer with `gm-domain` (same seed, no benchmark), and compares every number in
//! production's report with the local one. It also asks production twice with the same seed:
//! the answers must be identical. The maths itself is checked against independent
//! implementations (scipy, statsmodels, arch) by the `reference.json` tests; this binary checks
//! that what production serves is that maths, run on the data it says it used.
use chrono::NaiveDate;
use gm_domain::analysis::{AnalysisInput, DEFAULT_HORIZONS, DEFAULT_PATHS, analyze};
use serde_json::Value;

/// An Indian stock, the Indian index, gold, the rupee and a crypto: every kind the app serves.
const SYMBOLS: [&str; 5] = ["RELIANCE.NS", "^NSEI", "GC=F", "USDINR=X", "BTC-USD"];
const SEED: u64 = 42;
/// Same code, same inputs: numbers must agree to rounding (JSON keeps every f64 exactly, so
/// any real difference is far bigger than this).
const TOLERANCE: f64 = 1e-9;
const PRODUCTION: &str = "https://gm-api-production-911a7e90.up.railway.app";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base = std::env::var("BASE_URL").unwrap_or_else(|_| PRODUCTION.into());
    let token = std::env::var("GM_ACCESS_TOKEN").unwrap_or_default();
    let http = reqwest::Client::new();
    let get = |path: String| {
        let req = http.get(format!("{base}{path}"));
        let req = if token.is_empty() {
            req
        } else {
            req.bearer_auth(&token)
        };
        async move {
            let resp = req.send().await?;
            let status = resp.status();
            let body: Value = resp.json().await?;
            anyhow::ensure!(status.is_success(), "{status}: {body}");
            anyhow::Ok(body)
        }
    };
    println!("Checking {base} against this computer (seed {SEED}, 10 years, no benchmark)\n");
    let mut all_ok = true;
    for symbol in SYMBOLS {
        let enc = symbol.replace('^', "%5E").replace('=', "%3D");
        let bars = get(format!("/api/v1/bars?symbol={enc}&range=10y")).await?;
        let path = format!("/api/v1/analyze?symbol={enc}&benchmark=none&seed={SEED}");
        let first = get(path.clone()).await?;
        let second = get(path).await?;
        let prices = closes(&bars["chart"]["bars"]);
        let local = analyze(&AnalysisInput {
            symbol,
            prices: &prices,
            benchmark: None,
            horizons: &DEFAULT_HORIZONS,
            n_paths: DEFAULT_PATHS,
            seed: SEED,
            long_run_drift_from: None,
        })
        .map_err(|e| anyhow::anyhow!("{symbol}: {e:?}"))?;
        let local = serde_json::to_value(&local)?;
        let served = &first["report"];
        let mut diffs = Vec::new();
        let compared = compare(served, &local, "report", &mut diffs);
        let repeatable = first["report"] == second["report"];
        let ok = diffs.is_empty() && repeatable && served["last_date"] == local["last_date"];
        all_ok &= ok;
        println!(
            "{} {symbol}: {} days to {}, {compared} numbers compared, {} differ; same answer twice: {}",
            if ok { "OK  " } else { "FAIL" },
            prices.len(),
            served["last_date"].as_str().unwrap_or("?"),
            diffs.len(),
            if repeatable { "yes" } else { "no" },
        );
        println!("     {}", headline(served));
        for d in diffs.iter().take(5) {
            println!("     differs: {d}");
        }
    }
    println!(
        "\n{}",
        if all_ok {
            "Production serves the same maths, on the data it says it used."
        } else {
            "Some numbers differ: production may run another commit, or its data moved between calls (run again)."
        }
    );
    if !all_ok {
        std::process::exit(1);
    }
    Ok(())
}

/// The adjusted closes `/bars` served, oldest first, as `/analyze` uses them.
fn closes(bars: &Value) -> Vec<(NaiveDate, f64)> {
    bars.as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let date = NaiveDate::parse_from_str(b["date"].as_str()?, "%Y-%m-%d").ok()?;
            let price = b["adj_close"].as_f64().or_else(|| b["close"].as_f64())?;
            Some((date, price))
        })
        .collect()
}

/// Walks both reports and counts the numbers compared; each difference is noted with its path.
fn compare(served: &Value, local: &Value, path: &str, diffs: &mut Vec<String>) -> usize {
    match (served, local) {
        (Value::Number(a), Value::Number(b)) => {
            let (a, b) = (
                a.as_f64().unwrap_or(f64::NAN),
                b.as_f64().unwrap_or(f64::NAN),
            );
            if (a - b).abs() > TOLERANCE * a.abs().max(b.abs()).max(1.0) {
                diffs.push(format!("{path}: production {a}, here {b}"));
            }
            1
        }
        (Value::Object(a), Value::Object(b)) => {
            let mut n = 0;
            for (k, va) in a {
                match b.get(k) {
                    Some(vb) => n += compare(va, vb, &format!("{path}.{k}"), diffs),
                    None => diffs.push(format!("{path}.{k}: only in production")),
                }
            }
            n
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
            .iter()
            .zip(b)
            .enumerate()
            .map(|(i, (x, y))| compare(x, y, &format!("{path}[{i}]"), diffs))
            .sum(),
        (a, b) if a == b => 0,
        _ => {
            diffs.push(format!("{path}: differs in shape"));
            0
        }
    }
}

/// A few numbers in words, so the run also says what production is telling people.
fn headline(r: &Value) -> String {
    let pct = |v: &Value| {
        v.as_f64()
            .map_or("?".into(), |x| format!("{:.1}%", x * 100.0))
    };
    format!(
        "swings about {} a year (today's estimate {}); lead model: {}",
        pct(&r["volatility"]["ewma_annual"]),
        pct(&r["volatility"]["garch"]["current_vol_annual"]),
        r["lead_model"].as_str().unwrap_or("?"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_is_compared_and_differences_say_where() {
        let a = serde_json::json!({"x": 1.0, "y": [1.0, 2.0], "s": "same"});
        let b = serde_json::json!({"x": 1.0, "y": [1.0, 2.5], "s": "same"});
        let mut diffs = Vec::new();
        assert_eq!(compare(&a, &b, "r", &mut diffs), 3);
        assert_eq!(diffs, vec!["r.y[1]: production 2, here 2.5"]);
        diffs.clear();
        assert_eq!(compare(&a, &a, "r", &mut diffs), 3);
        assert!(diffs.is_empty());
    }
}
