//! Do the records the app quotes still hold on fresh NSE data? (0.33) Run after `five_star`
//! (which tops up `target/five_star/days`) and `lean_study`:
//! `cargo run --release -p gm-api --bin claims`.
//!
//! It reads `target/lean_study/results.json`, compares each re-run figure with the number the
//! app shows (`lean::BUY_NOW_EDGE`, `lean::AVOID_EDGE`), writes `target/claims/report.md` (and
//! appends it to `$GITHUB_STEP_SUMMARY` when that is set), and exits 1 when a quoted record no
//! longer holds or the app's number is out of date. The scheduled `validate` workflow runs it
//! every week, so a record that fades is caught by a red run instead of by a user.
use std::path::Path;

use chrono::NaiveDate;
use gm_domain::analysis::lean;
use serde_json::Value;

/// Below this |t| over months a record is no longer evidence (two standard errors).
const T_MIN: f64 = 2.0;
/// How far, in share of a month, the re-run may sit from the quoted number before the app's
/// number counts as out of date: a quarter of a percentage point.
const DRIFT: f64 = 0.0025;
/// The newest NSE file must be at most this many calendar days old (a long weekend and a
/// holiday fit; a feed that stopped does not).
const MAX_AGE_DAYS: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Same sign, still significant, number within `DRIFT`.
    Holds,
    /// Still significant, but the app's number is out of date.
    Stale,
    /// The sign flipped or |t| fell under `T_MIN`.
    Broken,
}

#[derive(Debug, Clone)]
struct Check {
    name: &'static str,
    quoted: (f64, f64),
    now: (f64, f64),
    halves: [(f64, f64); 2],
    recent: (f64, f64, usize),
    verdict: Verdict,
}

fn verdict(quoted: (f64, f64), now: (f64, f64)) -> Verdict {
    let same_sign = quoted.0.signum() == now.0.signum();
    if !same_sign || now.1.abs() < T_MIN || now.1.signum() != quoted.1.signum() {
        Verdict::Broken
    } else if (now.0 - quoted.0).abs() > DRIFT {
        Verdict::Stale
    } else {
        Verdict::Holds
    }
}

fn row<'a>(results: &'a Value, group: &str) -> Option<&'a Value> {
    results["rows"]
        .as_array()?
        .iter()
        .find(|r| r["group"].as_str() == Some(group))
}

fn check(results: &Value, name: &'static str, group: &str, quoted: (f64, f64)) -> Option<Check> {
    let r = row(results, group)?;
    let f = |k: &str| r[k].as_f64().unwrap_or(f64::NAN);
    let now = (f("over_average_month"), f("t"));
    Some(Check {
        name,
        quoted,
        now,
        halves: [
            (f("over_average_2016_20"), f("t_2016_20")),
            (f("over_average_2021_26"), f("t_2021_26")),
        ],
        recent: (
            f("over_average_recent"),
            f("t_recent"),
            r["recent_months"].as_u64().unwrap_or(0) as usize,
        ),
        verdict: verdict(quoted, now),
    })
}

/// The data's last session, and whether it is fresh enough on `today`.
fn fresh(results: &Value, today: NaiveDate) -> (Option<NaiveDate>, bool) {
    let last = results["last"]
        .as_str()
        .and_then(|d| d.parse::<NaiveDate>().ok());
    let ok = last.is_some_and(|d| (today - d).num_days() <= MAX_AGE_DAYS);
    (last, ok)
}

fn report(checks: &[Check], last: Option<NaiveDate>, fresh: bool) -> String {
    let p = |x: f64| format!("{:+.2}%", x * 100.0);
    let mut md = format!(
        "## Do the app's NSE records still hold?\n\nData up to {} ({}).\n\n| Record | App says | Re-run | 2016–20 | 2021–26 | Last {} months | Verdict |\n|---|---|---|---|---|---|---|\n",
        last.map_or("unknown".into(), |d| d.to_string()),
        if fresh {
            "fresh"
        } else {
            "STALE: the NSE files stopped updating"
        },
        checks.first().map_or(0, |c| c.recent.2),
    );
    for c in checks {
        md += &format!(
            "| {} | {} a month (t {:.1}) | {} (t {:.1}) | {} (t {:.1}) | {} (t {:.1}) | {} (t {:.1}) | {} |\n",
            c.name,
            p(c.quoted.0),
            c.quoted.1,
            p(c.now.0),
            c.now.1,
            p(c.halves[0].0),
            c.halves[0].1,
            p(c.halves[1].0),
            c.halves[1].1,
            p(c.recent.0),
            c.recent.1,
            match c.verdict {
                Verdict::Holds => "holds",
                Verdict::Stale => "holds, but the app's number is out of date",
                Verdict::Broken => "NO LONGER HOLDS",
            }
        );
    }
    md += &format!(
        "\nRules: a record holds while its sign is unchanged and |t| ≥ {T_MIN}; the app's number is out of date when the re-run is more than {:.2} points away. The last-months column is shown, not judged: it is too short to decide on alone.\n",
        DRIFT * 100.0
    );
    md
}

fn main() -> anyhow::Result<()> {
    let path = Path::new("target/lean_study/results.json");
    let results: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let checks: Vec<Check> = [
        (
            "Buy now (rising and calm)",
            "Rising and calm: the lean's Buy now",
            lean::BUY_NOW_EDGE,
        ),
        (
            "Avoid (falling)",
            "Falling: the lean's Avoid",
            lean::AVOID_EDGE,
        ),
    ]
    .into_iter()
    .map(|(name, group, quoted)| {
        check(&results, name, group, quoted)
            .ok_or_else(|| anyhow::anyhow!("{group} is missing from {}", path.display()))
    })
    .collect::<anyhow::Result<_>>()?;
    let (last, fresh) = fresh(&results, chrono::Utc::now().date_naive());
    let md = report(&checks, last, fresh);
    println!("{md}");
    std::fs::create_dir_all("target/claims")?;
    std::fs::write("target/claims/report.md", &md)?;
    if let Ok(summary) = std::env::var("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)?;
        f.write_all(md.as_bytes())?;
    }
    let failed = !fresh || checks.iter().any(|c| c.verdict != Verdict::Holds);
    if failed {
        anyhow::bail!("a quoted record no longer holds, is out of date, or the data is stale");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verdicts() {
        let q = (0.0084, 2.9);
        assert_eq!(verdict(q, (0.0080, 2.7)), Verdict::Holds);
        assert_eq!(verdict(q, (0.0120, 3.5)), Verdict::Stale);
        assert_eq!(verdict(q, (0.0050, 1.9)), Verdict::Broken);
        assert_eq!(verdict(q, (-0.0010, -0.3)), Verdict::Broken);
        let avoid = (-0.0100, -5.6);
        assert_eq!(verdict(avoid, (-0.0095, -5.0)), Verdict::Holds);
        assert_eq!(verdict(avoid, (0.0010, 0.5)), Verdict::Broken);
    }

    #[test]
    fn reads_a_results_file_and_flags_old_data() {
        let r = json!({
            "last": "2026-12-12",
            "rows": [{
                "group": "Rising and calm: the lean's Buy now",
                "over_average_month": 0.0083, "t": 2.8,
                "over_average_2016_20": 0.0127, "t_2016_20": 2.9,
                "over_average_2021_26": 0.0048, "t_2021_26": 1.3,
                "over_average_recent": 0.002, "t_recent": 0.4, "recent_months": 36
            }]
        });
        let c = check(
            &r,
            "Buy now",
            "Rising and calm: the lean's Buy now",
            (0.0084, 2.9),
        )
        .expect("row");
        assert_eq!(c.verdict, Verdict::Holds);
        assert_eq!(c.recent.2, 36);
        let d = |s: &str| s.parse::<NaiveDate>().expect("date");
        assert!(fresh(&r, d("2026-12-15")).1);
        assert!(!fresh(&r, d("2027-01-15")).1);
        let md = report(&[c], Some(d("2026-12-12")), true);
        assert!(md.contains("| Buy now | +0.84% a month (t 2.9) | +0.83% (t 2.8)"));
        assert!(check(&r, "Avoid", "Falling: the lean's Avoid", (-0.01, -5.6)).is_none());
    }
}
