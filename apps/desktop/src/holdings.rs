//! Holdings: paste what you own (symbols and quantities) and get its risk, who carries it, what
//! to do with each, how it moves together and how to hedge the market part
//! (`POST /api/v1/portfolio/analyze`). Nothing is stored, on this computer or the server.
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, prelude::FluentBuilder as _,
};
use serde_json::Value;

use crate::{api, fmt, tokens};

pub struct HoldingsView {
    input: Entity<InputState>,
    result: Option<Result<Value, String>>,
    /// Each holding's lean and when to sell, from `/summary` as on every other screen.
    leans: std::collections::HashMap<String, api::LeanAnswer>,
    /// Each holding's last price, to check it against its stop ("Sell now", 0.24).
    prices: std::collections::HashMap<String, (f64, String, Vec<f64>)>,
    busy: bool,
    _task: Option<Task<()>>,
    _leans: Vec<Task<()>>,
}

/// "RELIANCE.NS 10, TCS.NS 5" or one per line → [(symbol, quantity)].
pub fn parse(text: &str) -> Result<Vec<(String, f64)>, String> {
    let out: Vec<(String, f64)> = text
        .split([',', ';', '\n'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut it = p.split_whitespace();
            let (Some(s), Some(q), None) = (it.next(), it.next(), it.next()) else {
                return Err(format!(
                    "\"{p}\": write a symbol and a quantity, like RELIANCE.NS 10"
                ));
            };
            let q: f64 = q
                .replace(',', "")
                .parse()
                .map_err(|_| format!("\"{p}\": the quantity isn't a number"))?;
            Ok((s.to_ascii_uppercase(), q))
        })
        .collect::<Result<_, _>>()?;
    if out.is_empty() {
        return Err("Paste at least one holding, like RELIANCE.NS 10".into());
    }
    Ok(out)
}

/// The answer in plain words, from the API's reply.
pub fn summary(v: &Value) -> Vec<String> {
    let p = &v["portfolio"];
    let money = |x: f64| fmt::money(x, "INR");
    let pct = |x: f64| format!("{:.1}%", x * 100.0);
    let value = p["value"].as_f64().unwrap_or(0.0);
    let mut out = vec![format!(
        "Worth {} today, over {} shared trading days.",
        money(value),
        fmt::count(p["n_common_days"].as_u64().unwrap_or(0) as usize)
    )];
    out.push(format!(
        "Together it swings about {} a year.",
        pct(p["vol_annual"].as_f64().unwrap_or(0.0))
    ));
    if let Some(v95) = p["risk"]["var_es"].as_array().and_then(|a| {
        a.iter()
            .find(|x| x["method"] == "historical" && x["confidence"] == 0.95)
    }) {
        let var = v95["var"].as_f64().unwrap_or(0.0);
        let es = v95["es"].as_f64().unwrap_or(0.0);
        out.push(format!(
            "On the worst 5% of days in its history it lost more than {} ({}); on those days it lost {} on average.",
            pct(var),
            money(var * value),
            pct(es)
        ));
    }
    if let Some(dd) = p["risk"]["max_drawdown"]["max"].as_f64() {
        out.push(format!(
            "Its worst fall from a peak was {} ({}).",
            pct(dd),
            money(dd * value)
        ));
    }
    if let Some(f) = p["first_factor_share"].as_f64() {
        out.push(format!(
            "{} of how these holdings move is one common factor: {}.",
            pct(f),
            if f > 0.7 {
                "mostly one bet, so they fall together"
            } else if f > 0.5 {
                "they tend to move together"
            } else {
                "fairly spread"
            }
        ));
    }
    out
}

/// The hedge in plain words (#251): how much it moves with NIFTY, what cancels that, and what
/// is left.
pub fn hedge_lines(v: &Value) -> Vec<String> {
    let h = &v["hedge"];
    let (Some(beta), Some(r2), Some(notional)) = (
        h["beta"].as_f64(),
        h["r_squared"].as_f64(),
        h["notional"].as_f64(),
    ) else {
        return Vec::new();
    };
    let own = h["own_vol_annual"].as_f64().unwrap_or(0.0);
    vec![
        format!(
            "It moves about {beta:.2} times as much as NIFTY 50: when NIFTY falls 1%, these holdings tend to fall {beta:.2}%."
        ),
        format!(
            "To cancel that market part, sell NIFTY futures worth about {} (or buy NIFTY put options of that size). That removes about {:.0}% of the day-to-day swing; what is left, about {:.0}% a year, is your holdings' own risk.",
            fmt::money(notional, "INR"),
            r2 * 100.0,
            own * 100.0
        ),
        "Futures come in fixed lot sizes (NSE's contract specifications list them), so use the nearest whole number of lots. A hedge also gives up the market's gains while it is on, and it costs margin and charges. We never place orders.".to_string(),
    ]
}

impl HoldingsView {
    fn result_count(&self) -> usize {
        match &self.result {
            Some(Ok(v)) => v["holdings"].as_array().map_or(0, Vec::len),
            _ => 0,
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Screenshots fill and run it: GM_DESKTOP_HOLDINGS="RELIANCE.NS 10, TCS.NS 5".
        let preset = std::env::var("GM_DESKTOP_HOLDINGS").ok();
        let input = cx.new(|cx| {
            let s = InputState::new(window, cx)
                .placeholder("RELIANCE.NS 10, HDFCBANK.NS 20, GOLDBEES.NS 100");
            match &preset {
                Some(p) => s.default_value(p.clone()),
                None => s,
            }
        });
        let task = preset.map(|_| {
            cx.spawn(async move |this, cx| {
                this.update(cx, |v, cx| v.run(cx)).ok();
            })
        });
        Self {
            input,
            result: None,
            leans: Default::default(),
            prices: Default::default(),
            busy: false,
            _task: task,
            _leans: Vec::new(),
        }
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let holdings = match parse(&text) {
            Ok(h) => h,
            Err(e) => {
                self.result = Some(Err(e));
                return cx.notify();
            }
        };
        let body = serde_json::json!({
            "holdings": holdings
                .iter()
                .map(|(s, q)| serde_json::json!({ "symbol": s, "quantity": q }))
                .collect::<Vec<_>>()
        });
        self.busy = true;
        self._task = Some(cx.spawn(async move |this, cx| {
            let result = api::post("/api/v1/portfolio/analyze", &body).await;
            this.update(cx, |v, cx| {
                let symbols: Vec<String> = result
                    .as_ref()
                    .ok()
                    .and_then(|r| r["holdings"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|h| h["symbol"].as_str().map(String::from))
                    .collect();
                v._leans = symbols
                    .into_iter()
                    .filter(|s| !v.leans.contains_key(s))
                    .map(|s| {
                        cx.spawn(async move |this, cx| {
                            if let Ok(sum) = api::summary(&s).await
                                && let Some(l) = sum.lean
                            {
                                this.update(cx, |v, cx| {
                                    if let Some(p) = sum.price {
                                        v.prices.insert(
                                            s.clone(),
                                            (p, sum.currency.clone(), sum.spark.clone()),
                                        );
                                    }
                                    v.leans.insert(s, l);
                                    cx.notify();
                                })
                                .ok();
                            }
                        })
                    })
                    .collect();
                v.result = Some(result);
                v.busy = false;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

impl Render for HoldingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Screenshots: drawn in full once the answer and every holding's lean are in.
        if self.result.is_some() && self.leans.len() >= self.result_count() {
            crate::ready(window, cx, "holdings");
        }
        let t = cx.theme();
        let (muted, danger, border) = (t.muted_foreground, t.danger, t.border);
        let head = v_flex()
            .gap_1()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("Holdings"))
            .child(div().text_sm().text_color(muted).child(
                "Paste what you own, symbols and quantities, from any exchange. You get its risk, which holding carries it, what to do with each, how they move together and how to hedge the market part. Nothing you paste is stored, here or on the server.",
            ))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w(tokens::INPUT_SEARCH).child(Input::new(&self.input)))
                    .child(
                        Button::new("holdings-run")
                            .label(if self.busy { "Working…" } else { "Work out the risk" })
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| this.run(cx))),
                    ),
            );
        let body = match &self.result {
            None => v_flex(),
            Some(Err(e)) => v_flex().child(
                div()
                    .text_color(danger)
                    .child(SharedString::from(e.clone())),
            ),
            Some(Ok(v)) => {
                let rows = v["portfolio"]["contributions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                let col = |w, s: String| div().w(w).flex_none().child(s);
                v_flex()
                    .gap_1()
                    .children(summary(v).into_iter().map(|l| div().child(l)))
                    .child(
                        h_flex()
                            .mt_2()
                            .gap_3()
                            .text_sm()
                            .text_color(muted)
                            .child(div().w(tokens::COL_LABEL).flex_none().child("Holding"))
                            .child(col(tokens::COL_MONEY, "Value".into()))
                            .child(col(tokens::COL_NUM, "Of the money".into()))
                            .child(col(tokens::COL_NUM, "Of the risk".into()))
                            .child(col(tokens::COL_NUM_L, "Own swing a year".into()))
                            ,
                    )
                    .children(rows.iter().map(|c| {
                        let f = |k: &str| c[k].as_f64().unwrap_or(0.0);
                        let symbol = c["symbol"].as_str().unwrap_or("");
                        let price = self.prices.get(symbol);
                        let todo = self.leans.get(symbol).map_or_else(
                            || "…".into(),
                            |l| {
                                let recent = price.map_or(&[][..], |p| &p.2[p.2.len().saturating_sub(gm_domain::analysis::lean::TRAIL_DAYS)..]);
                                what_to_do(l, price.map(|p| p.0), price.map_or("INR", |p| p.1.as_str()), recent)
                            },
                        );
                        // What to do goes on its own line: the columns fill a narrow pane.
                        v_flex().py_1().border_b_1().border_color(border).child(h_flex()
                            .gap_3()
                            .child(div().w(tokens::COL_LABEL).flex_none().truncate().child(c["symbol"].as_str().unwrap_or("").to_string()))
                            .child(col(tokens::COL_MONEY, fmt::money(f("value"), "INR")))
                            .child(col(tokens::COL_NUM, format!("{:.0}%", f("weight") * 100.0)))
                            .child(col(tokens::COL_NUM, format!("{:.0}%", f("risk_share") * 100.0)))
                            .child(col(tokens::COL_NUM_L, format!("{:.0}%", f("vol_annual") * 100.0)))
                        )
                        .child(div().text_sm().text_color(muted).child(format!("What to do: {todo}")))
                    }))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "\"Of the risk\" is how much of the total swing each holding causes, allowing for how they move together (the shares add up to 100%). A holding whose share of the risk is well above its share of the money is where the swing comes from. \"What to do\" is each one's lean today with when to sell (not a proven edge). {}",
                        v["note"].as_str().unwrap_or("")
                    )))
                    .children(own_line(v, cx))
                    .children(together(v, cx))
                    .children({
                        let lines = hedge_lines(v);
                        (!lines.is_empty()).then(|| {
                            v_flex()
                                .mt_3()
                                .gap_1()
                                .child(div().font_weight(FontWeight::BOLD).child("Hedge the market part"))
                                .children(lines.into_iter().map(|l| div().text_sm().child(l)))
                                .child(div().text_xs().text_color(muted).child(
                                    "How this is worked out: the futures amount is the slope of your holdings' daily returns on NIFTY's (their beta) times their value, the hedge that leaves the least swing; the share it removes is how much of the swing NIFTY explains (Ederington 1979).",
                                ))
                        })
                    })
            }
        };
        v_flex().mt_4().gap_2().child(head).child(body)
    }
}

/// A holding's lean with when to sell, short: "Buy now · Sell by 6 Jan or below 1,317.35"; or
/// "Sell now" when it is 10% under this month's high (0.26; Holdings has no live move for the
/// urgent rule).
fn what_to_do(l: &api::LeanAnswer, price: Option<f64>, currency: &str, recent: &[f64]) -> String {
    let held = crate::ui::Held {
        price,
        change: 0.0,
        usual: 0.0,
        avg200: l.flip_level,
        recent,
        currency,
        // A rupee price is an NSE or BSE listing (funds included: Holdings doesn't say).
        nse: currency == "INR",
    };
    if let Some((_, now)) = crate::ui::sell_now_line(&held) {
        return now;
    }
    let label = crate::ui::lean_label(l.action, l.proven);
    match &l.exit {
        Some(e) => format!("{label} · {}", crate::ui::exit_short(l.action, e)),
        None => label.to_string(),
    }
}

/// The holdings as one line from ₹100, its own index over the shared days.
fn own_line(v: &Value, cx: &App) -> Option<gpui_kit::Div> {
    let index: Vec<f64> = v["portfolio"]["index"]
        .as_array()?
        .iter()
        .filter_map(|p| p[1].as_f64())
        .collect();
    let (first, last) = (*index.first()?, *index.last()?);
    Some(
        v_flex()
            .mt_3()
            .gap_1()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .child("Your holdings as one line"),
            )
            .child(div().text_sm().child(format!(
                "₹100 held in today's proportions since {} would be ₹{:.0} now.",
                v["portfolio"]["first_date"].as_str().unwrap_or(""),
                100.0 * last / first
            )))
            .child(crate::ui::sparkline(&index, true, cx)),
    )
}

/// How alike each pair's daily moves were: 1 together, 0 unrelated, −1 opposite.
fn together(v: &Value, cx: &App) -> Option<gpui_kit::Div> {
    let muted = cx.theme().muted_foreground;
    let corr = v["portfolio"]["correlation"].as_array()?;
    let names: Vec<String> = v["portfolio"]["contributions"]
        .as_array()?
        .iter()
        .map(|c| c["symbol"].as_str().unwrap_or("").to_string())
        .collect();
    if names.len() < 2 || corr.len() != names.len() {
        return None;
    }
    // Cells share the width, so ten holdings still fit a narrow pane.
    let cell = |s: String| div().flex_1().min_w_0().truncate().text_right().child(s);
    Some(
        v_flex()
            .mt_3()
            .gap_0p5()
            .child(div().font_weight(FontWeight::BOLD).child("Do they move together?"))
            .child(div().text_sm().text_color(muted).child(
                "How alike each pair's daily moves were: 1 = together, 0 = unrelated, −1 = opposite. Holdings near 1 fall together, so owning both spreads little risk.",
            ))
            .child(
                h_flex()
                    .text_xs()
                    .text_color(muted)
                    .child(div().w(tokens::COL_LABEL).flex_none())
                    .children(names.iter().map(|n| cell(n.clone()))),
            )
            .children(corr.iter().zip(&names).map(|(row, name)| {
                h_flex()
                    .text_sm()
                    .child(div().w(tokens::COL_LABEL).flex_none().truncate().child(name.clone()))
                    .children(row.as_array().into_iter().flatten().map(|x| {
                        let r = x.as_f64().unwrap_or(0.0);
                        cell(format!("{r:.2}")).when(r.abs() < 0.3, |d| d.text_color(muted))
                    }))
            })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_holdings_are_read_or_refused_with_a_reason() {
        assert_eq!(
            parse("reliance.ns 10, TCS.NS 5\nAAPL 2.5").unwrap(),
            vec![
                ("RELIANCE.NS".into(), 10.0),
                ("TCS.NS".into(), 5.0),
                ("AAPL".into(), 2.5)
            ]
        );
        assert!(
            parse("RELIANCE.NS")
                .unwrap_err()
                .contains("a symbol and a quantity")
        );
        assert!(
            parse("RELIANCE.NS ten")
                .unwrap_err()
                .contains("isn't a number")
        );
        assert!(parse("  ").unwrap_err().contains("at least one"));
    }

    #[test]
    fn the_hedge_says_how_much_to_sell_and_what_it_removes() {
        let v = serde_json::json!({"hedge": {"beta": 1.2, "r_squared": 0.64, "notional": 120000.0, "own_vol_annual": 0.11}});
        let all = hedge_lines(&v).join(" ");
        assert!(all.contains("1.20 times as much as NIFTY 50"), "{all}");
        assert!(
            all.contains("sell NIFTY futures worth about ₹1,20,000"),
            "{all}"
        );
        assert!(
            all.contains("removes about 64%") && all.contains("about 11% a year"),
            "{all}"
        );
        assert!(hedge_lines(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn the_answer_reads_in_plain_words() {
        let v = serde_json::json!({
            "portfolio": {
                "value": 100000.0, "n_common_days": 1192, "vol_annual": 0.19,
                "first_factor_share": 0.58,
                "risk": { "var_es": [{ "method": "historical", "confidence": 0.95, "var": 0.0188, "es": 0.027 }],
                          "max_drawdown": { "max": 0.25 } }
            }
        });
        let all = summary(&v).join(" ");
        assert!(all.contains("swings about 19.0% a year"), "{all}");
        assert!(
            all.contains("worst 5% of days in its history it lost more than 1.9%"),
            "{all}"
        );
        assert!(all.contains("worst fall from a peak was 25.0%"), "{all}");
        assert!(
            all.contains("58.0% of how these holdings move is one common factor"),
            "{all}"
        );
    }
}
