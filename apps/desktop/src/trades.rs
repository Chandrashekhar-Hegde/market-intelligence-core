//! My trades (0.39, #383, #384): the trades you took, tracked against your stop, the square-off
//! and your level's day loss limit. Stored on this computer (the browser's storage on the web),
//! never on the server. The app advises; it never places orders.
//!
//! What it says, and why each rule is there:
//! - **Sell** when the price reaches your stop: the stop exists to be followed. Moving it down
//!   is on the "don't" list (AGENTS, Do and don't).
//! - **Sell before 15:15** for an intraday trade: brokers square off NSE intraday positions then.
//! - **Stop for the day** once the day's result reaches your level's loss limit.
//! - **Hold** otherwise, with what is at risk. It never says "raise the stop": in CHART-TO-QUANT
//!   §26-G no trailing stop beat a fixed one.
//! - **Size** from the stop: the level's risk a trade ÷ (buy − stop + costs), capped by its
//!   leverage.
use gm_domain::analysis::replay::{self, Level as Limits};
use serde::{Deserialize, Serialize};

/// Safe, Medium or Aggressive (owner, 21 Dec 2026; docs/plans/phase-0.37.md §7).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Level {
    #[default]
    Safe,
    Medium,
    Aggressive,
}

impl Level {
    pub const ALL: [Level; 3] = [Level::Safe, Level::Medium, Level::Aggressive];

    pub fn label(self) -> &'static str {
        match self {
            Level::Safe => "Safe",
            Level::Medium => "Medium",
            Level::Aggressive => "Aggressive",
        }
    }

    /// The engine's limits for this level: one set of numbers for replays and for you.
    pub fn limits(self) -> Limits {
        match self {
            Level::Safe => replay::SAFE,
            Level::Medium => replay::MEDIUM,
            Level::Aggressive => replay::AGGRESSIVE,
        }
    }

    /// All open trades' risk together, as a share of the money (1%, 2%, 4%: four trades at the
    /// level's risk each).
    pub fn open_risk(self) -> f64 {
        4.0 * self.limits().risk_share
    }

    /// The level in one line of plain words.
    pub fn explain(self) -> String {
        let l = self.limits();
        format!(
            "Risk {} of your money a trade, stop for the day after losing {}, at most {} at risk across open trades, and up to {}× your money in one position.",
            pct(l.risk_share),
            pct(l.day_loss),
            pct(self.open_risk()),
            l.leverage
        )
    }
}

fn pct(x: f64) -> String {
    let p = x * 100.0;
    if (p - p.round()).abs() < 1e-9 {
        format!("{p:.0}%")
    } else {
        format!("{p}%")
    }
}

/// Money under this is learning money (SEBI, Aug 2026: accounts under ₹1 lakh made 70% of the
/// losses), so the screen suggests paper trades first (plan §5, tier 0).
pub const LEARNING_MONEY: f64 = 100_000.0;

/// One trade you took (or took on paper).
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Trade {
    pub symbol: String,
    pub quantity: f64,
    pub buy: f64,
    pub stop: f64,
    /// The Indian date it was bought, "2026-12-22".
    pub date: String,
    pub intraday: bool,
    pub paper: bool,
    /// Sold: the price and the Indian date.
    pub sold: Option<f64>,
    pub sold_date: String,
}

impl Trade {
    pub fn open(&self) -> bool {
        self.sold.is_none()
    }

    /// The result in rupees at `price` (or at the sale), after round-trip `cost` on the buy.
    pub fn result(&self, price: f64, cost: f64) -> f64 {
        let at = self.sold.unwrap_or(price);
        (at - self.buy) * self.quantity - self.buy * self.quantity * cost
    }

    /// The rupees lost if the stop is hit.
    pub fn at_risk(&self) -> f64 {
        ((self.buy - self.stop) * self.quantity).max(0.0)
    }
}

/// How many shares the level allows: its risk a trade ÷ (buy − stop + costs), capped by its
/// leverage. 0 when the stop isn't under the buy.
pub fn size(money: f64, level: Level, buy: f64, stop: f64, cost: f64) -> f64 {
    let l = level.limits();
    let per_share = buy - stop + buy * cost;
    if buy <= 0.0 || stop >= buy || per_share <= 0.0 {
        return 0.0;
    }
    (l.risk_share * money / per_share)
        .min(l.leverage * money / buy)
        .floor()
}

/// What to do now with an open trade.
#[derive(Clone, PartialEq, Debug)]
pub enum Advice {
    Sell(String),
    Hold(String),
}

/// 15:05 IST: ten minutes before brokers square off NSE intraday positions at 15:15.
pub const SELL_BY: u32 = 15 * 60 + 5;

/// The advice for `t` at `price`, with the Indian time of day in minutes (None when unknown).
pub fn advice(t: &Trade, price: f64, minute: Option<u32>) -> Advice {
    if price <= t.stop {
        return Advice::Sell(format!(
            "Sell: the price reached your stop of {}. Don't move the stop down.",
            crate::fmt::price(t.stop)
        ));
    }
    if t.intraday && minute.is_some_and(|m| m >= SELL_BY) {
        return Advice::Sell("Sell before the 15:15 square-off.".into());
    }
    Advice::Hold(format!(
        "Hold. The stop is {:.1}% below the price; {} is at risk.",
        (1.0 - t.stop / price) * 100.0,
        crate::fmt::money(((price - t.stop) * t.quantity).max(0.0), "INR")
    ))
}

/// Today's result in rupees: trades sold today, and open trades bought today at `price_of`.
pub fn day_result(
    trades: &[Trade],
    today: &str,
    price_of: impl Fn(&str) -> Option<f64>,
    cost: f64,
) -> f64 {
    trades
        .iter()
        .filter_map(|t| match t.sold {
            Some(_) if t.sold_date == today => Some(t.result(0.0, cost)),
            None if t.date == today => price_of(&t.symbol).map(|p| t.result(p, cost)),
            _ => None,
        })
        .sum()
}

/// True once the day's result has reached the level's loss limit.
pub fn stop_for_the_day(result: f64, money: f64, level: Level) -> bool {
    money > 0.0 && result <= -level.limits().day_loss * money
}

/// The rupees at risk across open trades, and whether it is over the level's limit.
pub fn open_risk(trades: &[Trade], money: f64, level: Level) -> (f64, bool) {
    let r: f64 = trades.iter().filter(|t| t.open()).map(Trade::at_risk).sum();
    (r, money > 0.0 && r > level.open_risk() * money)
}

/// The Indian date and minute of the day for a UTC time.
pub fn india(now: chrono::DateTime<chrono::Utc>) -> (String, u32) {
    use chrono::Timelike as _;
    let t = now + chrono::Duration::minutes(330);
    (t.format("%Y-%m-%d").to_string(), t.hour() * 60 + t.minute())
}

// ---------------------------------------------------------------------------------------------
// The screen.

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit::{
    AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div,
};

use crate::{api, fmt, settings, tokens};

/// Intraday costs for NSE shares (0.126% a round trip), as the engine charges them.
const COST: f64 = gm_domain::asset::EQUITY_INTRADAY.rate;

pub struct MyTradesView {
    symbol: Entity<InputState>,
    buy: Entity<InputState>,
    stop: Entity<InputState>,
    quantity: Entity<InputState>,
    intraday: bool,
    paper: bool,
    prices: std::collections::HashMap<String, f64>,
    error: Option<String>,
    _poll: Task<()>,
    _fetch: Option<Task<()>>,
}

impl MyTradesView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint))
        };
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let symbols: Vec<String> = match this.update(cx, |_, cx| {
                    let mut s: Vec<String> = settings::get(cx)
                        .trades
                        .iter()
                        .filter(|t| t.open())
                        .map(|t| t.symbol.clone())
                        .collect();
                    s.dedup();
                    s
                }) {
                    Ok(s) => s,
                    Err(_) => break,
                };
                for s in symbols {
                    if let Ok(q) = api::quote(&s).await
                        && this
                            .update(cx, |v, cx| {
                                v.prices.insert(s.clone(), q.last_price);
                                cx.notify();
                            })
                            .is_err()
                    {
                        return;
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
            }
        });
        Self {
            symbol: input("Symbol, like RELIANCE.NS", window, cx),
            buy: input("Bought at (₹)", window, cx),
            stop: input("Stop (₹)", window, cx),
            quantity: input("Shares (blank: the level's size)", window, cx),
            intraday: true,
            paper: true,
            prices: Default::default(),
            error: None,
            _poll: poll,
            _fetch: None,
        }
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let read =
            |e: &Entity<InputState>, cx: &Context<Self>| e.read(cx).value().trim().to_string();
        let num = |s: String| s.replace(',', "").parse::<f64>().ok();
        let symbol = read(&self.symbol, cx).to_ascii_uppercase();
        let (Some(buy), Some(stop)) = (num(read(&self.buy, cx)), num(read(&self.stop, cx))) else {
            self.error = Some("Write the price you bought at and your stop, in rupees.".into());
            return cx.notify();
        };
        let p = settings::get(cx);
        let quantity = num(read(&self.quantity, cx))
            .unwrap_or_else(|| size(p.money, p.level, buy, stop, COST));
        self.error = if symbol.is_empty() {
            Some("Write the symbol, like RELIANCE.NS.".into())
        } else if stop >= buy {
            Some("The stop must be under the price you bought at.".into())
        } else if quantity <= 0.0 {
            Some("At your level that stop allows no shares: move the stop, or set your money in Settings.".into())
        } else {
            None
        };
        if self.error.is_none() {
            let (date, _) = india(fmt::now());
            let t = Trade {
                symbol,
                quantity,
                buy,
                stop,
                date,
                intraday: self.intraday,
                paper: self.paper,
                ..Default::default()
            };
            let symbol = t.symbol.clone();
            settings::update(cx, |p| p.trades.push(t));
            // Its price now, not at the next minute's poll.
            self._fetch = Some(cx.spawn(async move |this, cx| {
                if let Ok(q) = api::quote(&symbol).await {
                    this.update(cx, |v, cx| {
                        v.prices.insert(symbol, q.last_price);
                        cx.notify();
                    })
                    .ok();
                }
            }));
        }
        cx.notify();
    }

    fn sell(&mut self, i: usize, cx: &mut Context<Self>) {
        let (date, _) = india(fmt::now());
        let price = settings::get(cx)
            .trades
            .get(i)
            .and_then(|t| self.prices.get(&t.symbol).copied());
        if let Some(price) = price {
            settings::update(cx, |p| {
                if let Some(t) = p.trades.get_mut(i) {
                    t.sold = Some(price);
                    t.sold_date = date;
                }
            });
        }
        cx.notify();
    }
}

impl Render for MyTradesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ready(window, cx, "trades");
        let t = cx.theme();
        let (muted, danger, success, border) = (t.muted_foreground, t.danger, t.success, t.border);
        let p = settings::get(cx).clone();
        let (today, minute) = india(fmt::now());
        let prices = self.prices.clone();
        let result = day_result(&p.trades, &today, |s| prices.get(s).copied(), COST);
        let limit = p.level.limits().day_loss * p.money;
        let (risk, over) = open_risk(&p.trades, p.money, p.level);
        let money = |x: f64| fmt::money(x, "INR");
        let mut head = v_flex()
            .gap_1()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("My trades"))
            .child(div().text_sm().text_color(muted).child(
                "The trades you took, checked against your stop, the 15:15 square-off and your level's limit for the day. Kept on this computer only. The app never places orders.",
            ))
            .child(div().text_sm().child(SharedString::from(format!(
                "{}, on {}: {}",
                p.level.label(),
                money(p.money),
                p.level.explain()
            ))))
            .child(div().text_sm().text_color(muted).child("Change the level and the money in Settings → Trading."));
        if p.money < LEARNING_MONEY {
            head = head.child(div().text_sm().child(
                "Under ₹1 lakh, trade on paper first: in SEBI's August 2026 study, accounts this size made 70% of the losses.",
            ));
        }
        let day = if stop_for_the_day(result, p.money, p.level) {
            div()
                .text_color(danger)
                .font_weight(FontWeight::BOLD)
                .child(SharedString::from(format!(
                    "Stop for the day: today's result is {}, past your limit of −{}.",
                    money(result),
                    money(limit)
                )))
        } else {
            div().child(SharedString::from(format!(
                "Today so far: {}. Your limit for the day: −{}.",
                money(result),
                money(limit)
            )))
        };
        let risk_line = div()
            .text_color(if over { danger } else { muted })
            .text_sm()
            .child(SharedString::from(format!(
                "At risk across open trades: {} of at most {}{}",
                money(risk),
                money(p.level.open_risk() * p.money),
                if over {
                    ". Over your level: take no new trade."
                } else {
                    "."
                }
            )));
        let toggle = |id: &'static str, on: bool, yes: &'static str, no: &'static str| {
            Button::new(id).label(if on { yes } else { no }).small()
        };
        let form = h_flex()
            .gap_2()
            .flex_wrap()
            .child(div().w(tokens::INPUT_L).child(Input::new(&self.symbol)))
            .child(div().w(tokens::INPUT_S).child(Input::new(&self.buy)))
            .child(div().w(tokens::INPUT_S).child(Input::new(&self.stop)))
            .child(div().w(tokens::INPUT_L).child(Input::new(&self.quantity)))
            .child(
                toggle("trade-intraday", self.intraday, "Intraday", "Swing").on_click(cx.listener(
                    |v, _, _, cx| {
                        v.intraday = !v.intraday;
                        cx.notify()
                    },
                )),
            )
            .child(
                toggle("trade-paper", self.paper, "On paper", "Real money").on_click(cx.listener(
                    |v, _, _, cx| {
                        v.paper = !v.paper;
                        cx.notify()
                    },
                )),
            )
            .child(
                Button::new("trade-add")
                    .label("Add the trade")
                    .primary()
                    .on_click(cx.listener(|v, _, _, cx| v.add(cx))),
            );
        let col = |w, s: String| div().w(w).flex_none().child(s);
        let header = h_flex()
            .gap_3()
            .text_sm()
            .text_color(muted)
            .child(col(tokens::COL_LABEL, "Trade".into()))
            .child(col(tokens::COL_NUM, "Shares".into()))
            .child(col(tokens::COL_NUM, "Bought".into()))
            .child(col(tokens::COL_NUM, "Stop".into()))
            .child(col(tokens::COL_NUM, "Now".into()))
            .child(col(tokens::COL_MONEY, "Result".into()))
            .child(div().child("What to do"));
        let rows = p
            .trades
            .iter()
            .enumerate()
            .filter(|(_, t)| t.open())
            .map(|(i, tr)| {
                let now = self.prices.get(&tr.symbol).copied();
                let (todo, sell) = match now.map(|x| advice(tr, x, Some(minute))) {
                    Some(Advice::Sell(s)) => (s, true),
                    Some(Advice::Hold(s)) => (s, false),
                    None => ("Waiting for the price…".into(), false),
                };
                h_flex()
                    .gap_3()
                    .py_1()
                    .border_b_1()
                    .border_color(border)
                    .child(col(
                        tokens::COL_LABEL,
                        format!("{}{}", tr.symbol, if tr.paper { " (paper)" } else { "" }),
                    ))
                    .child(col(tokens::COL_NUM, format!("{}", tr.quantity)))
                    .child(col(tokens::COL_NUM, fmt::price(tr.buy)))
                    .child(col(tokens::COL_NUM, fmt::price(tr.stop)))
                    .child(col(tokens::COL_NUM, now.map_or("…".into(), fmt::price)))
                    .child(
                        div()
                            .w(tokens::COL_MONEY)
                            .flex_none()
                            .text_color(match now.map(|x| tr.result(x, COST)) {
                                Some(r) if r < 0.0 => danger,
                                Some(_) => success,
                                None => muted,
                            })
                            .child(now.map_or("…".into(), |x| money(tr.result(x, COST)))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if sell { danger } else { muted })
                            .child(SharedString::from(todo)),
                    )
                    .child(
                        Button::new(("trade-sell", i))
                            .label("Sold at the price now")
                            .small()
                            .on_click(cx.listener(move |v, _, _, cx| v.sell(i, cx))),
                    )
            });
        let sold_today: Vec<String> = p
            .trades
            .iter()
            .filter(|t| t.sold.is_some() && t.sold_date == today)
            .map(|t| {
                format!(
                    "{} sold at {}: {}",
                    t.symbol,
                    fmt::price(t.sold.unwrap_or(0.0)),
                    money(t.result(0.0, COST))
                )
            })
            .collect();
        v_flex()
            .p_4()
            .gap_3()
            .child(head)
            .child(day)
            .child(risk_line)
            .child(form)
            .children(
                self.error
                    .clone()
                    .map(|e| div().text_color(danger).child(SharedString::from(e))),
            )
            .child(header)
            .children(rows)
            .children(sold_today.into_iter().map(|s| {
                div()
                    .text_sm()
                    .text_color(muted)
                    .child(SharedString::from(s))
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(buy: f64, stop: f64, qty: f64) -> Trade {
        Trade {
            symbol: "RELIANCE.NS".into(),
            quantity: qty,
            buy,
            stop,
            date: "2026-12-22".into(),
            intraday: true,
            ..Default::default()
        }
    }

    /// Safe on ₹1 lakh risks ₹250: a ₹10 stop plus ₹1.26 of costs allows 22 shares; a tiny stop
    /// is capped by the level's leverage.
    #[test]
    fn size_comes_from_the_stop_and_the_level() {
        assert_eq!(size(100_000.0, Level::Safe, 1000.0, 990.0, 0.00126), 22.0);
        assert_eq!(size(100_000.0, Level::Safe, 1000.0, 999.99, 0.0), 100.0);
        assert_eq!(
            size(100_000.0, Level::Aggressive, 1000.0, 999.99, 0.0),
            500.0
        );
        assert_eq!(size(100_000.0, Level::Medium, 1000.0, 1000.0, 0.0), 0.0);
    }

    #[test]
    fn the_stop_and_the_square_off_say_sell_and_nothing_says_raise_it() {
        let t = trade(1000.0, 980.0, 10.0);
        assert!(
            matches!(advice(&t, 979.0, Some(600)), Advice::Sell(s) if s.contains("Don't move the stop down"))
        );
        assert!(
            matches!(advice(&t, 1010.0, Some(SELL_BY)), Advice::Sell(s) if s.contains("15:15"))
        );
        let swing = Trade {
            intraday: false,
            ..t.clone()
        };
        let Advice::Hold(h) = advice(&swing, 1010.0, Some(SELL_BY)) else {
            panic!("a swing trade holds through the afternoon")
        };
        assert!(
            h.contains("3.0% below") && !h.to_lowercase().contains("raise"),
            "{h}"
        );
    }

    /// Today's sold and open trades count; yesterday's don't. Medium on ₹1 lakh stops at −₹1,500.
    #[test]
    fn the_day_loss_limit_counts_today_only() {
        let mut sold = trade(1000.0, 980.0, 50.0);
        sold.sold = Some(980.0);
        sold.sold_date = "2026-12-22".into();
        let open = trade(500.0, 490.0, 100.0);
        let old = Trade {
            date: "2026-12-21".into(),
            ..trade(100.0, 90.0, 10.0)
        };
        let r = day_result(&[sold, open, old], "2026-12-22", |_| Some(495.0), 0.0);
        assert_eq!(r, -1000.0 - 500.0);
        assert!(stop_for_the_day(r, 100_000.0, Level::Medium));
        assert!(!stop_for_the_day(r, 100_000.0, Level::Aggressive));
    }

    #[test]
    fn open_risk_adds_up_open_trades_against_the_level() {
        let a = trade(1000.0, 990.0, 100.0);
        let mut b = trade(1000.0, 990.0, 100.0);
        b.sold = Some(1000.0);
        let (r, over) = open_risk(&[a, b], 100_000.0, Level::Safe);
        assert_eq!(r, 1000.0);
        assert!(!over, "₹1,000 is Safe's 1% of ₹1 lakh");
        assert_eq!(Level::Aggressive.open_risk(), 0.04);
    }

    #[test]
    fn levels_say_their_limits_in_words_and_india_time_is_ist() {
        assert_eq!(
            Level::Safe.explain(),
            "Risk 0.25% of your money a trade, stop for the day after losing 0.75%, at most 1% at risk across open trades, and up to 1× your money in one position."
        );
        let t = chrono::DateTime::parse_from_rfc3339("2026-12-22T19:00:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(india(t), ("2026-12-23".to_string(), 30));
    }
}
