//! What the company itself says (0.26): its announcements to NSE, typed, and its numbers, turned
//! into plain reasons for and against, and red flags.
//!
//! These are reasons, not a tested edge: a company reason can hold a share back ("Wait: company
//! risk") but never makes it Buy now on its own (principle 1). Whether they predict prices is
//! measured as they are recorded.
use serde::{Deserialize, Serialize};

/// What an announcement is about, from NSE's subject line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Results,
    Order,
    Acquisition,
    Divestment,
    Leadership,
    Auditor,
    Pledge,
    Rating,
    Fundraise,
    Buyback,
    Bonus,
    Dividend,
    /// The exchange asked about a price or volume move, or a rumour.
    ExchangeQuery,
    Insider,
    Meeting,
    Other,
}

/// One announcement to NSE.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub symbol: String,
    pub company: String,
    pub subject: String,
    pub text: String,
    pub url: String,
    /// When it was first seen (RFC 3339).
    pub at: String,
    pub kind: Kind,
    /// +1 usually good, −1 usually bad, 0 depends on the details.
    pub direction: i8,
}

/// The kind and usual direction of an announcement from its subject and line.
pub fn classify(subject: &str, text: &str) -> (Kind, i8) {
    let s = subject.to_ascii_lowercase();
    let t = text.to_ascii_lowercase();
    let has = |w: &str| s.contains(w) || t.contains(w);
    if has("bagging") || has("receiving of orders") || has("order") && has("contract") {
        (Kind::Order, 1)
    } else if s.contains("acquisition") || has("amalgamation") || has("merger") {
        (Kind::Acquisition, 0)
    } else if has("sale or disposal") || has("divest") || has("slump sale") {
        (Kind::Divestment, 0)
    } else if s.contains("auditor") {
        (Kind::Auditor, if has("resign") { -1 } else { 0 })
    } else if s.contains("directors")
        || s.contains("kmp")
        || has("resignation")
        || s.contains("appointment")
        || has("cessation")
    {
        (
            Kind::Leadership,
            if has("resign") || has("cessation") {
                -1
            } else {
                0
            },
        )
    } else if has("pledge") || has("encumbrance") {
        (
            Kind::Pledge,
            if has("release") || has("revocation") {
                1
            } else if has("creation") || has("invocation") {
                -1
            } else {
                0
            },
        )
    } else if has("credit rating") || s.contains("rating") {
        (
            Kind::Rating,
            if has("upgrade") {
                1
            } else if has("downgrade") {
                -1
            } else {
                0
            },
        )
    } else if has("financial result") || s.contains("results") || s.contains("integrated filing") {
        (Kind::Results, 0)
    } else if has("buy back") || has("buyback") {
        (Kind::Buyback, 1)
    } else if has("bonus") || has("split") {
        (Kind::Bonus, 0)
    } else if has("dividend") {
        (Kind::Dividend, 0)
    } else if has("preferential")
        || has("qip")
        || has("rights issue")
        || has("allotment")
        || has("fund raising")
    {
        (Kind::Fundraise, 0)
    } else if has("spurt in volume")
        || has("price movement")
        || has("rumour")
        || has("news verification")
        || has("clarification")
    {
        (Kind::ExchangeQuery, 0)
    } else if has("insider") || has("sast") || has("regulation 29") || has("regulation 7") {
        (Kind::Insider, 0)
    } else if has("meeting") || has("investor meet") || has("analyst") || has("con. call") {
        (Kind::Meeting, 0)
    } else {
        (Kind::Other, 0)
    }
}

/// An NSE announcement from its RSS item: the symbol is the PDF's file-name prefix
/// (`RBLBANK_08122026104923_….pdf`), the subject follows "|SUBJECT:". Fund NAV notices are not
/// company news.
pub fn from_nse(title: &str, url: &str, summary: &str, at: &str) -> Option<Event> {
    let file = url.rsplit('/').next()?;
    let symbol = file
        .split('_')
        .next()
        .filter(|s| !s.is_empty() && !s.contains('.'))?
        .to_string();
    let (text, subject) = match summary.split_once("|SUBJECT:") {
        Some((t, s)) => (t.trim(), s.trim()),
        None => (summary.trim(), ""),
    };
    if subject.contains("NAV") {
        return None;
    }
    let (kind, direction) = classify(subject, text);
    Some(Event {
        symbol,
        company: title.trim().to_string(),
        subject: subject.to_string(),
        text: text.to_string(),
        url: url.to_string(),
        at: at.to_string(),
        kind,
        direction,
    })
}

/// The company's numbers that bear on the share (from Yahoo and NSE's files).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub revenue_growth: Option<f64>,
    pub earnings_growth: Option<f64>,
    pub profit_margin: Option<f64>,
    pub debt_to_equity: Option<f64>,
    /// Total debt over the year before's, minus 1.
    pub debt_change: Option<f64>,
    pub insiders_held: Option<f64>,
    /// Insider trades in the last 90 days (Yahoo gives no buy or sell side for India).
    pub insider_trades_90d: usize,
    /// A bank, lender or insurer: borrowing is its business, so the debt rules don't apply.
    #[serde(default)]
    pub financial: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    pub direction: i8,
    pub text: String,
    #[serde(default)]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    /// +1 the company side points up, −1 down (any red flag), 0 mixed or nothing to say.
    pub direction: i8,
    pub reasons: Vec<Reason>,
    pub red_flags: Vec<Reason>,
}

/// Profit growth this strong (or weak) is a reason: up or down 30% on a year.
pub const GROWTH_REASON: f64 = 0.30;
/// Debt this high against equity is a red flag.
pub const HIGH_DEBT: f64 = 1.5;
/// Debt up this much on a year is a red flag, when debt is already `DEBT_MATTERS` of equity or
/// more (a jump from a tiny base is noted, not flagged).
pub const DEBT_JUMP: f64 = 0.30;
pub const DEBT_MATTERS: f64 = 0.5;

fn pct(x: f64) -> String {
    format!(
        "{}{:.0}%",
        if x >= 0.0 { "+" } else { "−" },
        (x * 100.0).abs()
    )
}

/// The company side for one share: its numbers and its recent announcements (newest first).
pub fn view(f: &Facts, events: &[Event]) -> View {
    let mut reasons = Vec::new();
    let mut red = Vec::new();
    let r = |d: i8, t: String| Reason {
        direction: d,
        text: t,
        url: None,
    };
    if let Some(g) = f.earnings_growth {
        if g >= GROWTH_REASON {
            reasons.push(r(1, format!("profit {} on a year", pct(g))));
        } else if g <= -GROWTH_REASON {
            red.push(r(-1, format!("profit {} on a year", pct(g))));
        }
    }
    if let Some(g) = f.revenue_growth.filter(|g| g.abs() >= 0.2) {
        reasons.push(r(g.signum() as i8, format!("sales {} on a year", pct(g))));
    }
    if let Some(m) = f.profit_margin.filter(|m| *m < 0.0) {
        red.push(r(-1, format!("loss-making (margin {})", pct(m))));
    }
    if let Some(d) = f.debt_to_equity.filter(|d| *d > HIGH_DEBT && !f.financial) {
        red.push(r(-1, format!("debt is {d:.1} times its equity")));
    }
    let geared = !f.financial && f.debt_to_equity.is_none_or(|d| d >= DEBT_MATTERS);
    match f.debt_change {
        Some(c) if c >= DEBT_JUMP && geared => {
            red.push(r(-1, format!("debt {} on a year", pct(c))))
        }
        Some(c) if c >= DEBT_JUMP => reasons.push(r(
            0,
            format!(
                "debt {} on a year, but still only {:.1} times equity",
                pct(c),
                f.debt_to_equity.unwrap_or(0.0)
            ),
        )),
        Some(c) if c <= -0.2 => reasons.push(r(1, format!("debt {} on a year", pct(c)))),
        _ => {}
    }
    if f.insider_trades_90d > 0 {
        reasons.push(r(
            0,
            format!(
                "{} insider trades in the last 90 days (Yahoo doesn't say buy or sell)",
                f.insider_trades_90d
            ),
        ));
    }
    for e in events.iter().take(12) {
        let line = Reason {
            direction: e.direction,
            text: format!(
                "{}: {}",
                e.subject,
                e.text.chars().take(140).collect::<String>()
            ),
            url: Some(e.url.clone()),
        };
        match (e.kind, e.direction) {
            (Kind::Auditor | Kind::Leadership | Kind::Pledge | Kind::Rating, -1) => red.push(line),
            (Kind::Meeting | Kind::Other | Kind::Dividend, _) => {}
            _ => reasons.push(line),
        }
    }
    let up = reasons.iter().filter(|x| x.direction > 0).count();
    let down = reasons.iter().filter(|x| x.direction < 0).count();
    let direction = if !red.is_empty() {
        -1
    } else if up > down {
        1
    } else if down > up {
        -1
    } else {
        0
    };
    View {
        direction,
        reasons,
        red_flags: red,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nse_announcements_become_typed_events_with_their_symbol() {
        let e = from_nse(
            "Cupid Limited",
            "https://nsearchives.nseindia.com/corporate/CUPID_15092025101010_Order.pdf",
            "Cupid Limited has informed the Exchange about receipt of an export order |SUBJECT: Bagging/Receiving of orders/contracts",
            "2025-09-15T10:10:10Z",
        )
        .unwrap();
        assert_eq!(
            (e.symbol.as_str(), e.kind, e.direction),
            ("CUPID", Kind::Order, 1)
        );
        // Fund NAV notices are not company news.
        assert!(
            from_nse(
                "X Mutual Fund",
                "https://x/corporate/XMF_1_NAV.pdf",
                "NAV |SUBJECT: Declaration of NAV",
                "t"
            )
            .is_none()
        );
        assert_eq!(
            classify("Change in Auditors", "resignation of statutory auditor").0,
            Kind::Auditor
        );
        assert_eq!(
            classify("Change in Auditors", "resignation of statutory auditor").1,
            -1
        );
        assert_eq!(
            classify(
                "Statement of value of pledged securities",
                "creation of pledge"
            ),
            (Kind::Pledge, -1)
        );
        assert_eq!(
            classify("Spurt in Volume", "clarification sought").0,
            Kind::ExchangeQuery
        );
    }

    #[test]
    fn a_cupid_like_company_points_up_and_a_red_flag_points_down() {
        // Cupid, mid 2026: profit +130%, sales +122%, little debt, promoter trading, an order.
        let f = Facts {
            revenue_growth: Some(1.225),
            earnings_growth: Some(1.30),
            profit_margin: Some(0.30),
            debt_to_equity: Some(0.20),
            debt_change: Some(-0.25),
            insiders_held: Some(0.64),
            insider_trades_90d: 4,
            financial: false,
        };
        let order = from_nse(
            "Cupid Limited",
            "https://x/corporate/CUPID_1_O.pdf",
            "export order |SUBJECT: Bagging/Receiving of orders/contracts",
            "t",
        )
        .unwrap();
        let v = view(&f, std::slice::from_ref(&order));
        assert_eq!(v.direction, 1, "{v:?}");
        // Debt tripling from a small base is noted, not a red flag; at 0.8× equity it is.
        let small = Facts {
            debt_change: Some(1.97),
            ..f.clone()
        };
        assert!(view(&small, &[]).red_flags.is_empty());
        let geared = Facts {
            debt_change: Some(1.97),
            debt_to_equity: Some(0.8),
            ..f.clone()
        };
        assert_eq!(view(&geared, &[]).red_flags.len(), 1);
        assert!(v.reasons.iter().any(|r| r.text == "profit +130% on a year"));
        assert!(v.red_flags.is_empty());
        // An auditor resigning is a red flag, whatever the numbers.
        let audit = from_nse(
            "X Ltd",
            "https://x/corporate/X_1_A.pdf",
            "resignation of statutory auditor |SUBJECT: Change in Auditors",
            "t",
        )
        .unwrap();
        let v = view(&f, &[audit]);
        assert_eq!(v.direction, -1);
        assert_eq!(v.red_flags.len(), 1);
        // A loss with heavy debt.
        let weak = Facts {
            profit_margin: Some(-0.05),
            debt_to_equity: Some(2.4),
            ..Facts::default()
        };
        assert_eq!(view(&weak, &[]).red_flags.len(), 2);
        // A lender's debt is its business.
        let lender = Facts {
            debt_to_equity: Some(2.8),
            debt_change: Some(0.4),
            financial: true,
            ..Facts::default()
        };
        assert!(view(&lender, &[]).red_flags.is_empty());
    }
}
