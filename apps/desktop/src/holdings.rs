//! "Your own holdings": paste symbols and quantities, get the portfolio's risk and who carries it
//! (`POST /api/v1/portfolio/analyze`). Nothing is stored, on this computer or the server.
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div,
};
use serde_json::Value;

use crate::{api, fmt, tokens};

pub struct HoldingsView {
    input: Entity<InputState>,
    result: Option<Result<Value, String>>,
    busy: bool,
    _task: Option<Task<()>>,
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

impl HoldingsView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("RELIANCE.NS 10, HDFCBANK.NS 20, GOLDBEES.NS 100")
        });
        Self {
            input,
            result: None,
            busy: false,
            _task: None,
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let (muted, danger, border) = (t.muted_foreground, t.danger, t.border);
        let head = v_flex()
            .gap_1()
            .child(div().font_weight(FontWeight::BOLD).child("Your own holdings"))
            .child(div().text_sm().text_color(muted).child(
                "Paste symbols and quantities to see the risk of what you hold and which holding carries it. Nothing you paste is stored, here or on the server.",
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
                            .child(div().flex_1().min_w_0().child("Holding"))
                            .child(col(tokens::COL_MONEY, "Value".into()))
                            .child(col(tokens::COL_NUM, "Of the money".into()))
                            .child(col(tokens::COL_NUM_L, "Of the risk".into()))
                            .child(col(tokens::COL_NUM_L, "Own swing a year".into())),
                    )
                    .children(rows.iter().map(|c| {
                        let f = |k: &str| c[k].as_f64().unwrap_or(0.0);
                        h_flex()
                            .gap_3()
                            .py_1()
                            .border_b_1()
                            .border_color(border)
                            .child(div().flex_1().min_w_0().child(c["symbol"].as_str().unwrap_or("").to_string()))
                            .child(col(tokens::COL_MONEY, fmt::money(f("value"), "INR")))
                            .child(col(tokens::COL_NUM, format!("{:.0}%", f("weight") * 100.0)))
                            .child(col(tokens::COL_NUM_L, format!("{:.0}%", f("risk_share") * 100.0)))
                            .child(col(tokens::COL_NUM_L, format!("{:.0}%", f("vol_annual") * 100.0)))
                    }))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "\"Of the risk\" is how much of the total swing each holding causes, allowing for how they move together (the shares add up to 100%). A holding whose share of the risk is well above its share of the money is where the swing comes from. {}",
                        v["note"].as_str().unwrap_or("")
                    )))
            }
        };
        v_flex().mt_4().gap_2().child(head).child(body)
    }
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
