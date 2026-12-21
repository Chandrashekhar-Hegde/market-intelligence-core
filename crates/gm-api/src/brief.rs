//! The brief (`/api/v1/brief`): what to sell, buy and watch right now, and what is moving
//! markets, rebuilt every `EVERY` from the Today scan, today's leans with the latest news applied
//! (`news_move::nse_overlay`) and the news desk (owner, 6 Dec 2026: "not a morning brief ...
//! recent, immediate news ... if any stock has to be sold, bought, monitored").
//! Every list is written by rule from the facts, so it is never stale and every line is
//! traceable. A model may write a short lead on top, but only when the facts changed, at most
//! every `LEAD_EVERY`, and only if every number it uses is in the facts.

use std::time::Duration;

use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::AppState;

/// The brief is rebuilt this often around the clock (the lists are cheap: cached scans).
pub const EVERY: Duration = Duration::from_secs(120);
/// The model rewrites the lead at most this often: about 96 calls a day of the keys' 1,500.
pub const LEAD_EVERY: Duration = Duration::from_secs(15 * 60);
/// A day's fall is "going bad" beyond this many of its usual daily swings.
const BAD_DAY_SDS: f64 = 2.0;
/// "Jumpy": today's volatility this many times its usual level (the trim rule's own measure).
const JUMPY: f64 = 1.3;
/// Lines per section, so the brief stays a brief.
const MAX_LINES: usize = 6;
/// Market-moving stories listed.
const EVENTS: usize = 5;

pub type Cache = std::sync::Arc<std::sync::Mutex<Option<(std::time::SystemTime, Value)>>>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    pub bullets: Vec<String>,
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn name(v: &Value) -> String {
    v["name"]
        .as_str()
        .or(v["symbol"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// Today's news applied to the Today list's leans (they are scanned every 30 minutes; the news
/// overlay every minute). A proven call is left alone: it outranks the news.
pub fn apply_news(
    items: &mut [Value],
    news: &std::collections::HashMap<String, crate::news_move::NewsLean>,
) {
    for i in items.iter_mut() {
        let Some(bare) = i["symbol"].as_str().and_then(|s| s.strip_suffix(".NS")) else {
            continue;
        };
        let Some(n) = news.get(bare) else { continue };
        if i["lean"].is_object() && i["lean"]["proven"] != true {
            i["lean"]["action"] = serde_json::json!(n.action);
            i["lean"]["news_driven"] = serde_json::json!(true);
            i["lean"]["driver"] = serde_json::json!(n.driver);
        }
    }
}

/// One line for a share in a list: its name, why (the news first) and the story's link.
/// A price in its own currency: "₹2,444.10" for rupees, "130.14 USD" otherwise.
fn money(v: f64, currency: Option<&str>) -> String {
    match currency {
        None | Some("INR") | Some("") => rupees(v),
        Some(c) => format!("{v:.2} {c}"),
    }
}

/// "₹2,444.10", Indian digit grouping.
fn rupees(v: f64) -> String {
    let paise = (v.max(0.0) * 100.0).round() as u64;
    let digits = (paise / 100).to_string();
    let (head, tail) = digits.split_at(digits.len().saturating_sub(3));
    let mut groups: Vec<String> = head
        .as_bytes()
        .rchunks(2)
        .rev()
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect();
    groups.push(tail.to_string());
    groups.retain(|g| !g.is_empty());
    format!("₹{}.{:02}", groups.join(","), paise % 100)
}

fn entry(i: &Value, line: String) -> Value {
    let l = &i["lean"];
    // Each line stands on its own beside the name, so it starts like a sentence.
    let mut c = line.chars();
    let line: String = c
        .next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default();
    serde_json::json!({
        "name": name(i),
        "symbol": s(i, "symbol"),
        "line": line,
        "news": l["news_driven"] == true,
        "url": l["driver"]["url"],
    })
}

fn lean_line(i: &Value) -> String {
    let l = &i["lean"];
    match l["driver"]["words"].as_str() {
        Some(w) if l["news_driven"] == true => format!("today's news: {w}"),
        _ => s(l, "headline"),
    }
}

/// News-driven first, then the rest, at most `MAX_LINES`.
fn news_first(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by_key(|e| e["news"] != true);
    v.truncate(MAX_LINES);
    v
}

/// Facts for the brief, every number already written as it should be read.
pub fn facts(
    items: &[Value],
    desk: &Value,
    news: &std::collections::HashMap<String, crate::news_move::NewsLean>,
) -> Value {
    use gm_domain::analysis::lean::Action;
    let ok: Vec<&Value> = items.iter().filter(|i| i["error"].is_null()).collect();
    let action = |i: &Value| s(i, "action");
    let lean = |i: &Value| s(&i["lean"], "action");
    let ratio = |i: &Value| i["vol_ratio"].as_f64().unwrap_or(0.0);
    let proven = |i: &Value, stance: &str| {
        i["advice"]["basis"] == "proven" && i["advice"]["stance"] == stance
    };

    // Sell now, if you own it (0.26, `lean::sell_now`): a hard fall under the 200-day average
    // (urgent), or 10% under the month's high. Both lagged the average NSE share afterwards.
    let mut sell_now: Vec<(bool, Value)> = ok
        .iter()
        // Only where it was tested (principle 1, frozen 10 Dec 2026): NSE and BSE shares, not funds.
        .filter(|i| {
            let s = i["symbol"].as_str().unwrap_or("");
            // ETFs by type or by name (SILVERBEES carries no type on the Today list, 0.29).
            (s.ends_with(".NS") || s.ends_with(".BO"))
                && i["instrument_type"] != "ETF"
                && !gm_domain::analysis::screen::is_etf(s.split('.').next().unwrap_or(s), i["name"].as_str())
        })
        .filter_map(|i| {
            let price = i["last_price"].as_f64()?;
            let spark: Vec<f64> = i["spark"].as_array()?.iter().filter_map(Value::as_f64).collect();
            let recent = &spark[spark.len().saturating_sub(gm_domain::analysis::lean::TRAIL_DAYS)..];
            let why = gm_domain::analysis::lean::sell_now(
                price,
                i["change_pct"].as_f64().unwrap_or(0.0) / 100.0,
                i["vol_annual"].as_f64().unwrap_or(0.0)
                    / gm_domain::asset::sessions_a_year(i["symbol"].as_str().unwrap_or("")).sqrt(),
                i["lean"]["flip_level"].as_f64().unwrap_or(0.0),
                recent,
            )?;
            let line = match why {
                gm_domain::analysis::lean::SellNow::Urgent { change, usual } => format!(
                    "urgent: down {:.1}% today, {:.1} times a usual day, and under its 200-day average. Shares that did this lagged the average NSE share by 2.2% over the next month",
                    -change * 100.0,
                    -change / usual,
                ),
                gm_domain::analysis::lean::SellNow::BelowHigh { high, .. } => format!(
                    "10% or more under its highest close this month ({}). Shares like this lagged the average NSE share by 0.7% over the next month",
                    money(high, i["currency"].as_str())
                ),
            };
            Some((why.urgent(), entry(i, line)))
        })
        .collect();
    sell_now.sort_by_key(|x| !x.0);
    let sell_now: Vec<Value> = sell_now.into_iter().map(|x| x.1).take(MAX_LINES).collect();
    let now_names: Vec<String> = sell_now.iter().map(|e| s(e, "name")).collect();

    // Sell or trim, if you own it: a proven sell, a lean of Avoid, or the trim rule.
    let sell = news_first(
        ok.iter()
            .filter(|i| !now_names.contains(&name(i)))
            .filter_map(|i| {
                if proven(i, "sell") {
                    Some(entry(
                        i,
                        format!("tested sell call: {}", s(&i["advice"], "headline")),
                    ))
                } else if lean(i) == "avoid" {
                    Some(entry(i, lean_line(i)))
                } else if action(i) == "trim" && lean(i) != "buy_now" {
                    let own = &i["answers"][1];
                    let first = s(own, "why")
                        .split(". ")
                        .next()
                        .unwrap_or_default()
                        .trim_end_matches('.')
                        .to_lowercase();
                    Some(entry(
                        i,
                        format!("{}: {first}", s(own, "verdict").to_lowercase()),
                    ))
                } else {
                    None
                }
            })
            .collect(),
    );
    let buy = news_first(
        ok.iter()
            .filter_map(|i| {
                if proven(i, "buy") {
                    Some(entry(
                        i,
                        format!("tested buy call: {}", s(&i["advice"], "headline")),
                    ))
                } else {
                    // One list per share: a jumpy one leaning Buy now is bought smaller, not sold.
                    (lean(i) == "buy_now").then(|| {
                        let jumpy = if action(i) == "trim" {
                            format!(
                                "; it is swinging {:.1} times its usual amount, so buy less of it",
                                ratio(i)
                            )
                        } else {
                            String::new()
                        };
                        entry(i, format!("{}{jumpy}", lean_line(i).trim_end_matches('.')))
                    })
                }
            })
            .collect(),
    );
    let listed: Vec<String> = sell
        .iter()
        .chain(&buy)
        .chain(&sell_now)
        .map(|e| s(e, "name"))
        .collect();

    // Watch: news made it Wait, a bad day, or swinging more than usual.
    let mut watch: Vec<(f64, Value)> = Vec::new();
    for i in &ok {
        if listed.contains(&name(i)) {
            continue;
        }
        let change = i["change_pct"].as_f64().map(|c| c / 100.0);
        let daily = i["vol_annual"].as_f64().map(|v| {
            v / gm_domain::asset::sessions_a_year(i["symbol"].as_str().unwrap_or("")).sqrt()
        });
        let sds = change.zip(daily).map(|(c, d)| c / d.max(1e-9));
        if lean(i) == "wait" && i["lean"]["news_driven"] == true {
            watch.push((-100.0, entry(i, lean_line(i))));
        } else if let (Some(c), Some(z)) = (change, sds)
            && z <= -BAD_DAY_SDS
        {
            watch.push((
                z,
                entry(
                    i,
                    format!(
                        "fell {:.1}% today, {:.1} times its usual daily swing",
                        -c * 100.0,
                        -z
                    ),
                ),
            ));
        } else if ratio(i) >= JUMPY {
            watch.push((
                -ratio(i),
                entry(
                    i,
                    format!(
                        "is swinging {:.1} times its usual amount, so hold less of it",
                        ratio(i)
                    ),
                ),
            ));
        }
    }
    watch.sort_by(|a, b| a.0.total_cmp(&b.0));
    let watch: Vec<Value> = watch.into_iter().take(MAX_LINES).map(|(_, v)| v).collect();

    // What's moving now: the desk's stories that move a market, newest first, with links.
    let events: Vec<Value> = desk["stories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|st| st["impacts"].as_array().is_some_and(|a| !a.is_empty()))
        .take(EVENTS)
        .map(|st| {
            let moves: Vec<String> = st["impacts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    format!(
                        "{} {}",
                        s(m, "asset"),
                        if m["direction"].as_i64().unwrap_or(0) > 0 {
                            "up"
                        } else {
                            "down"
                        }
                    )
                })
                .collect();
            serde_json::json!({
                "title": s(st, "title"),
                "url": st["url"],
                "publisher": s(st, "publisher"),
                "seen_at": st["seen_at"],
                "moves": moves.join(", "),
            })
        })
        .collect();
    // Across every NSE share: how many today's news turned, and which.
    let mut turned: Vec<(&String, Action)> = news.iter().map(|(k, n)| (k, n.action)).collect();
    turned.sort_by(|a, b| a.0.cmp(b.0));
    let names =
        |a: Action| -> Vec<&String> { turned.iter().filter(|t| t.1 == a).map(|t| t.0).collect() };
    let (to_buy, to_avoid, to_wait) = (
        names(Action::BuyNow),
        names(Action::Avoid),
        names(Action::Wait),
    );

    let invest_in: Vec<Value> = ok
        .iter()
        .filter(|i| i["single_stock"] != true)
        // A futures contract expires (Gold Feb 27): nobody can buy it monthly for 3+ years.
        .filter(|i| !s(i, "symbol").ends_with("=F"))
        .filter_map(|i| {
            let long = &i["answers"][0];
            let verdict = s(long, "verdict");
            (verdict.starts_with("Buy")).then(|| serde_json::json!({ "name": name(i), "verdict": verdict, "why": s(long, "why") }))
        })
        .take(MAX_LINES)
        .collect();
    let index_instead = ok.iter().filter(|i| action(i) == "index_instead").count();
    let leans: Vec<String> = desk["leans"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|l| l["lean"].as_i64().unwrap_or(0) != 0)
        .map(|l| {
            format!(
                "{} {}",
                s(l, "label"),
                if l["lean"].as_i64().unwrap_or(0) > 0 {
                    "up"
                } else {
                    "down"
                }
            )
        })
        .collect();

    serde_json::json!({
        // The sell rules and their NSE record (bin/lean_study), so every number traces.
        "sell_rules": "Sell now: down 2 or more usual days in a session under the 200-day average (shares like this lagged the average NSE share by 2.2% over the next month), or 10% or more under this month's high (lagged by 0.7%).",
        "sell_now": sell_now,
        "sell": sell,
        "buy": buy,
        "watch": watch,
        "events": events,
        "news_turned": {
            "buy_now": to_buy.len(), "avoid": to_avoid.len(), "wait": to_wait.len(),
            "buy_now_examples": to_buy.iter().take(MAX_LINES).collect::<Vec<_>>(),
            "avoid_examples": to_avoid.iter().take(MAX_LINES).collect::<Vec<_>>(),
        },
        "invest_in": invest_in,
        "index_instead_count": index_instead,
        "short_term": gm_domain::analysis::plain::SHORT_TERM_EVIDENCE,
        "news_leans": leans,
        "news_reader": desk["reader"],
    })
}

/// The lists written from the facts by rule: always fresh, every line traceable.
pub fn template(f: &Value) -> Vec<Section> {
    let list = |k: &str| f[k].as_array().cloned().unwrap_or_default();
    let lines = |k: &str, none: &str| -> Vec<String> {
        let v: Vec<String> = list(k)
            .iter()
            .map(|d| format!("{}: {}", s(d, "name"), s(d, "line")))
            .collect();
        if v.is_empty() {
            vec![none.to_string()]
        } else {
            v
        }
    };
    let mut moving: Vec<String> = list("events")
        .iter()
        .map(|e| {
            format!(
                "{} ({}): {}",
                s(e, "title"),
                s(e, "publisher"),
                s(e, "moves")
            )
        })
        .collect();
    let t = &f["news_turned"];
    let (b, a) = (
        t["buy_now"].as_u64().unwrap_or(0),
        t["avoid"].as_u64().unwrap_or(0),
    );
    if b + a > 0 {
        moving.push(format!("Across NSE, today's news turned {b} shares to Buy now and {a} to Avoid (no track record yet)."));
    }
    if moving.is_empty() {
        moving.push("No story is moving a market right now.".into());
    }
    let mut invest: Vec<String> = list("invest_in")
        .iter()
        .map(|d| format!("{}: {}. {}", s(d, "name"), s(d, "verdict"), s(d, "why")))
        .collect();
    let n = f["index_instead_count"].as_u64().unwrap_or(0);
    if n > 0 {
        invest.push(format!("{n} single stocks: a NIFTY 50 or S&P 500 index fund has the same expected growth with less risk."));
    }
    vec![
        Section {
            title: "Sell now (if you own it)".into(),
            bullets: lines(
                "sell_now",
                "Nothing to sell now: no share on the list fell hard under its 200-day average or is 10% under this month's high.",
            ),
        },
        Section {
            title: "Sell or trim (if you own it)".into(),
            bullets: lines(
                "sell",
                "Nothing to sell: no holding leans Avoid and none is swinging above its usual level.",
            ),
        },
        Section {
            title: "Buy now".into(),
            bullets: lines("buy", "Nothing leans Buy now on the list right now."),
        },
        Section {
            title: "Watch".into(),
            bullets: lines("watch", "Nothing unusual right now."),
        },
        Section {
            title: "What's moving now".into(),
            bullets: moving,
        },
        Section {
            title: "Invest in (3+ years)".into(),
            bullets: invest,
        },
        Section {
            title: "1 day · 3 days · day trading".into(),
            bullets: vec![s(f, "short_term")],
        },
    ]
}

/// The lead written by rule, when no model has written one.
pub fn template_lead(f: &Value) -> String {
    let count = |k: &str| f[k].as_array().map_or(0, Vec::len);
    let top = f["events"][0]["title"]
        .as_str()
        .map(|t| format!(" Top story: {t}."))
        .unwrap_or_default();
    let now = match count("sell_now") {
        0 => String::new(),
        n => format!("{n} to sell now if you own them, "),
    };
    format!(
        "{now}{} to sell or trim if you own them, {} leaning Buy now, {} to watch.{top}",
        count("sell"),
        count("buy"),
        count("watch"),
    )
}

const PROMPT: &str = "You write the lead of a live market brief for a small internal investment team \
in India, like a terminal's top story but in plain English. Use ONLY the facts in the JSON you are \
given. In 2 or 3 sentences say what is moving markets right now and what it means for the sell, \
buy and watch lists, naming the shares. Describe a market's move only from moved_today (what \
actually happened); news_leans are what headlines point to, kept only where the market moved that \
way. News never changes a lean; it is context. Each move in moved_today ends in a token such as \
{M1}: write that token, braces and all, in place of the whole move, right after the market it \
belongs to (\"the NIFTY 50 is {M1}\"), with no up or down word of your own: the app replaces it \
with words like \"down 0.24%\". Never write a digit yourself, \
and never a price target or a forecast. Never show a field name. Reply with the sentences only.";

/// Fills the lead's tokens with their moves (0.34). The model writes `{M1}` and never a digit
/// (delexicalisation, Wen et al. 2015): a typed number, an unknown token or a stray brace
/// rejects the lead, with the reason.
pub fn fill_slots(text: &str, slots: &[(String, String)]) -> Result<String, &'static str> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find(['{', '}']) {
        let (before, after) = rest.split_at(open);
        let close = after.find('}').filter(|_| after.starts_with('{'));
        let Some(close) = close else {
            return Err("a stray brace");
        };
        let Some((_, fill)) = slots.iter().find(|(t, _)| *t == after[..=close]) else {
            return Err("a token that isn't in the facts");
        };
        out.push_str(before);
        // 0.37 (#378): "up {M1}" filled as "up up 0.27%" read badly. When one of the two words
        // just before the token says the direction, the token gives the size only, and a word
        // that contradicts the move rejects the lead.
        let said = direction_before(&out);
        let (dir, size) = fill.split_once(' ').unwrap_or(("", fill));
        match said {
            Some(up) if up != (dir == "up") => {
                return Err("a direction word that contradicts the move");
            }
            Some(_) => out.push_str(size),
            None => out.push_str(fill),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    // Digits the model typed itself, apart from names such as NIFTY 50.
    let mut typed = text.to_string();
    for (t, _) in slots {
        typed = typed.replace(t.as_str(), "");
    }
    for n in [
        "NIFTY 50",
        "Nifty 50",
        "S&P 500",
        "Nasdaq 100",
        "NASDAQ 100",
    ] {
        typed = typed.replace(n, "");
    }
    if typed.chars().any(|c| c.is_ascii_digit()) {
        return Err("a number typed by the model");
    }
    Ok(out)
}

/// The markets a standing lead names, with their symbols: (label, symbol), from the stored brief.
fn named_markets(b: &Value) -> Vec<(String, String)> {
    b["lead_symbols"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(label, sym)| Some((label.clone(), sym.as_str()?.to_string())))
        .collect()
}

/// Each named market's symbol, for the labels a lead's tokens stand for (token → label).
fn symbols_for(labels: &Value, symbol_of: &serde_json::Map<String, Value>) -> Value {
    labels
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, label)| {
            let label = label.as_str()?;
            Some((label.to_string(), symbol_of.get(label)?.clone()))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// Whether one of the last two words of `text` says a direction: Some(true) for up, Some(false)
/// for down.
fn direction_before(text: &str) -> Option<bool> {
    const UP: [&str; 9] = [
        "up", "rose", "gained", "higher", "rising", "climbed", "advanced", "rallied", "jumped",
    ];
    const DOWN: [&str; 10] = [
        "down", "fell", "lost", "lower", "falling", "dropped", "slipped", "declined", "eased",
        "slid",
    ];
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .rev()
        .take(2)
        .find_map(|w| {
            let w = w.to_lowercase();
            if UP.contains(&w.as_str()) {
                Some(true)
            } else if DOWN.contains(&w.as_str()) {
                Some(false)
            } else {
                None
            }
        })
}

/// One market's move today as the model sees it: its token, the market, and the words the token
/// becomes ("down 0.24%").
struct Marked {
    token: String,
    label: String,
    fill: String,
}

/// `moved_today` lines ("Indian shares (NIFTY 50): -0.24% today") as tokens {M1}, {M2}, ...
fn mark_moves(moved: &[String]) -> Vec<Marked> {
    moved
        .iter()
        .filter_map(|m| {
            let (label, pct) = m.rsplit_once(": ")?;
            let pct: f64 = pct.trim_end_matches("% today").parse().ok()?;
            let dir = if pct < 0.0 { "down" } else { "up" };
            Some((label.to_string(), format!("{dir} {:.2}%", pct.abs())))
        })
        .enumerate()
        .map(|(k, (label, fill))| Marked {
            token: format!("{{M{}}}", k + 1),
            label,
            fill,
        })
        .collect()
}

/// Which market each token stood for when the lead was written.
fn labels_of(marked: &[Marked]) -> Value {
    marked
        .iter()
        .map(|m| (m.token.clone(), Value::String(m.label.clone())))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The stored lead with each token filled from its market's move now (0.36). None when a market
/// it names is no longer among today's moves.
fn refill(tokens: &str, labels: &Value, now: &[Marked]) -> Option<String> {
    let slots: Vec<(String, String)> = labels
        .as_object()?
        .iter()
        .filter_map(|(token, label)| {
            let m = now
                .iter()
                .find(|m| Some(m.label.as_str()) == label.as_str())?;
            Some((token.clone(), m.fill.clone()))
        })
        .collect();
    fill_slots(tokens, &slots).ok()
}

/// The model's leads that failed a check, newest last, so the reasons can be read (0.34).
const REJECTED_KEPT: usize = 20;

fn keep_rejected(old: Option<&Value>, add: Option<Value>) -> Vec<Value> {
    let mut v: Vec<Value> = old
        .and_then(|o| o["rejected"].as_array())
        .cloned()
        .unwrap_or_default();
    v.extend(add);
    let drop = v.len().saturating_sub(REJECTED_KEPT);
    v.drain(..drop);
    v
}

/// Today's model leads (UTC day): how many were asked for and how many passed (0.34).
fn tally(
    old: Option<&Value>,
    now: chrono::DateTime<chrono::Utc>,
    asked: bool,
    passed: bool,
) -> Value {
    let day = now.date_naive().to_string();
    let t = old
        .map(|o| &o["lead_tally"])
        .filter(|t| t["day"] == day.as_str());
    let n = |k: &str| t.and_then(|t| t[k].as_u64()).unwrap_or(0);
    serde_json::json!({"day": day, "asked": n("asked") + asked as u64, "passed": n("passed") + passed as u64})
}

/// Every number in the bullets must appear in the facts (or the fixed section titles): the
/// template's own check now; the model's lead writes tokens instead (0.34).
#[cfg(test)]
pub fn numbers_traceable(sections: &[Section], facts_text: &str) -> bool {
    // Names with numbers in them are not figures: NIFTY 50, S&P 500, Nasdaq 100.
    let allowed = format!("{facts_text} 1 day 3 days 3+ years 6 NIFTY 50 S&P 500 Nasdaq 100");
    sections
        .iter()
        .flat_map(|s| &s.bullets)
        .all(|b| numbers(b).iter().all(|n| allowed.contains(n.as_str())))
}

/// Every figure in the lead belongs to what its clause names (0.33). For each figure, the nearest
/// capitalised name the facts use, before it in the same clause (after it when none comes before), e.g. NIFTY,
/// Realty, Reliance, must appear in a fact line that also holds that figure. On 14 Dec the lead
/// said "NIFTY 50 down 0.27%" while NIFTY was −0.24%; 0.27 was the rupee's move, so the old check
/// (the figure anywhere in the facts) let it through. A clause with no name keeps the old check.
pub fn numbers_named(text: &str, facts: &Value) -> bool {
    fn leaves(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::String(s) => out.push(s.to_lowercase()),
            Value::Array(a) => a.iter().for_each(|x| leaves(x, out)),
            Value::Object(o) => o.values().for_each(|x| leaves(x, out)),
            _ => {}
        }
    }
    let mut lines = Vec::new();
    leaves(facts, &mut lines);
    let all = facts.to_string();
    // Names whose digits are part of the name, and words that start sentences but name nothing.
    const NAMED: [&str; 4] = ["NIFTY 50", "S&P 500", "Nasdaq 100", "NASDAQ 100"];
    const NOT_NAMES: [&str; 8] = [
        "The",
        "Indian",
        "Investors",
        "Markets",
        "While",
        "Additionally",
        "Shares",
        "Today",
    ];
    let clauses = text
        .replace(" and ", "; ")
        .replace(" while ", "; ")
        .replace(" but ", "; ")
        .replace(". ", "; ");
    clauses.split([';', ',']).all(|clause| {
        let mut c = clause.to_string();
        for n in NAMED {
            c = c.replace(n, &n.replace(|ch: char| ch.is_ascii_digit(), ""));
        }
        let words: Vec<&str> = c
            .split(|ch: char| !ch.is_alphanumeric() && ch != '.')
            .collect();
        // A capitalised word the facts also use: "NIFTY", "Realty"; not a sentence's first word
        // like "Prices".
        let is_name = |w: &str| {
            w.len() >= 3
                && w.chars().next().is_some_and(char::is_uppercase)
                && !NOT_NAMES.contains(&w)
                && lines.iter().any(|l| l.contains(&w.to_lowercase()))
        };
        words.iter().enumerate().all(|(k, w)| {
            let Some(n) = numbers(w).into_iter().next() else {
                return true;
            };
            let name = words[..k]
                .iter()
                .rev()
                .find(|x| is_name(x))
                .or_else(|| words[k + 1..].iter().find(|x| is_name(x)));
            match name {
                Some(name) => {
                    let name = name.to_lowercase();
                    lines.iter().any(|l| l.contains(&n) && l.contains(&name))
                }
                None => all.contains(&n),
            }
        })
    })
}

/// Runs of digits, with a decimal point or thousands comma between digits ("27,000", "1.6").
pub(crate) fn numbers(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || (matches!(chars[i], '.' | ',')
                        && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        } else {
            i += 1;
        }
    }
    out
}

const SNAPSHOT: &str = "brief.json";

/// What decides whether the lead must change: every fact, headlines included.
fn facts_key(f: &Value) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    f.to_string().hash(&mut h);
    h.finish()
}

/// Builds the brief from the latest facts. The lists are always rebuilt; the model is asked
/// for a new lead only when the facts changed and its last try is `LEAD_EVERY` old.
pub async fn refresh(state: &AppState) {
    let mut items =
        crate::today::scan(state, crate::today::universe(), crate::today::STALE_OK).await;
    let news = crate::news_move::nse_overlay(state).await;
    apply_news(&mut items, &news);
    // The latest streamed price, so "Sell now" sees a stop broken minutes ago.
    for i in &mut items {
        if let Some(t) = i["symbol"].as_str().and_then(|sym| state.stream.last(sym)) {
            i["last_price"] = serde_json::json!(t.price);
            i["change_pct"] = serde_json::json!(t.change_pct);
        }
    }
    let Json(desk) = crate::desk(State(state.clone())).await;
    let mut f = facts(&items, &desk, &news);
    // What headlines point to is not what happened (14 Dec 2026: the lead said metal makers were
    // pressured while Nifty Metal was up 0.75%). The writer gets each tied market's actual move,
    // and a headline lean only where the market moved that way.
    let mut moved = Vec::new();
    let mut agree = Vec::new();
    // The market itself, always (0.33): a lead describes it whether or not headlines lean on it.
    if !desk["leans"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|l| l["symbol"] == "^NSEI")
        && let Some(pct) = state
            .yahoo
            .chart("^NSEI", "5d")
            .await
            .ok()
            .and_then(|c| c.meta.change_pct)
    {
        moved.push(format!("Indian shares (NIFTY 50): {pct:+.2}% today"));
    }
    for l in desk["leans"].as_array().into_iter().flatten() {
        let dir = l["lean"].as_i64().unwrap_or(0).signum();
        let (Some(label), Some(sym)) = (l["label"].as_str(), l["symbol"].as_str()) else {
            continue;
        };
        if dir == 0 {
            continue;
        }
        let Some(pct) = state
            .yahoo
            .chart(sym, "5d")
            .await
            .ok()
            .and_then(|c| c.meta.change_pct)
        else {
            continue;
        };
        moved.push(format!("{label}: {pct:+.2}% today"));
        if (pct > 0.0) == (dir > 0) {
            agree.push(format!("{label} {}", if dir > 0 { "up" } else { "down" }));
        }
    }
    // 0.37 (#378): a standing model lead keeps every market it names in today's moves, even when
    // that market's headline lean went flat; otherwise the lead died each time a lean flipped.
    let standing = state
        .brief
        .lock()
        .expect("brief lock")
        .clone()
        .map(|(_, b)| b)
        .filter(|b| b["writer"] != "template");
    if let Some(b) = &standing {
        let named = named_markets(b);
        for (label, sym) in named {
            if moved.iter().any(|m| m.starts_with(&format!("{label}: "))) {
                continue;
            }
            if let Some(pct) = state
                .yahoo
                .chart(&sym, "5d")
                .await
                .ok()
                .and_then(|c| c.meta.change_pct)
            {
                moved.push(format!("{label}: {pct:+.2}% today"));
            }
        }
    }
    // Which symbol each market's label is, so a lead can keep it (0.37).
    let mut symbol_of: serde_json::Map<String, Value> = serde_json::Map::new();
    symbol_of.insert("Indian shares (NIFTY 50)".into(), Value::from("^NSEI"));
    for l in desk["leans"].as_array().into_iter().flatten() {
        if let (Some(label), Some(sym)) = (l["label"].as_str(), l["symbol"].as_str()) {
            symbol_of.insert(label.to_string(), Value::from(sym));
        }
    }
    if let Some(b) = &standing {
        for (k, v) in b["lead_symbols"].as_object().into_iter().flatten() {
            symbol_of.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    f["moved_today"] = serde_json::json!(moved);
    f["news_leans"] = serde_json::json!(agree);
    // What the model sees: each move's size as a token it copies (0.34).
    let marked = mark_moves(&moved);
    let slots: Vec<(String, String)> = marked
        .iter()
        .map(|m| (m.token.clone(), m.fill.clone()))
        .collect();
    let mut for_model = f.clone();
    for_model["moved_today"] = serde_json::json!(
        marked
            .iter()
            .map(|m| format!(
                "{}: {} today, written {}",
                m.label,
                m.fill.split(' ').next().unwrap_or(""),
                m.token
            ))
            .collect::<Vec<_>>()
    );
    let key = facts_key(&f);
    let now = chrono::Utc::now();
    let previous = state
        .brief
        .lock()
        .expect("brief lock")
        .clone()
        .map(|(_, b)| b);
    let old = previous.as_ref();
    let mut lead = template_lead(&f);
    let mut writer = "template".to_string();
    let mut lead_at = now;
    let mut note = None;
    // The model's words with their tokens, and which market each token is (0.36), so a lead
    // that passed is refilled with each refresh's moves instead of going stale.
    let mut lead_tokens: Option<(String, Value)> = None;
    // The last model lead stands until the model is asked again.
    if let Some(o) = old
        && o["writer"] != "template"
        && let Some(l) = o["lead"].as_str()
    {
        // Refilled from the same markets' moves now (0.36); a market no longer in the facts drops
        // it. A lead stored before 0.36 has no tokens and is checked as it stands (0.33).
        let refill_try = o["lead_tokens"]
            .as_str()
            .and_then(|t| refill(t, &o["lead_labels"], &marked).map(|r| (t, r)));
        let gone = o["lead_tokens"].is_string() && refill_try.is_none();
        let refilled = refill_try.filter(|(_, r)| numbers_named(r, &f));
        if let Some((t, r)) = refilled {
            lead = r;
            lead_tokens = Some((t.to_string(), o["lead_labels"].clone()));
            writer = s(o, "writer");
            lead_at = o["lead_at"]
                .as_str()
                .and_then(|t| t.parse().ok())
                .unwrap_or(now);
        } else if o["lead_tokens"].is_null() && numbers_named(l, &f) {
            lead = l.to_string();
            writer = s(o, "writer");
            lead_at = o["lead_at"]
                .as_str()
                .and_then(|t| t.parse().ok())
                .unwrap_or(now);
        } else if gone {
            note = Some("a market the model's lead named is no longer among today's moves, so the lead is the app's own until it is asked again".to_string());
        } else {
            note = Some("the model's lead no longer matched the latest numbers, so the lead is the app's own until it is asked again".to_string());
        }
    }
    let tried = old
        .and_then(|o| o["lead_tried_at"].as_str())
        .and_then(|t| t.parse::<chrono::DateTime<chrono::Utc>>().ok());
    let mut lead_tried_at = tried;
    let mut rejected = None;
    let (mut asked, mut passed) = (false, false);
    if let Some(llm) = &state.llm
        && ask_model(old.and_then(|o| o["facts_key"].as_u64()), key, tried, now)
    {
        lead_tried_at = Some(now);
        match llm.complete(PROMPT, &for_model.to_string()).await {
            Ok(reply) => {
                asked = true;
                let reply = reply.trim().to_string();
                let why = match fill_slots(&reply, &slots) {
                    _ if reply.is_empty() => Err("an empty reply"),
                    Ok(filled) if numbers_named(&filled, &f) => Ok(filled),
                    Ok(_) => Err("a move put against the wrong market"),
                    Err(e) => Err(e),
                };
                match why {
                    Ok(filled) => {
                        passed = true;
                        lead = filled;
                        lead_tokens = Some((reply.clone(), labels_of(&marked)));
                        writer = llm.model().to_string();
                        lead_at = now;
                    }
                    Err(why) => {
                        note = Some(format!(
                            "the model's lead had {why}, so the lead is the app's own"
                        ));
                        rejected =
                            Some(serde_json::json!({"at": now, "text": reply, "reason": why}));
                    }
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "brief: model unavailable; template lead used");
                note = Some("the model was unavailable, so the lead is the app's own".to_string());
            }
        }
        if note.is_some() {
            lead = template_lead(&f);
            writer = "template".into();
            lead_at = now;
            lead_tokens = None;
        }
    }
    let (tokens, labels) = lead_tokens.unzip();
    // The symbols of the markets the lead names, so the next refresh can keep them (0.37).
    let symbols: Option<Value> = labels.as_ref().map(|l| symbols_for(l, &symbol_of));
    store(
        state,
        serde_json::json!({
            "as_of": now,
            "writer": writer,
            "note": note,
            "lead": lead,
            "lead_at": lead_at,
            "lead_tried_at": lead_tried_at,
            "sections": template(&f),
            "events": f["events"],
            "facts": f,
            "facts_key": key,
            "rejected": keep_rejected(old, rejected),
            "lead_tally": tally(old, now, asked, passed),
            "lead_tokens": tokens,
            "lead_labels": labels,
            "lead_symbols": symbols,
        }),
    );
}

/// The model is asked when the facts changed (or there is no brief yet) and its last try is at
/// least `LEAD_EVERY` old; a failure waits the same before the next try.
fn ask_model(
    old_key: Option<u64>,
    key: u64,
    tried: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    let due = tried.is_none_or(|t| (now - t).to_std().unwrap_or_default() >= LEAD_EVERY);
    old_key != Some(key) && due
}

/// Rebuilds the brief every `EVERY`, so it is ready before anyone opens the app.
pub fn spawn(state: AppState) {
    tokio::spawn(async move {
        loop {
            refresh(&state).await;
            tokio::time::sleep(EVERY).await;
        }
    });
}

fn store(state: &AppState, body: Value) {
    if let Some(dir) = &state.data_dir
        && let Err(error) = crate::write_atomic(&dir.join(SNAPSHOT), body.to_string().as_bytes())
    {
        tracing::warn!(%error, "brief not saved");
    }
    *state.brief.lock().expect("brief lock") = Some((std::time::SystemTime::now(), body));
}

/// The last brief saved on the data volume, so a restart answers at once.
pub fn load_snapshot(state: &AppState) {
    let Some(dir) = &state.data_dir else { return };
    let Ok(text) = std::fs::read_to_string(dir.join(SNAPSHOT)) else {
        return;
    };
    // A brief saved before 0.22 (no lead, the old sections) is rebuilt rather than served.
    let Ok(body) = serde_json::from_str::<Value>(&text) else {
        return;
    };
    if body["lead"].is_null() {
        return;
    }
    let at = body["as_of"]
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map_or(std::time::UNIX_EPOCH, |t| {
            std::time::UNIX_EPOCH + Duration::from_secs(t.timestamp().max(0) as u64)
        });
    *state.brief.lock().expect("brief lock") = Some((at, body));
}

/// The latest brief (the server rebuilds it every `EVERY`); built here only the first time.
pub async fn brief(State(state): State<AppState>) -> Json<Value> {
    if state.brief.lock().expect("brief lock").is_none() {
        refresh(&state).await;
    }
    let body = state
        .brief
        .lock()
        .expect("brief lock")
        .clone()
        .map(|(_, b)| b);
    Json(body.unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    /// 0.33: the 14 Dec lead, with the facts it was checked against.
    #[test]
    fn a_figure_must_belong_to_the_market_it_is_said_of() {
        let f = serde_json::json!({"moved_today": [
            "Indian shares (NIFTY 50): -0.24% today",
            "Dollar in rupees (up = weaker rupee): -0.27% today",
            "Indian carmakers (Nifty Auto): -0.35% today",
            "Indian property developers (Nifty Realty): +1.40% today"]});
        let bad = "Indian markets are under pressure today with the NIFTY 50 down 0.27% and the Nifty Auto index falling 0.35%, while the Nifty Realty index bucked the trend to rise 1.41%.";
        assert!(!super::numbers_named(bad, &f));
        // The old check passed it: 0.27 and 0.35 are in the facts (1.41 is not, so fix that too).
        let only_swapped = "The NIFTY 50 is down 0.27% and the Nifty Auto index is down 0.35%.";
        assert!(super::numbers_traceable(
            &[super::Section {
                title: String::new(),
                bullets: vec![only_swapped.into()]
            }],
            &f.to_string()
        ));
        assert!(!super::numbers_named(only_swapped, &f));
        let good = "The NIFTY 50 is down 0.24% and the Nifty Auto index is down 0.35%, while the Nifty Realty index rose 1.40%.";
        assert!(super::numbers_named(good, &f), "{good}");
        // A clause that names nothing keeps the old rule; a figure not in the facts fails.
        assert!(super::numbers_named("Prices moved 0.24% on the day.", &f));
        assert!(!super::numbers_named("Prices moved 9.99% on the day.", &f));
    }

    /// 0.34: the model writes tokens, the app writes the figures.
    #[test]
    fn the_lead_s_figures_come_from_tokens_the_app_fills() {
        let f = serde_json::json!({"moved_today": [
            "Indian shares (NIFTY 50): -0.24% today",
            "Dollar in rupees (up = weaker rupee): -0.27% today"]});
        let slots = vec![
            ("{M1}".to_string(), "down 0.24%".to_string()),
            ("{M2}".to_string(), "down 0.27%".to_string()),
        ];
        let filled = super::fill_slots(
            "The NIFTY 50 is {M1} today, and the Dollar is {M2}.",
            &slots,
        );
        assert_eq!(
            filled.as_deref(),
            Ok("The NIFTY 50 is down 0.24% today, and the Dollar is down 0.27%.")
        );
        assert!(super::numbers_named(filled.as_ref().unwrap(), &f));
        // A number typed by the model, an unknown token and a stray brace are each rejected.
        assert_eq!(
            super::fill_slots("The NIFTY 50 is down 0.24%.", &slots),
            Err("a number typed by the model")
        );
        assert_eq!(
            super::fill_slots("The NIFTY 50 is {M9}.", &slots),
            Err("a token that isn't in the facts")
        );
        assert_eq!(
            super::fill_slots("The NIFTY 50 is {M1.", &slots),
            Err("a stray brace")
        );
        // A token put against the wrong market still fails the named check.
        let swapped = super::fill_slots("The NIFTY 50 is {M2} today.", &slots).unwrap();
        assert!(!super::numbers_named(&swapped, &f), "{swapped}");
        // At most 20 rejected leads are kept, the newest last.
        let mut old = serde_json::json!({"rejected": []});
        for k in 0..25 {
            old["rejected"] =
                serde_json::json!(super::keep_rejected(Some(&old), Some(serde_json::json!(k))));
        }
        let kept = old["rejected"].as_array().unwrap();
        assert_eq!(
            (kept.len(), kept[0].as_i64(), kept[19].as_i64()),
            (20, Some(5), Some(24))
        );
        // Today's tally starts again on a new day.
        let now = chrono::Utc::now();
        let t = super::tally(
            Some(
                &serde_json::json!({"lead_tally": {"day": now.date_naive().to_string(), "asked": 3, "passed": 1}}),
            ),
            now,
            true,
            true,
        );
        assert_eq!(
            (t["asked"].as_u64(), t["passed"].as_u64()),
            (Some(4), Some(2))
        );
        let t = super::tally(
            Some(
                &serde_json::json!({"lead_tally": {"day": "2020-01-01", "asked": 3, "passed": 1}}),
            ),
            now,
            true,
            false,
        );
        assert_eq!(
            (t["asked"].as_u64(), t["passed"].as_u64()),
            (Some(1), Some(0))
        );
    }

    /// 0.36: a lead that passed is refilled with the same markets' moves at each refresh, even
    /// when their order (and so their token numbers) changed; a market that is gone drops it.
    #[test]
    fn a_passed_lead_is_refilled_by_market_not_position() {
        let then = super::mark_moves(&[
            "Indian shares (NIFTY 50): -0.24% today".into(),
            "Indian banks (Nifty Bank): +0.50% today".into(),
        ]);
        let tokens = "The NIFTY 50 is {M1} today, while Indian banks are {M2}.";
        let labels = super::labels_of(&then);
        // Later: the banks come first now, and both moved.
        let now = super::mark_moves(&[
            "Indian banks (Nifty Bank): +0.80% today".into(),
            "Indian shares (NIFTY 50): -0.10% today".into(),
        ]);
        let r = super::refill(tokens, &labels, &now).unwrap();
        assert_eq!(
            r,
            "The NIFTY 50 is down 0.10% today, while Indian banks are up 0.80%."
        );
        let f = serde_json::json!({"moved_today": [
            "Indian banks (Nifty Bank): +0.80% today", "Indian shares (NIFTY 50): -0.10% today"]});
        assert!(super::numbers_named(&r, &f), "{r}");
        // The banks are no longer among today's moves: the lead is dropped.
        let gone = super::mark_moves(&["Indian shares (NIFTY 50): -0.10% today".into()]);
        assert_eq!(super::refill(tokens, &labels, &gone), None);
    }

    /// 0.37 (#378): a direction word before a token gives the size only, once; a contradicting
    /// one rejects the lead; a token with no direction word keeps the full fill.
    #[test]
    fn a_direction_word_next_to_a_token_is_not_doubled() {
        let slots = vec![
            ("{M1}".to_string(), "up 0.27%".to_string()),
            ("{M2}".to_string(), "down 1.83%".to_string()),
        ];
        assert_eq!(
            super::fill_slots(
                "Indian shares are up today {M1}, while developers are down {M2}.",
                &slots
            )
            .as_deref(),
            Ok("Indian shares are up today 0.27%, while developers are down 1.83%.")
        );
        assert_eq!(
            super::fill_slots("The NIFTY 50 is {M1}.", &slots).as_deref(),
            Ok("The NIFTY 50 is up 0.27%.")
        );
        assert_eq!(
            super::fill_slots("Developers rose {M2}.", &slots),
            Err("a direction word that contradicts the move")
        );
    }

    /// 0.37 (#378): a lead keeps the symbols of the markets it names, so the next refresh fetches
    /// their moves even when their headline lean went flat.
    #[test]
    fn a_lead_remembers_the_symbols_of_the_markets_it_names() {
        let labels = serde_json::json!({"{M1}": "Indian shares (NIFTY 50)", "{M2}": "Indian property developers (Nifty Realty)"});
        let mut symbol_of = serde_json::Map::new();
        symbol_of.insert("Indian shares (NIFTY 50)".into(), Value::from("^NSEI"));
        symbol_of.insert(
            "Indian property developers (Nifty Realty)".into(),
            Value::from("^CNXREALTY"),
        );
        symbol_of.insert("Oil".into(), Value::from("CL=F"));
        let symbols = super::symbols_for(&labels, &symbol_of);
        let stored = serde_json::json!({"writer": "gemini", "lead_symbols": symbols});
        let mut named = super::named_markets(&stored);
        named.sort();
        assert_eq!(
            named,
            [
                (
                    "Indian property developers (Nifty Realty)".to_string(),
                    "^CNXREALTY".to_string()
                ),
                ("Indian shares (NIFTY 50)".to_string(), "^NSEI".to_string()),
            ]
        );
    }

    use super::*;

    fn item(symbol: &str, action: &str, change: f64, ratio: f64) -> Value {
        serde_json::json!({
            "symbol": symbol, "name": symbol, "action": action, "headline": format!("{symbol} line"),
            "change_pct": change, "vol_annual": 0.16, "vol_ratio": ratio, "single_stock": action == "index_instead",
            "answers": [{ "question": "q", "verdict": if action == "sip" { "Buy monthly (SIP) for 3+ years" } else { "x" }, "why": "w 62" }],
            "advice": { "stance": "hold", "basis": "no_evidence", "headline": "" },
        })
    }

    fn with_lean(mut i: Value, action: &str) -> Value {
        i["lean"] = serde_json::json!({"action": action, "headline": format!("{action} because"), "proven": false, "news_driven": false});
        i
    }

    /// A share trading under its lean's stop is "Sell now", first, and nowhere else (0.24).
    #[test]
    fn a_hard_fall_under_the_average_is_urgent_sell_now_first() {
        // G: down 4% today on a 1%-a-day share (16% a year), under its 200-day average.
        let mut under = with_lean(item("G.NS", "hold", -4.0, 1.0), "wait");
        under["last_price"] = serde_json::json!(2400.0);
        under["lean"]["flip_level"] = serde_json::json!(2500.0);
        under["spark"] = serde_json::json!([2500.0, 2490.0, 2500.0]);
        under["currency"] = serde_json::json!("INR");
        // H: near its high and above its average: nothing to sell.
        let mut above = with_lean(item("H", "hold", 0.1, 1.0), "buy_now");
        above["last_price"] = serde_json::json!(2500.0);
        above["lean"]["flip_level"] = serde_json::json!(2300.0);
        above["spark"] = serde_json::json!([2480.0, 2510.0]);
        // The same fall on a US share: the rules were tested on NSE shares only, so not listed.
        let mut us = under.clone();
        us["symbol"] = serde_json::json!("SPY");
        // An ETF without a type on the row (SILVERBEES on production, 11 Dec 2026): not listed.
        let mut fund = under.clone();
        fund["symbol"] = serde_json::json!("SILVERBEES.NS");
        let f = facts(
            &[under, above, us, fund],
            &serde_json::json!({}),
            &Default::default(),
        );
        assert_eq!(f["sell_now"].as_array().unwrap().len(), 1, "{f}");
        assert!(
            s(&f["sell_now"][0], "line").starts_with(
                // 16% a year is 1.016% a day over NSE's 248 sessions (0.37, #375), so 4% is 3.9.
                "Urgent: down 4.0% today, 3.9 times a usual day, and under its 200-day average"
            ),
            "{f}"
        );
        assert!(f["watch"].to_string().find("\"G.NS\"").is_none(), "{f}");
        let t = template(&f);
        assert_eq!(t[0].title, "Sell now (if you own it)");
        assert!(template_lead(&f).starts_with("1 to sell now if you own them"));
        assert_eq!(rupees(12_345_678.996), "₹1,23,45,679.00");
        assert_eq!(rupees(999.5), "₹999.50");
        assert_eq!(money(130.144, Some("USD")), "130.14 USD");
    }

    #[test]
    fn the_brief_says_what_to_sell_buy_and_watch_with_todays_news_first() {
        use crate::news_move::NewsLean;
        use gm_domain::analysis::lean::{Action, Driver};
        let mut items = vec![
            item("A.NS", "trim", -0.5, 1.6),
            with_lean(item("B", "index_instead", -3.0, 1.0), "wait"), // −3% on a 1% swing
            with_lean(item("C", "sip", 0.2, 0.9), "buy_now"),
            with_lean(item("D.NS", "hold", 0.1, 1.0), "buy_now"),
            with_lean(item("E", "hold", 0.1, 1.0), "avoid"),
            with_lean(item("F", "trim", 0.1, 1.5), "buy_now"),
        ];
        items[0]["lean"] = serde_json::json!({"action": "wait", "proven": false});
        // Today's news turns D to Avoid: it moves from Buy now to the top of Sell, with its link.
        let news = std::collections::HashMap::from([(
            "D".to_string(),
            NewsLean {
                action: Action::Avoid,
                news_driven: true,
                driver: Some(Driver {
                    words: "\"D cuts outlook\" (Mint)".into(),
                    url: Some("https://x/d".into()),
                }),
            },
        )]);
        apply_news(&mut items, &news);
        let desk = serde_json::json!({
            "leans": [{ "label": "Gold", "lean": 1 }],
            "stories": [
                { "title": "RBI holds", "url": "https://x/r", "publisher": "Mint", "seen_at": "2026-12-06T03:00:00Z",
                  "impacts": [{ "asset": "banks", "direction": 1 }] },
                { "title": "Cricket score", "impacts": [] },
            ],
            "reader": "built-in",
        });
        let f = facts(&items, &desk, &news);
        let names = |k: &str| {
            f[k].as_array()
                .unwrap()
                .iter()
                .map(|e| s(e, "name"))
                .collect::<Vec<_>>()
        };
        // Today's news turned D to Avoid: "Sell or trim" first, with its story. Sell now is for
        // the tested price signals only (0.26).
        assert!(names("sell_now").is_empty());
        assert_eq!(
            names("sell"),
            ["D.NS", "A.NS", "E"],
            "news first, then the trim, then the plain Avoid"
        );
        assert_eq!(f["sell"][0]["url"], "https://x/d");
        assert_eq!(
            names("buy"),
            ["C", "F"],
            "a jumpy share leaning Buy now is in Buy only"
        );
        assert!(
            s(&f["buy"][1], "line")
                .ends_with("swinging 1.5 times its usual amount, so buy less of it")
        );
        assert_eq!(names("watch"), ["B"], "a bad day");
        assert_eq!(
            f["events"].as_array().unwrap().len(),
            1,
            "only stories that move a market"
        );
        assert_eq!(f["events"][0]["moves"], "banks up");
        assert_eq!(f["news_turned"]["avoid"], 1);
        let t = template(&f);
        assert_eq!(t[0].title, "Sell now (if you own it)");
        assert!(
            t[0].bullets[0].starts_with("Nothing to sell now"),
            "{:?}",
            t[0]
        );
        assert_eq!(t[1].title, "Sell or trim (if you own it)");
        assert!(
            t[1].bullets[0].contains("Today's news: \"D cuts outlook\""),
            "{:?}",
            t[1]
        );
        assert!(t[4].bullets[0].starts_with("RBI holds (Mint): banks up"));
        assert!(template_lead(&f).starts_with("3 to sell or trim if you own them, 2 leaning Buy now, 1 to watch. Top story: RBI holds."));
        assert!(
            numbers_traceable(&t, &f.to_string()),
            "the lists only use the facts' numbers"
        );
    }

    #[test]
    fn the_model_writes_a_new_lead_only_when_the_facts_change_and_not_too_often() {
        let now = chrono::Utc::now();
        let ago = |m: i64| Some(now - chrono::Duration::minutes(m));
        assert!(ask_model(None, 1, None, now), "first brief");
        assert!(
            !ask_model(Some(1), 1, ago(60), now),
            "same facts: keep the lead"
        );
        assert!(
            ask_model(Some(1), 2, ago(16), now),
            "new facts, last try 16 min ago"
        );
        assert!(
            !ask_model(Some(1), 2, ago(5), now),
            "new facts, but asked 5 min ago"
        );
    }

    #[test]
    fn an_invented_number_is_caught() {
        let facts = r#"{"do_now":[{"line":"trim to 70%"}]}"#;
        let ok = vec![Section {
            title: "Do now".into(),
            bullets: vec!["Trim to 70%.".into()],
        }];
        let bad = vec![Section {
            title: "Do now".into(),
            bullets: vec!["NIFTY to 27,000 by Friday.".into()],
        }];
        assert!(numbers_traceable(&ok, facts));
        assert!(!numbers_traceable(&bad, facts));
    }
}
