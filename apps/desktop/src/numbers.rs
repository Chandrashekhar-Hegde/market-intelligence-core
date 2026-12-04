//! Every number behind an instrument's answer, in plain groups: bad days, how much it moves,
//! shape and predictability, market exposure, whether any model earns its place, and the
//! trading rules tested on it. Read from the /analyze answer as it comes.
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{App, FontWeight, ParentElement as _, Styled as _, div};
use serde_json::Value;

use crate::{fmt, tokens};

fn pct(v: &Value) -> String {
    v.as_f64()
        .map_or("—".into(), |x| format!("{:.1}%", x * 100.0))
}

fn num(v: &Value, digits: usize) -> String {
    v.as_f64().map_or("—".into(), |x| format!("{x:.digits$}"))
}

fn p_value(v: &Value) -> String {
    match v.as_f64() {
        Some(p) if p < 0.001 => "below 0.001".into(),
        Some(p) => format!("{p:.3}"),
        None => "—".into(),
    }
}

/// One group: a heading, a line on how to read it, and label–value rows.
pub struct Group {
    pub title: String,
    pub how: String,
    pub rows: Vec<(String, String)>,
}

fn group(title: &str, how: &str, rows: Vec<(String, String)>) -> Group {
    Group {
        title: title.into(),
        how: how.into(),
        rows,
    }
}

fn draw(g: Group, cx: &App) -> gpui_kit::Div {
    let (title, how, rows) = (g.title, g.how, g.rows);
    let muted = cx.theme().muted_foreground;
    v_flex()
        .mt_4()
        .gap_1()
        .child(div().font_weight(FontWeight::BOLD).child(title))
        .child(div().text_sm().text_color(muted).child(how))
        .children(rows.into_iter().map(|(label, value)| {
            h_flex()
                .gap_3()
                .items_start()
                .text_sm()
                .child(
                    div()
                        .w(tokens::COL_NAME)
                        .flex_none()
                        .text_color(muted)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        }))
}

pub fn view(a: &Value, cx: &App) -> gpui_kit::Div {
    v_flex().children(
        groups(a, crate::settings::get(cx).max_loss)
            .into_iter()
            .map(|g| draw(g, cx)),
    )
}

/// Every group of numbers in an /analyze answer; `max_loss` is the bad-day limit from Settings.
pub fn groups(a: &Value, max_loss: f64) -> Vec<Group> {
    let r = &a["report"];
    let mut out = Vec::new();

    // Bad days.
    let risk = &r["risk"];
    let mut rows: Vec<(String, String)> = risk["var_es"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let method = match x["method"].as_str() {
                Some("historical") => "from history",
                Some("student_t") => "fat-tailed curve",
                Some("garch_t") => "today's volatility (GARCH-t)",
                _ => "model",
            };
            let level = (1.0 - x["confidence"].as_f64().unwrap_or(0.95)) * 100.0;
            (
                format!("1 day in {:.0}, {method}", 100.0 / level),
                format!(
                    "a loss beyond {} (VaR); those days average {} (expected shortfall)",
                    pct(&x["var"]),
                    pct(&x["es"])
                ),
            )
        })
        .collect();
    let dd = &risk["max_drawdown"];
    rows.push((
        "Worst fall".into(),
        format!(
            "{} from {} to {}{}; now {} below its high",
            pct(&dd["max"]),
            dd["peak_date"].as_str().unwrap_or("?"),
            dd["trough_date"].as_str().unwrap_or("?"),
            dd["recovery_date"]
                .as_str()
                .map_or(", not yet recovered".into(), |d| format!(
                    ", recovered by {d}"
                )),
            pct(&dd["current"])
        ),
    ));
    // How much to put in: the most whose average loss on the worst 1 day in 20 stays within the
    // loss limit set in Settings.
    let es95 = risk["var_es"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|x| x["method"] == "historical" && x["confidence"].as_f64() == Some(0.95))
        .and_then(|x| x["es"].as_f64())
        .filter(|es| *es > 0.0);
    if let Some(es) = es95 {
        let limit = max_loss;
        rows.push((
            "How much to put in".into(),
            format!(
                "at most {} keeps the average of the worst 1 day in 20 within your {} limit (Settings)",
                fmt::money(limit / es, "INR"),
                fmt::money(limit, "INR")
            ),
        ));
    }
    rows.push((
        "Return per unit of risk".into(),
        format!(
            "Sharpe {} ± {} a year; Sortino {}",
            num(&risk["sharpe"], 2),
            num(&risk["sharpe_se"], 2),
            num(&risk["sortino"], 2)
        ),
    ));
    out.push(group(
        "Bad days and falls",
        "The size of a bad day measured three ways, and the deepest fall from a high.",
        rows,
    ));

    // How much it moves.
    let v = &r["volatility"];
    let g = &v["garch"];
    let mut rows = vec![
        (
            "Swing a year".into(),
            format!(
                "{} over the history; {} recently (EWMA, λ {})",
                pct(&r["distribution"]["vol_annual"]),
                pct(&v["ewma_annual"]),
                num(&v["ewma_lambda"], 2)
            ),
        ),
        (
            "Average growth".into(),
            format!(
                "{} a year ± {} (so where the centre sits is uncertain)",
                pct(&r["distribution"]["mean_annual"]),
                pct(&r["distribution"]["mean_annual_se"])
            ),
        ),
    ];
    if g.is_object() {
        rows.push((
            "Storms and calm (GARCH-t)".into(),
            format!(
                "now {}, long run {}; a storm halves in {} trading days; tails ν = {}",
                pct(&g["current_vol_annual"]),
                pct(&g["long_run_vol_annual"]),
                num(&g["half_life_days"], 0),
                num(&g["nu"], 1)
            ),
        ));
    }
    out.push(group(
        "How much it moves",
        "Volatility now and in the long run; markets have calm and stormy spells.",
        rows,
    ));

    // Shape and predictability.
    let d = &r["distribution"];
    let pr = &r["predictability"];
    let yes_no = |v: &Value| {
        if v.as_bool() == Some(true) {
            "yes"
        } else {
            "no"
        }
    };
    let mut rows = vec![
        (
            "Best and worst day".into(),
            format!("{} and {}", pct(&d["best_day"]), pct(&d["worst_day"])),
        ),
        (
            "Fat tails".into(),
            format!(
                "excess kurtosis {} (0 for a bell curve); tail index {}; bell-shaped? {} (Jarque–Bera p {})",
                num(&d["excess_kurtosis"], 1),
                num(&d["hill_tail_index"], 1),
                if d["jarque_bera"]["reject_5pct"].as_bool() == Some(true) {
                    "no"
                } else {
                    "can't tell"
                },
                p_value(&d["jarque_bera"]["p_value"])
            ),
        ),
        (
            "Does yesterday predict today?".into(),
            format!(
                "returns: {} (Ljung–Box p {}); size of moves: {} (p {})",
                yes_no(&pr["ljung_box_returns"]["reject_5pct"]),
                p_value(&pr["ljung_box_returns"]["p_value"]),
                yes_no(&pr["ljung_box_squared"]["reject_5pct"]),
                p_value(&pr["ljung_box_squared"]["p_value"])
            ),
        ),
        (
            "Does the price wander freely?".into(),
            format!(
                "{} (ADF statistic {})",
                if pr["adf"]["reject_unit_root_5pct"].as_bool() == Some(true) {
                    "no, it pulls back to a level"
                } else {
                    "yes, like a random walk"
                },
                num(&pr["adf"]["statistic"], 2)
            ),
        ),
    ];
    for vr in pr["variance_ratios"].as_array().into_iter().flatten() {
        rows.push((
            format!("{}-day variance ratio", vr["q"]),
            format!(
                "{} (1 for a random walk; p {})",
                num(&vr["ratio"], 2),
                p_value(&vr["test"]["p_value"])
            ),
        ));
    }
    out.push(group(
        "Shape and predictability",
        "Whether returns are bell-shaped (they rarely are) and whether the past predicts the next day.",
        rows,
    ));

    // Brownian motion and diffusion (0.19).
    let df = &r["diffusion"];
    if df.is_object() {
        let b = &df["brownian"];
        let yes = |v: &serde_json::Value| {
            if v.as_bool() == Some(true) {
                "yes"
            } else {
                "no"
            }
        };
        let h = |v: &serde_json::Value| v.as_f64().map_or("–".to_string(), |x| format!("{x:.2}"));
        let mut rows = vec![
            (
                "A random walk's three tests".into(),
                format!(
                    "steps independent day to day: {}; bell-shaped: {}; steady in size: {}",
                    yes(&b["independent"]),
                    yes(&b["bell_shaped"]),
                    yes(&b["steady"])
                ),
            ),
            (
                "Diffusion exponent of the moves (DFA)".into(),
                format!(
                    "{} (0.5 for a random walk; above means trends persist, below that they reverse)",
                    h(&df["h_returns"])
                ),
            ),
            (
                "Diffusion exponent of their size (DFA)".into(),
                format!(
                    "{} (above 0.5: calm and stormy spells last)",
                    h(&df["h_size"])
                ),
            ),
        ];
        for c in df["sqrt_t"].as_array().into_iter().flatten() {
            rows.push((
                format!("1-day range × √{} days", c["horizon"]),
                format!(
                    "held {} of {} past stretches (a random walk: 90%)",
                    c["held"]
                        .as_f64()
                        .map_or("–".into(), |x| format!("{:.0}%", x * 100.0)),
                    c["n"]
                ),
            ));
        }
        out.push(group(
            "Random walk or not",
            "Brownian motion's three assumptions and how the spread grows with time, each from a test on this instrument's own history.",
            rows,
        ));
    }

    // Statistical mechanics: order and surprise (0.19).
    let sm = &r["statmech"];
    if sm.is_object() {
        out.push(group(
            "Order and surprise",
            "From statistical mechanics: how random the order of moves is, and how far the spread of moves is from a bell curve's (the most random spread for its size).",
            vec![
                (
                    "Order of moves (permutation entropy)".into(),
                    format!(
                        "{} (1 means up and down days come in no pattern at all)",
                        sm["perm_entropy"].as_f64().map_or("–".into(), |x| format!("{x:.3}"))
                    ),
                ),
                (
                    "Structure beyond its swing size (negentropy)".into(),
                    format!(
                        "{} (0 for a bell curve; more means more quiet days and more extreme ones)",
                        sm["negentropy"].as_f64().map_or("–".into(), |x| format!("{x:.2}"))
                    ),
                ),
            ],
        ));
    }

    // Fat tails: power law and extreme value theory (0.19).
    let tl = &r["tails"];
    if tl.is_object() {
        // A log loss as the share of the money: 1 − e^(−x).
        let loss = |v: &serde_json::Value| {
            v.as_f64().map_or("–".to_string(), |x| {
                format!("{:.1}%", (1.0 - (-x).exp()) * 100.0)
            })
        };
        let pl = &tl["power_law"];
        let mut rows = vec![
            (
                "A 1-in-100-day loss".into(),
                format!(
                    "{} in a day; on such days the average is {}",
                    loss(&tl["var_99"]),
                    loss(&tl["es_99"])
                ),
            ),
            (
                "A 1-in-1,000-day loss".into(),
                format!(
                    "{} in a day (about once in four years)",
                    loss(&tl["var_999"])
                ),
            ),
        ];
        if pl.is_object() {
            rows.push((
                "How fast big losses thin out".into(),
                format!(
                    "the chance of a loss beyond x falls like x^−{} above a {} fall (a power law; shares are usually near 3, a bell curve far faster)",
                    pl["zeta"].as_f64().map_or("–".into(), |z| format!("{z:.1}")),
                    loss(&pl["xmin"])
                ),
            ));
        }
        out.push(group(
            "How wild the extremes are",
            "The worst days, from extreme value theory and the power law of the losses' tail, on this instrument's own history.",
            rows,
        ));
    }

    // Market exposure.
    let b = &r["benchmark"];
    if b.is_object() {
        let name = a["benchmark"]["name"].as_str().unwrap_or("the market");
        out.push(group(
            "Market exposure",
            &format!("How it moves with its home index, {name}."),
            vec![
                (
                    "Beta".into(),
                    format!(
                        "{} ± {}: moves about {}% when {name} moves 1%",
                        num(&b["beta"], 2),
                        num(&b["beta_se"], 2),
                        num(&b["beta"], 1)
                    ),
                ),
                (
                    "Moves together".into(),
                    format!(
                        "correlation {}; the market explains {} of its swings",
                        num(&b["correlation"], 2),
                        pct(&b["r_squared"])
                    ),
                ),
                (
                    "Its own part".into(),
                    format!(
                        "alpha {} ± {} a year; swing of its own {}",
                        pct(&b["alpha_annual"]),
                        pct(&b["alpha_annual_se"]),
                        pct(&b["idiosyncratic_vol_annual"])
                    ),
                ),
            ],
        ));
    }

    // Does any model earn its place?
    let val = &r["validation"];
    if val.is_object() {
        let mut rows: Vec<(String, String)> = val["models"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| {
                (
                    m["model"].as_str().unwrap_or("?").replace('_', " "),
                    format!(
                        "{} 90% range held {} of the time.",
                        m["verdict"].as_str().unwrap_or(""),
                        pct(&m["coverage_90"])
                    ),
                )
            })
            .collect();
        for c in val["chance_of_gain"].as_array().into_iter().flatten() {
            rows.push((
                format!("Up or down, {} day(s)", c["horizon_days"]),
                format!(
                    "right {} of {} times; skill against a coin {}",
                    pct(&c["direction_right"]),
                    c["n"],
                    num(&c["skill_vs_coin"], 3)
                ),
            ));
        }
        out.push(group(
            "Does any model earn its place?",
            &format!(
                "Each model forecast {} past days using only what it knew then, scored against replaying history.",
                val["n_forecasts"]
            ),
            rows,
        ));
    }

    // Trading rules.
    let sig = &a["signals"];
    if let Some(list) = sig["signals"].as_array() {
        let rows = list
            .iter()
            .map(|s| {
                let proven = s["tests"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|t| t["earns_place"].as_bool() == Some(true));
                (
                    s["name"].as_str().unwrap_or("?").to_string(),
                    format!(
                        "{} {} {}",
                        s["today"].as_str().unwrap_or(""),
                        match proven {
                            Some(t) =>
                                format!("✓ Has worked here over {} day(s).", t["horizon_days"]),
                            None => "Not proven here.".into(),
                        },
                        s["flip_level"]
                            .as_f64()
                            .map_or(String::new(), |l| format!("Changes at {}.", fmt::price(l)))
                    ),
                )
            })
            .collect();
        out.push(group(
            "Trading rules tested on it",
            &format!(
                "{} tests on {} days, after {} round-trip costs; a rule may call Buy or Sell only if it proved itself here.",
                sig["n_tests"],
                sig["n_days"],
                pct(&sig["round_trip_cost"])
            ),
            rows,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    /// A trimmed /analyze answer, values from RELIANCE.NS on 29 Nov 2026.
    fn sample() -> serde_json::Value {
        serde_json::json!({
            "benchmark": {"name": "NIFTY 50"},
            "report": {
                "risk": {
                    "var_es": [{"confidence": 0.95, "method": "historical", "var": 0.0231, "es": 0.0351}],
                    "max_drawdown": {"max": 0.4509, "peak_date": "2019-12-19", "trough_date": "2020-03-23", "recovery_date": "2020-06-15", "current": 0.1277},
                    "sharpe": 0.69, "sharpe_se": 0.32, "sortino": 1.04
                },
                "volatility": {"ewma_annual": 0.311, "ewma_lambda": 0.94, "garch": {"current_vol_annual": 0.283, "long_run_vol_annual": 0.258, "half_life_days": 20.7, "nu": 5.03}},
                "distribution": {"vol_annual": 0.269, "mean_annual": 0.186, "mean_annual_se": 0.085, "best_day": 0.137, "worst_day": -0.141, "excess_kurtosis": 9.35, "hill_tail_index": 2.81, "jarque_bera": {"reject_5pct": true, "p_value": 0.0}},
                "predictability": {"ljung_box_returns": {"reject_5pct": true, "p_value": 0.015}, "ljung_box_squared": {"reject_5pct": true, "p_value": 2e-230}, "adf": {"reject_unit_root_5pct": false, "statistic": -2.52}, "variance_ratios": [{"q": 2, "ratio": 0.987, "test": {"p_value": 0.726}}]},
                "benchmark": {"beta": 1.096, "beta_se": 0.025, "correlation": 0.657, "r_squared": 0.431, "alpha_annual": 0.060, "alpha_annual_se": 0.064, "idiosyncratic_vol_annual": 0.203},
                "validation": {"n_forecasts": 1971, "models": [{"model": "garch_t", "verdict": "No significant difference from historical simulation out of sample.", "coverage_90": 0.89}], "chance_of_gain": [{"horizon_days": 1, "direction_right": 0.512, "n": 1971, "skill_vs_coin": -0.0008}]}
            },
            "signals": {"n_tests": 42, "n_days": 2472, "round_trip_cost": 0.0025, "signals": [
                {"name": "Long-term trend", "today": "The price is above its 200-day average.", "flip_level": 1319.65, "tests": [{"earns_place": false, "horizon_days": 1}]}
            ]}
        })
    }

    #[test]
    fn every_group_reads_from_a_real_shaped_answer() {
        let g = super::groups(&sample(), 500.0);
        let titles: Vec<&str> = g.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Bad days and falls",
                "How much it moves",
                "Shape and predictability",
                "Market exposure",
                "Does any model earn its place?",
                "Trading rules tested on it",
            ]
        );
        let find = |label: &str| {
            g.iter()
                .flat_map(|g| &g.rows)
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| panic!("no row {label}"))
        };
        assert!(find("1 day in 20, from history").contains("2.3%"));
        // ₹500 / 3.51% = ₹14,245.
        assert!(
            find("How much to put in").contains("₹14,245"),
            "{}",
            find("How much to put in")
        );
        assert!(find("Worst fall").contains("45.1%"));
        assert!(find("Beta").contains("1.10 ± 0.03"));
        assert!(find("Long-term trend").contains("Not proven here"));
        assert!(find("Long-term trend").contains("1,319.65"));
    }

    #[test]
    fn small_p_values_read_as_words() {
        assert_eq!(super::p_value(&serde_json::json!(2e-230)), "below 0.001");
        assert_eq!(super::p_value(&serde_json::json!(0.0151)), "0.015");
        assert_eq!(super::pct(&serde_json::json!(0.2306)), "23.1%");
    }
}
