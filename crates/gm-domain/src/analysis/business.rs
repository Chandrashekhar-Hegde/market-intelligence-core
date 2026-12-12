//! The business behind a share, set against its industry (0.27): how much of its sales it keeps
//! (EBITDA margin), how fast its sales grow (demand, against its peers'), how well it uses its
//! shareholders' money (return on equity), whether profit turns into cash, and what the market
//! already pays for it (EV/EBITDA). Each is a reason with its yardstick in the sentence; none is
//! tested, so the business can hold a share back but never make it Buy now on its own.
use serde::{Deserialize, Serialize};

use super::company_view::{Reason, View};

/// A company's numbers (Yahoo's latest, as fractions; EV/EBITDA as a multiple).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Numbers {
    pub ebitda_margin: Option<f64>,
    pub revenue_growth: Option<f64>,
    pub roe: Option<f64>,
    pub ev_to_ebitda: Option<f64>,
    pub profit_margin: Option<f64>,
    pub free_cash_flow: Option<f64>,
}

/// Its industry's medians, from the other companies in it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Peers {
    pub n: usize,
    pub ebitda_margin: Option<f64>,
    pub revenue_growth: Option<f64>,
    pub roe: Option<f64>,
    pub ev_to_ebitda: Option<f64>,
}

/// Fewer companies than this in an industry and its median says little: no comparison is made.
pub const MIN_PEERS: usize = 5;
/// A margin or return this many points above or below the industry's is a reason.
pub const MARGIN_GAP: f64 = 0.05;
/// Sales growing this many points faster or slower than the industry's is a reason (demand).
pub const GROWTH_GAP: f64 = 0.10;
/// Priced at this many times the industry's EV/EBITDA or more: much is already in the price;
/// at `CHEAP` or less: cheaper than its peers.
pub const PRICEY: f64 = 2.0;
pub const CHEAP: f64 = 0.7;

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    Some(if v.len() % 2 == 1 {
        v[m]
    } else {
        (v[m - 1] + v[m]) / 2.0
    })
}

/// The industry's medians from its companies' numbers. EV/EBITDA only where EBITDA is positive.
pub fn peers(all: &[Numbers]) -> Peers {
    let take = |f: &dyn Fn(&Numbers) -> Option<f64>| median(all.iter().filter_map(f).collect());
    Peers {
        n: all.len(),
        ebitda_margin: take(&|x| x.ebitda_margin),
        revenue_growth: take(&|x| x.revenue_growth),
        roe: take(&|x| x.roe),
        ev_to_ebitda: take(&|x| x.ev_to_ebitda.filter(|v| *v > 0.0)),
    }
}

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

/// The business's reasons, each against its industry when there are enough peers.
pub fn view(me: &Numbers, p: &Peers) -> View {
    let mut reasons: Vec<Reason> = Vec::new();
    let enough = p.n >= MIN_PEERS;
    let reason = |direction: i8, text: String| Reason {
        direction,
        text,
        url: None,
    };
    // How much of its sales it keeps.
    // A margin of exactly 0% is a missing figure (lenders report no EBITDA), not a margin: no
    // reason is given (0.30 UI walk: "EBITDA margin 0%, about its industry's 0%").
    if let Some(m) = me.ebitda_margin.filter(|m| *m != 0.0) {
        match p.ebitda_margin.filter(|i| enough && *i != 0.0) {
            Some(i) if m - i >= MARGIN_GAP => reasons.push(reason(
                1,
                format!(
                    "keeps more of its sales than its peers: EBITDA margin {}, its industry's {}",
                    pct(m),
                    pct(i)
                ),
            )),
            Some(i) if i - m >= MARGIN_GAP => reasons.push(reason(
                -1,
                format!(
                    "keeps less of its sales than its peers: EBITDA margin {}, its industry's {}",
                    pct(m),
                    pct(i)
                ),
            )),
            Some(i) => reasons.push(reason(
                0,
                format!("EBITDA margin {}, about its industry's {}", pct(m), pct(i)),
            )),
            None => reasons.push(reason(0, format!("EBITDA margin {}", pct(m)))),
        }
    }
    // Demand: sales growth against its peers'.
    if let Some(g) = me.revenue_growth {
        match p.revenue_growth.filter(|_| enough) {
            Some(i) if g - i >= GROWTH_GAP => reasons.push(reason(1, format!("demand is growing faster than its peers': sales {:+.0}% on a year, its industry's {:+.0}%", g * 100.0, i * 100.0))),
            Some(i) if i - g >= GROWTH_GAP => reasons.push(reason(-1, format!("losing ground to its peers: sales {:+.0}% on a year, its industry's {:+.0}%", g * 100.0, i * 100.0))),
            Some(i) => reasons.push(reason(0, format!("sales {:+.0}% on a year, about its industry's {:+.0}%", g * 100.0, i * 100.0))),
            None => reasons.push(reason(0, format!("sales {:+.0}% on a year", g * 100.0))),
        }
    }
    // Return on its shareholders' money.
    if let (Some(r), Some(i)) = (me.roe, p.roe.filter(|_| enough)) {
        if r - i >= MARGIN_GAP {
            reasons.push(reason(
                1,
                format!(
                    "earns more on its shareholders' money: return on equity {}, its industry's {}",
                    pct(r),
                    pct(i)
                ),
            ));
        } else if i - r >= MARGIN_GAP {
            reasons.push(reason(
                -1,
                format!(
                    "earns less on its shareholders' money: return on equity {}, its industry's {}",
                    pct(r),
                    pct(i)
                ),
            ));
        }
    }
    // Profit that doesn't turn into cash.
    if me.profit_margin.is_some_and(|m| m > 0.0) && me.free_cash_flow.is_some_and(|c| c < 0.0) {
        reasons.push(reason(
            0,
            "profitable, but the profit isn't turning into cash yet (free cash flow below zero)"
                .into(),
        ));
    }
    // What the market already pays.
    if let (Some(e), Some(i)) = (
        me.ev_to_ebitda.filter(|v| *v > 0.0),
        p.ev_to_ebitda.filter(|_| enough),
    ) {
        if e >= PRICEY * i {
            reasons.push(reason(-1, format!("much is already in the price: {e:.0} times its EBITDA, its industry {i:.0} times")));
        } else if e <= CHEAP * i {
            reasons.push(reason(
                1,
                format!(
                    "cheaper than its peers: {e:.0} times its EBITDA, its industry {i:.0} times"
                ),
            ));
        }
    }
    let score: i32 = reasons.iter().map(|r| r.direction as i32).sum();
    View {
        direction: score.signum() as i8,
        reasons,
        red_flags: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_business_is_read_against_its_industry() {
        let cupid = Numbers {
            ebitda_margin: Some(0.333),
            revenue_growth: Some(1.225),
            roe: Some(0.359),
            ev_to_ebitda: Some(330.2),
            profit_margin: Some(0.305),
            free_cash_flow: Some(-3.38e8),
        };
        let industry: Vec<Numbers> = (0..6)
            .map(|k| Numbers {
                ebitda_margin: Some(0.12 + 0.01 * k as f64),
                revenue_growth: Some(0.10),
                roe: Some(0.15),
                ev_to_ebitda: Some(25.0),
                ..Numbers::default()
            })
            .collect();
        let p = peers(&industry);
        assert_eq!(p.n, 6);
        assert!((p.ebitda_margin.unwrap() - 0.145).abs() < 1e-12);
        let v = view(&cupid, &p);
        let texts: Vec<&str> = v.reasons.iter().map(|r| r.text.as_str()).collect();
        assert!(
            texts.contains(
                &"keeps more of its sales than its peers: EBITDA margin 33%, its industry's 14%"
            ),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("demand is growing faster than its peers': sales +123%")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("much is already in the price: 330 times")),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|t| t.starts_with("profitable, but the profit isn't turning into cash")),
            "{texts:?}"
        );
        assert_eq!(v.direction, 1);
        // Too few peers: the numbers alone, no comparison.
        let alone = view(&cupid, &peers(&industry[..2]));
        assert!(
            alone.reasons.iter().all(|r| r.direction == 0),
            "{:?}",
            alone.reasons
        );
    }
}
