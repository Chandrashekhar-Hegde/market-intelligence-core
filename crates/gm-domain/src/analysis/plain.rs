//! The analysis in plain words: one action per instrument (never a bare "Hold"), three short
//! answers (buying for the long term, already owning it, trading short term), and the price
//! range with how often that range has held. Every sentence carries the number it rests on.
//! Pure: the web app and the desktop app both show exactly these words.

use serde::{Deserialize, Serialize};

use super::{
    AnalysisReport,
    long_run::LongRun,
    signals::{Advice, Basis, Stance},
};

/// How the instrument is held, which changes what "buying it" means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One company: its own long-run growth can't be told apart from its market's.
    SingleStock,
    /// A price, not an investment (exchange rates).
    Currency,
    /// Indices, funds, ETFs, commodities, crypto.
    Other,
}

/// What the headline action is, so a UI can colour it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Buy,
    Sell,
    Trim,
    Keep,
    Sip,
    IndexInstead,
    Fd,
    Watch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub question: String,
    pub verdict: String,
    pub why: String,
}

/// Where the price could be after `horizon_days`, as simple returns, and how often the outer
/// range held when tested on past dates without looking ahead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RangeRow {
    pub horizon_days: usize,
    pub label: String,
    /// 5th, 25th, 50th, 75th and 95th percentiles.
    pub returns: [f64; 5],
    pub held: f64,
    pub n_tested: usize,
    pub n_stretches: usize,
    /// Every percentile (0..=100) of the stretches' simple returns, and of the lowest point
    /// reached on the way (see `validation::ChanceCheck`).
    pub percentiles: Vec<f64>,
    pub dip_percentiles: Vec<f64>,
    /// Every percentile of the highest point reached on the way (empty for a simulated row).
    #[serde(default)]
    pub peak_percentiles: Vec<f64>,
    /// "past stretches" or "jump-diffusion".
    #[serde(default)]
    pub model: String,
}

/// The depository (DP) charge when shares leave a demat account, per stock and per day sold:
/// ₹13.5 plus 18% GST at the largest discount broker (Nov 2026). It is what makes splitting a
/// small amount across many stocks expensive.
pub const DP_CHARGE: f64 = 15.93;

/// The rows behind every rupee figure, from each period's check (`validation::chance_checks`).
pub fn range_rows(checks: &[super::validation::ChanceCheck]) -> Vec<RangeRow> {
    checks
        .iter()
        .map(|c| RangeRow {
            horizon_days: c.horizon_days,
            label: horizon_label(c.horizon_days),
            returns: c.range_now,
            held: c.range_held,
            n_tested: c.n,
            n_stretches: c.n_stretches,
            percentiles: c.percentiles.clone(),
            dip_percentiles: c.dip_percentiles.clone(),
            peak_percentiles: c.peak_percentiles.clone(),
            model: c.model.clone(),
        })
        .collect()
}

/// Profit or loss in rupees after costs, for `amount` held over one row's period.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pnl {
    pub amount: f64,
    /// Delivery round trip (STT, stamp duty, exchange and SEBI fees, GST, spread) plus DP.
    pub costs: f64,
    /// 9-in-10 range and the middle half, after costs.
    pub low: f64,
    pub high: f64,
    pub mid_low: f64,
    pub mid_high: f64,
    /// Share of past stretches that ended in profit after costs.
    pub profit_chance: f64,
    /// The 1-in-20 bad outcome after costs.
    pub worst_1_in_20: f64,
    /// How far below the buy price it went at some point, 1 time in 20.
    pub dip_1_in_20: f64,
    /// The single most probable result after costs (the peak of the spread, `most_likely`), and
    /// the typical one (half did better, half worse) (0.27).
    #[serde(default)]
    pub most_likely: f64,
    #[serde(default)]
    pub median: f64,
}

/// Below this chance of a profit after costs, a few days' trade is called "not worth it"; from
/// it up, "a coin toss" (no short-term rule passed on NSE: `bin/day_trade`, `bin/chart_vs_maths`).
pub const COIN_TOSS_LOW: f64 = 0.45;

/// What ₹1 lakh in one NSE share did over 1 and 3 years against the index fund (`bin/long_hold`,
/// 0.27): monthly starts 2016–2023, delisted shares kept, after costs.
pub const LONG_HOLD: &str = include_str!("long_hold.json");

/// One horizon's answer for a share (0.27): what to do over a few days, a month or 3 years, and
/// the numbers behind it, in rupees for the amount entered.
#[derive(Debug, Clone, PartialEq)]
pub struct Horizon {
    pub label: &'static str,
    pub verdict: String,
    pub line: String,
}

/// The three horizons for a share: a few days and a month from its own past stretches (`rows`),
/// the month's verdict from the lean, and 3 years from the NSE long-hold study (NSE shares only).
pub fn horizons(
    rows: &[RangeRow],
    amount: f64,
    costs: crate::asset::Costs,
    lean: Option<super::lean::Action>,
    nse: bool,
) -> Vec<Horizon> {
    use super::lean::Action as L;
    let rs = |v: f64| {
        format!(
            "{}₹{}",
            if v >= 0.0 { "+" } else { "−" },
            group(v.abs().round())
        )
    };
    let numbers = |p: &Pnl| {
        format!(
            "Most likely about {}, typical {}, 90% between {} and {}; {:.0}% chance of a profit after costs.",
            rs(p.most_likely),
            rs(p.median),
            rs(p.low),
            rs(p.high),
            p.profit_chance * 100.0
        )
    };
    let mut out = Vec::new();
    if let Some(row) = rows.iter().find(|r| r.horizon_days == 5) {
        let p = pnl(row, amount, costs);
        out.push(Horizon {
            label: "Trade it for a few days (a week)",
            // Under 45% the costs tip it to a loss; around half it is a coin toss.
            verdict: if p.profit_chance < COIN_TOSS_LOW {
                "Not worth it: after costs a loss is more likely than a profit".into()
            } else {
                "A coin toss after costs: no edge in a few days".into()
            },
            line: numbers(&p),
        });
    }
    if let Some(row) = rows.iter().find(|r| r.horizon_days == 21) {
        let p = pnl(row, amount, costs);
        out.push(Horizon {
            label: "Hold it a month",
            verdict: match lean {
                // The NSE record is NSE's; in the US the same test found nothing (0.28).
                Some(L::BuyNow | L::Avoid) if !nse => "No tested lean on this market: the lean's record is from NSE shares, and on US shares it showed no edge".into(),
                Some(L::BuyNow) => "Leans buy: on NSE, shares rising and calm like this beat the average share by 0.84% a month, in both halves of the decade".into(),
                Some(L::Avoid) => "Leans against: on NSE, falling shares like this lagged the average share by 1.00% a month, in both halves of the decade".into(),
                _ => "No lean either way: no tested pattern today".into(),
            },
            line: numbers(&p),
        });
    }
    let study: serde_json::Value = serde_json::from_str(LONG_HOLD).unwrap_or_default();
    let rule = if lean == Some(L::BuyNow) {
        "the lean's Buy now"
    } else {
        "any share"
    };
    let found = study["rules"].as_array().and_then(|r| {
        r.iter()
            .find(|x| x["rule"] == rule && x["hold_days"] == 756)
    });
    out.push(match (nse, found) {
        (true, Some(r)) => {
            let f = |k: &str| r[k].as_f64().unwrap_or(f64::NAN);
            let worth = |x: f64| format!("₹{}", group((amount * (1.0 + x)).round()));
            Horizon {
                label: "Hold it 3 years",
                verdict: if r["passes"] == true {
                    "Hold it (a lean): shares like this beat the index fund over 3 years".into()
                } else {
                    "The index fund has done better".into()
                },
                line: format!(
                    "On NSE since 2016, {} in a typical share {} became {} after 3 years; in the NIFTY 50 index fund, {}. The share beat the fund {:.0}% of the time and lost money {:.0}% of the time; the worst 5% ended at {}.",
                    worth(0.0),
                    if rule == "any share" { "like this" } else { "rising and calm like this" },
                    worth(f("share_median")),
                    worth(f("fund_median")),
                    f("beat_fund") * 100.0,
                    f("lost_money") * 100.0,
                    worth(f("share_p5"))
                ),
            }
        }
        _ => Horizon {
            label: "Hold it 3 years",
            verdict: "Not tested on this market".into(),
            line: "The 3-year study covers NSE shares only; the answer below comes from its own swings.".into(),
        },
    });
    out
}

/// Indian digit grouping for a whole number of rupees: 1,23,456.
pub fn group(v: f64) -> String {
    let s = format!("{}", v as i64);
    if s.len() <= 3 {
        return s;
    }
    let (head, tail) = s.split_at(s.len() - 3);
    let mut parts: Vec<&str> = Vec::new();
    let mut h = head;
    while h.len() > 2 {
        parts.push(&h[h.len() - 2..]);
        h = &h[..h.len() - 2];
    }
    parts.push(h);
    parts.reverse();
    format!("{},{tail}", parts.join(","))
}

/// Points on which the spread's density is read when looking for its peak.
pub const PEAK_GRID: usize = 200;

/// The most probable value of a result, from its 101 percentiles: a Gaussian kernel density over
/// the 1st to 99th percentiles (each an equal share of outcomes), with Silverman's rule-of-thumb
/// bandwidth (Silverman 1986, eq. 3.31), read on `PEAK_GRID` points; the peak is the answer.
/// None for fewer than 101 percentiles.
pub fn most_likely(net: &[f64]) -> Option<f64> {
    if net.len() < 101 {
        return None;
    }
    let pts = &net[1..=99];
    let n = pts.len() as f64;
    let mean = pts.iter().sum::<f64>() / n;
    let sd = (pts.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0)).sqrt();
    let iqr = net[75] - net[25];
    let h = 0.9 * sd.min(iqr / 1.34) * n.powf(-0.2);
    if h.is_nan() || h <= 0.0 {
        return Some(net[50]);
    }
    let (lo, hi) = (net[1], net[99]);
    (0..=PEAK_GRID)
        .map(|i| lo + (hi - lo) * i as f64 / PEAK_GRID as f64)
        .map(|x| {
            (
                x,
                pts.iter()
                    .map(|p| (-0.5 * ((x - p) / h).powi(2)).exp())
                    .sum::<f64>(),
            )
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(x, _)| x)
}

/// `costs` is the instrument's round trip (`asset::costs`): NSE delivery for shares and ETFs.
pub fn pnl(row: &RangeRow, amount: f64, costs: crate::asset::Costs) -> Pnl {
    let costs = costs.on(amount);
    let net = |r: f64| amount * r - costs;
    let p = &row.percentiles;
    let at = |i: usize| p.get(i).copied().unwrap_or(0.0);
    let profit_chance = if p.is_empty() {
        0.0
    } else {
        p.iter().filter(|r| net(**r) > 0.0).count() as f64 / p.len() as f64
    };
    Pnl {
        amount,
        costs,
        low: net(at(5)),
        high: net(at(95)),
        mid_low: net(at(25)),
        mid_high: net(at(75)),
        profit_chance,
        worst_1_in_20: net(at(5)),
        dip_1_in_20: amount * row.dip_percentiles.get(5).copied().unwrap_or(0.0),
        most_likely: most_likely(&p.iter().map(|r| net(*r)).collect::<Vec<_>>())
            .unwrap_or(net(at(50))),
        median: net(at(50)),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plain {
    pub action: Action,
    /// The one line to read: what to do.
    pub headline: String,
    pub answers: Vec<Answer>,
    pub ranges: Vec<RangeRow>,
    /// Can the direction be told? With the numbers.
    pub direction: Option<String>,
    /// How the range is worked out, in one sentence.
    pub how: Option<String>,
    /// Has the holder rule paid off here?
    pub track_record: Option<String>,
    /// Itô's volatility drag in one sentence.
    #[serde(default)]
    pub drag: Option<String>,
}

/// A share as a whole percentage ("62%"). The owner found natural frequencies ("62 in 100")
/// unclear (30 Nov 2026), so every sentence says the percentage and what it counts.
pub fn pct_of(p: f64) -> String {
    format!("{}%", (p * 100.0).round() as i64)
}

fn signed_pct(x: f64) -> String {
    format!(
        "{}{:.0}%",
        if x >= 0.0 { "+" } else { "−" },
        (x * 100.0).abs()
    )
}

fn horizon_label(days: usize) -> String {
    match days {
        1 => "1 day".into(),
        3 => "3 days".into(),
        5 => "1 week".into(),
        10 => "2 weeks".into(),
        21 => "1 month".into(),
        63 => "3 months".into(),
        d => format!("{d} trading days"),
    }
}

/// "Buy monthly (SIP)" → "buy monthly (SIP)": only the first letter changes.
impl Plain {
    /// One answer for a holder per page (0.32): when the lean is Avoid, its tested advice (sell
    /// or trim: falling NSE shares trailed the average share) replaces the swing-based "keep it",
    /// in the answer and in the headline.
    pub fn holder_follows_avoid(&mut self, why: String) {
        if let Some(a) = self
            .answers
            .iter_mut()
            .find(|a| a.question == "If you own it")
        {
            let old = format!("If you own it: {}", lower_first(&a.verdict));
            a.verdict = "Sell or trim".into();
            a.why = why;
            self.headline = self.headline.replace(&old, "If you own it: sell or trim");
        }
    }
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_lowercase().chain(c).collect())
}

/// Readable name of an index the long-run growth is borrowed from.
fn index_name(symbol: &str) -> &str {
    match symbol {
        "^NSEI" => "NIFTY 50",
        "^BSESN" => "SENSEX",
        "^GSPC" => "S&P 500",
        "^NDX" => "Nasdaq 100",
        s => s,
    }
}

/// Share of the long-run outcomes (log growth over `lr.years`) that beat a deposit at `rate`.
pub fn beat_chance(lr: &LongRun, rate: f64) -> Option<f64> {
    if lr.resampled.is_empty() {
        return None;
    }
    let hurdle = lr.years as f64 * rate.ln_1p();
    Some(lr.resampled.iter().filter(|x| **x > hurdle).count() as f64 / lr.resampled.len() as f64)
}

/// The holder rule the track record replays: hold min(1, usual swing ÷ today's swing).
pub fn keep_share(report: &AnalysisReport) -> Option<(f64, f64)> {
    let (now, usual) = (
        report.volatility.ewma_annual,
        report.distribution.vol_annual,
    );
    (now > 0.0 && usual > 0.0).then(|| ((usual / now).min(1.0), now / usual))
}

/// What 10 years of NSE's own prices say about short trades (scripts/research/quant_study.py and
/// news_next_day.py, 28 Nov 2026). Kept in one place so every short-term answer says the same.
pub const SHORT_TERM_EVIDENCE: &str = "No tested rule beat trading costs here, from 1 day to 3 months. Across the NIFTY 50 over 10 years, buying at the open and selling at the close lost 0.17% a trade after costs. The best signal (buying stocks that opened lower) paid in 2019-21 but has earned less than its costs since 2022. News, read by Gemini or the built-in reader, predicted nothing about the next day.";

/// The holder rule's no-trade band (0.33, `bin/holder_band`, written down beforehand): on 1,361
/// NSE shares 2016–26 a 30-point band kept more of the worst-fall saving than trading every week
/// (+3.6 against +2.7 points) at the same Sharpe, with 1 change a year instead of 21.
pub const HOLD_BAND: f64 = 0.30;
/// Above this share of the usual amount, "trim" is inside the band: say "keep".
pub const KEEP_ABOVE: f64 = 1.0 - HOLD_BAND;
/// Fewer separate 3-year periods than this and the 3+ year answer says "too little history"
/// (#246): with 2, both beating an FD happens 1 time in 4 by chance (p = 0.25); with 3, 1 in 8.
/// Three is the least that can say anything at all, and it keeps NIFTY's 10 years (3 periods).
pub const MIN_PERIODS: usize = 3;
/// The owner's bar for a firm long-term statement, and the softer SIP tier (27 Nov 2026).
const FIRM: f64 = 0.8;
const LEAN: f64 = 0.6;

pub fn plain(report: &AnalysisReport, advice: Option<&Advice>, fd_rate: f64, kind: Kind) -> Plain {
    let fd = format!("{}%", (fd_rate * 1000.0).round() / 10.0);
    let three = report
        .long_run
        .as_ref()
        .and_then(|l| l.iter().find(|r| r.years == 3));
    let p3 = three.and_then(|t| beat_chance(t, fd_rate));

    // Buying for 3+ years.
    let (long_action, long) = match (kind, p3) {
        (Kind::Currency, _) => (
            Action::Watch,
            Answer {
                question: "Buying for 3+ years".into(),
                verdict: "Not an investment".into(),
                why: "An exchange rate has no growth of its own; it matters for what you hold abroad.".into(),
            },
        ),
        (_, None) => (
            Action::Watch,
            Answer {
                question: "Buying for 3+ years".into(),
                verdict: "Too little history to say".into(),
                why: "It needs at least a year of prices to compare with a fixed deposit.".into(),
            },
        ),
        (Kind::SingleStock, Some(p)) => (
            Action::IndexInstead,
            Answer {
                question: "Buying for 3+ years".into(),
                verdict: "Buy the index fund instead".into(),
                why: format!(
                    "One company's past growth can't be told apart from its market's ({}). So on its own it adds risk without adding expected return. Built from its own swings, it beat a {fd} FD over 3 years in {}% of simulated futures.",
                    three.map_or("the index", |t| index_name(&t.drift_from)),
                    (p * 100.0).round()
                ),
            },
        ),
        (Kind::Other, Some(_)) if three.is_some_and(|t| t.n_independent < MIN_PERIODS) => {
            let n = three.map_or(0, |t| t.n_independent);
            (
                Action::Watch,
                Answer {
                    question: "Buying for 3+ years".into(),
                    verdict: "Too little history to tell".into(),
                    why: format!(
                        "Only {n} separate 3-year {} actually happened. Even if {} beat an FD, a coin toss would do that {}% of the time, so it proves nothing yet.",
                        if n == 1 { "period" } else { "periods" },
                        if n == 1 { "it" } else { "both" },
                        if n == 1 { 50 } else { 25 },
                    ),
                },
            )
        }
        (Kind::Other, Some(p)) => {
            let (action, verdict) = if p >= FIRM {
                (Action::Buy, "Buy and hold for 3+ years")
            } else if p >= LEAN {
                (Action::Sip, "Buy monthly (SIP) for 3+ years")
            } else {
                (Action::Fd, "An FD has done as well")
            };
            let actual = three
                .filter(|t| t.n_independent > 0)
                .map(|t| match t.n_independent {
                    1 => " Only 1 separate 3-year period actually happened, so treat it as rough.".to_string(),
                    n => format!(" Only {n} separate 3-year periods actually happened, so treat it as rough."),
                })
                .unwrap_or_default();
            (
                action,
                Answer {
                    question: "Buying for 3+ years".into(),
                    verdict: verdict.into(),
                    why: format!("Built from its own past swings, it beat a {fd} FD over 3 years in {}% of futures.{actual}", (p * 100.0).round()),
                },
            )
        }
    };

    // Already own it.
    let share = keep_share(report);
    let owner = match share {
        None => Answer {
            question: "If you own it".into(),
            verdict: "Keep your usual amount".into(),
            why: "Too little history to judge its normal swings.".into(),
        },
        Some((s, ratio)) if s >= KEEP_ABOVE => Answer {
            question: "If you own it".into(),
            verdict: "Keep it all".into(),
            why: if ratio > 1.05 {
                format!(
                    "It is moving {ratio:.1}× its usual amount, but holding {:.0}% less would be a small change: on NSE, skipping changes under {:.0}% kept more of the protection with far fewer trades.",
                    (1.0 - s) * 100.0,
                    HOLD_BAND * 100.0
                )
            } else {
                format!(
                    "It is moving {ratio:.1}× its usual amount, so there is no reason to hold less."
                )
            },
        },
        Some((s, ratio)) => {
            let sell = 100.0 - (s * 20.0).round() * 5.0;
            Answer {
                question: "If you own it".into(),
                verdict: format!("Sell {sell:.0}% of it"),
                why: format!(
                    "It is swinging {ratio:.1}× its usual amount, so the same holding now risks more. Selling {sell:.0}% brings your risk back to normal: on ₹1,00,000 held, sell about ₹{}. Buy back when it calms. Holding less when it is jumpier is the rule tested below.",
                    sell as u64 * 1000
                ),
            }
        }
    };

    // Trading short term.
    let proven = advice.filter(|a| a.stance != Stance::Hold && matches!(a.basis, Basis::Proven));
    let trader = match (proven, advice.map(|a| a.basis)) {
        (Some(a), _) => Answer {
            question: "Trading in the next days".into(),
            verdict: format!(
                "{} for {}",
                if a.stance == Stance::Buy {
                    "Buy"
                } else {
                    "Sell / stay out"
                },
                a.horizon_days
                    .map_or("the rule's period".into(), horizon_label)
            ),
            why: match &a.confidence {
                Some(c) => format!(
                    "{} Right in {} of {} past calls.",
                    a.headline,
                    pct_of(c.hit_rate),
                    c.n
                ),
                None => a.headline.clone(),
            },
        },
        (None, Some(Basis::ProvenButQuiet)) => Answer {
            question: "Trading in the next days".into(),
            verdict: "Wait for the signal".into(),
            why: "A rule that has worked here has nothing to say today.".into(),
        },
        _ => Answer {
            question: "Trading in the next days".into(),
            verdict: "Don't trade it short term".into(),
            why: SHORT_TERM_EVIDENCE.into(),
        },
    };

    let (action, headline) = match (proven, share) {
        (Some(_), _) => (
            if proven.is_some_and(|a| a.stance == Stance::Buy) {
                Action::Buy
            } else {
                Action::Sell
            },
            format!("{}: {}", trader.verdict, trader.why),
        ),
        (None, Some((s, _))) if s < KEEP_ABOVE => (
            Action::Trim,
            format!(
                "If you own it: {}. Otherwise: {}.",
                lower_first(&owner.verdict),
                lower_first(&long.verdict)
            ),
        ),
        _ => (
            long_action,
            format!(
                "{}. If you own it: {}.",
                long.verdict,
                lower_first(&owner.verdict)
            ),
        ),
    };

    let checks = report
        .validation
        .as_ref()
        .map(|v| v.chance_of_gain.as_slice())
        .unwrap_or(&[]);
    let ranges = range_rows(checks);
    let month = checks
        .iter()
        .find(|c| c.horizon_days == 21)
        .or(checks.first());
    let direction = month.map(|c| {
        if c.direction_right > c.realised + 0.05 {
            format!(
                "Guessing the direction {} ahead from its past did a little better than always guessing up (right {} of the time against {}).",
                horizon_label(c.horizon_days),
                pct_of(c.direction_right),
                pct_of(c.realised)
            )
        } else {
            format!(
                "Up or down: can't be told. Guessing the direction {} ahead from its past was right {} of the time, no better than always guessing up ({}).",
                horizon_label(c.horizon_days),
                pct_of(c.direction_right),
                pct_of(c.realised)
            )
        }
    });
    let how = month.map(|c| {
        format!(
            "Worked out from every {} stretch in its history ({} of them): what the money became in each, leaving out the best 5% and the worst 5%. Checked on {} past dates without looking ahead, the range held {} of the time (the aim is 90%).",
            horizon_label(c.horizon_days).replace(' ', "-"),
            c.n_stretches,
            c.n,
            pct_of(c.range_held)
        )
    });
    let track_record = report.track_record.as_ref().map(|tr| {
        let verdict = if tr.app.worst_fall > tr.hold.worst_fall + 0.02 {
            if tr.app.sharpe >= tr.hold.sharpe - 0.01 { "It saved money in the big falls." } else { "It saved money in the big falls but cost some growth (insurance, not extra return)." }
        } else {
            "It made little difference here."
        };
        format!(
            "Holding less when it swings more than usual, since {}: the worst fall was {} instead of {} for just holding, and it grew {:.1}% a year instead of {:.1}%. {verdict}",
            tr.first.format("%b %Y"),
            signed_pct(tr.app.worst_fall),
            signed_pct(tr.hold.worst_fall),
            tr.app.growth * 100.0,
            tr.hold.growth * 100.0
        )
    });

    let vol = report.distribution.vol_annual;
    let drag = (vol > 0.0).then(|| {
        format!(
            "Its swings ({:.0}% a year) cost about {:.1}% a year of growth: a fall of 10% needs a rise of 11% to get back, so holdings that swing more need higher average returns just to keep up.",
            vol * 100.0,
            super::stochastic_models::volatility_drag(vol) * 100.0
        )
    });
    Plain {
        action,
        headline,
        answers: vec![long, owner, trader],
        ranges,
        direction,
        how,
        track_record,
        drag,
    }
}

/// One bar of the probability mountain: an outcome band in rupees after costs and how many
/// futures in 100 land in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bin {
    pub lo: f64,
    pub hi: f64,
    pub share: f64,
    /// The most likely band.
    pub peak: bool,
}

/// The spread of outcomes on `amount` after costs over one period, in `bins` equal rupee bands
/// from its 1st to 99th percentile, read from the period's percentiles (each step between two
/// percentiles holds 1 in 100 futures).
pub fn mountain(row: &RangeRow, amount: f64, bins: usize, costs: crate::asset::Costs) -> Vec<Bin> {
    let costs = costs.on(amount);
    let net: Vec<f64> = row.percentiles.iter().map(|r| amount * r - costs).collect();
    mountain_of(&net, bins)
}

/// The mountain of any result in rupees, from its 101 percentiles (0th to 100th).
pub fn mountain_of(net: &[f64], bins: usize) -> Vec<Bin> {
    if net.len() < 101 || bins == 0 {
        return Vec::new();
    }
    let (lo, hi) = (net[1], net[99]);
    let width = ((hi - lo) / bins as f64).max(1e-9);
    let mut out: Vec<Bin> = (0..bins)
        .map(|i| Bin {
            lo: lo + i as f64 * width,
            hi: lo + (i + 1) as f64 * width,
            share: 0.0,
            peak: false,
        })
        .collect();
    for w in net[1..=99].windows(2) {
        // The 1-in-100 slice between consecutive percentiles, spread over the bins it spans.
        let (a, b) = (w[0], w[1].max(w[0] + 1e-12));
        for bin in out.iter_mut() {
            let overlap = (b.min(bin.hi) - a.max(bin.lo)).max(0.0);
            bin.share += 0.01 * overlap / (b - a);
        }
    }
    if let Some(i) = (0..out.len()).max_by(|&i, &j| out[i].share.total_cmp(&out[j].share)) {
        out[i].peak = true;
    }
    out
}

/// Is a piece of the maths real on this instrument?
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Real,
    NotReal,
    TooLittleData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    /// What the maths claims, in one sentence.
    pub claim: String,
    /// How it was tested and what came out.
    pub result: String,
    pub verdict: Verdict,
}

/// Next-day news effect measured on 3 years of NIFTY 50 headlines (scripts/research/
/// news_next_day.py, 28 Nov 2026); not per instrument.
pub const NEWS_EVIDENCE: &str = "On 2,360 past headlines read by Gemini, the next day's move beyond the market was +0.002% after good news and +0.001% after bad news.";
/// Stochastic models scored against past stretches (scripts/research/stochastic_check.py).
pub const STOCHASTIC_EVIDENCE: &str = "On the NIFTY 50, over 20,000+ forecasts a period, each made without looking ahead: ranges from a smooth random walk, from today's swings and from a storms-and-calm model were all worse than past stretches from 1 day to 3 months. A model that allows sudden jumps (Merton's jump-diffusion) matched them at 3 months and held 89% of the time against 85%, so it gives the 3-month range.";
/// One-sided 5% binomial test, Bonferroni-corrected for the five periods (z of 1% one-sided).
const TOO_NARROW_Z: f64 = 2.326;

/// z of how far a "9 in 10" range's hit rate is from 0.90, given how often it was tested
/// (normal approximation to the binomial): with 31 tests, 84 in 100 is within chance; with
/// 2,000 tests, 88 in 100 is not.
fn held_z(held: f64, n: usize) -> f64 {
    (held - 0.9) / (0.9 * 0.1 / n.max(1) as f64).sqrt()
}

/// One line per claim the analysis makes, each tested out of sample on this instrument's own
/// past (or, for news, on the NIFTY 50), with a plain verdict.
pub fn scoreboard(
    report: &AnalysisReport,
    signals: Option<&super::signals::Signals>,
) -> Vec<Claim> {
    let mut out = Vec::new();
    let checks = report
        .validation
        .as_ref()
        .map(|v| v.chance_of_gain.as_slice())
        .unwrap_or(&[]);
    if checks.is_empty() {
        out.push(Claim {
            claim: "The profit-or-loss ranges hold 9 times in 10.".into(),
            result: "Fewer than 600 days of history: not tested.".into(),
            verdict: Verdict::TooLittleData,
        });
    } else {
        // Only a range that is too narrow fails: it understates the loss. Too wide only costs
        // precision, and is said in words.
        let off: Vec<String> = checks
            .iter()
            .filter(|c| held_z(c.range_held, c.n) < -TOO_NARROW_Z)
            .map(|c| {
                format!(
                    "{} (held {} of {} tests)",
                    horizon_label(c.horizon_days),
                    pct_of(c.range_held),
                    c.n
                )
            })
            .collect();
        out.push(Claim {
            claim: "The profit-or-loss ranges hold 90% of the time.".into(),
            result: format!(
                "Tested on past dates without looking ahead, they held: {}.{}",
                checks
                    .iter()
                    .map(|c| format!(
                        "{} at {}",
                        pct_of(c.range_held),
                        horizon_label(c.horizon_days)
                    ))
                    .collect::<Vec<_>>()
                    .join(", "),
                if off.is_empty() {
                    " None is narrower than chance allows, so the losses shown are not understated."
                        .to_string()
                } else {
                    format!(" Too narrow (risk understated) at {}.", off.join(", "))
                }
            ),
            verdict: if off.is_empty() {
                Verdict::Real
            } else {
                Verdict::NotReal
            },
        });
        let month = checks
            .iter()
            .find(|c| c.horizon_days == 21)
            .unwrap_or(&checks[0]);
        let better = checks.iter().any(|c| c.direction_right > c.realised + 0.05);
        out.push(Claim {
            claim: "It can tell whether the price will go up or down.".into(),
            result: format!(
                "Guessing a month ahead was right {} of the time, against {} for always saying up.",
                pct_of(month.direction_right),
                pct_of(month.realised)
            ),
            verdict: if better {
                Verdict::Real
            } else {
                Verdict::NotReal
            },
        });
        let skilled = checks
            .iter()
            .any(|c| c.skill_vs_coin > 0.0 && c.vs_coin.reject_5pct);
        out.push(Claim {
            claim: "Its chance of a gain is better than a coin toss.".into(),
            result: format!(
                "Its forecasts scored {} against a coin toss (0 means no better; a real edge needs a clearly positive score).",
                checks
                    .iter()
                    .map(|c| format!("{:+.2}", c.skill_vs_coin))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            verdict: if skilled {
                Verdict::Real
            } else {
                Verdict::NotReal
            },
        });
    }
    if let Some(v) = &report.validation {
        let earns: Vec<&str> = v
            .models
            .iter()
            .filter(|m| m.verdict.starts_with("Earns its place"))
            .map(|m| {
                if m.model == "garch_t" {
                    "The storms-and-calm model (GARCH-t)"
                } else {
                    "The recent-days model (EWMA)"
                }
            })
            .collect();
        out.push(Claim {
            claim: "A model of today's swings forecasts the next day's risk better than simply replaying the past.".into(),
            result: if earns.is_empty() {
                "Neither model of today's swings beat simply replaying the past while keeping its loss limits honest, on days it hadn't seen.".into()
            } else {
                format!("{} beat simply replaying the past, and its loss limits held, on days it hadn't seen.", earns.join(" and "))
            },
            verdict: if earns.is_empty() { Verdict::NotReal } else { Verdict::Real },
        });
    }
    match signals {
        Some(sig) => {
            let proven = sig
                .signals
                .iter()
                .filter(|s| s.tests.iter().any(|t| t.earns_place))
                .count();
            out.push(Claim {
                claim: "A timing rule beats trading costs here.".into(),
                result: format!(
                    "{proven} of {} rules passed on its own past ({} rule-and-period tests, corrected for trying them all).",
                    sig.signals.len(),
                    sig.n_tests
                ),
                verdict: if proven > 0 { Verdict::Real } else { Verdict::NotReal },
            });
        }
        None => out.push(Claim {
            claim: "A timing rule beats trading costs here.".into(),
            result: "Too little history to test the rules.".into(),
            verdict: Verdict::TooLittleData,
        }),
    }
    if let Some(tr) = &report.track_record {
        let saved = tr.app.worst_fall > tr.hold.worst_fall + 0.02;
        out.push(Claim {
            claim: "Holding less when it's jumpier saves money in big falls.".into(),
            result: format!(
                "Replayed since {}: worst fall {} instead of {} just holding.",
                tr.first.format("%b %Y"),
                signed_pct(tr.app.worst_fall),
                signed_pct(tr.hold.worst_fall)
            ),
            verdict: if saved {
                Verdict::Real
            } else {
                Verdict::NotReal
            },
        });
    }
    if let Some(c) = checks.iter().find(|c| c.model == "jump-diffusion") {
        out.push(Claim {
            claim: "A model that allows sudden jumps (Merton's jump-diffusion) gives a truer 3-month range than past stretches.".into(),
            result: format!("Here its 3-month range held in {} of {} tests. {STOCHASTIC_EVIDENCE}", pct_of(c.range_held), c.n),
            verdict: if held_z(c.range_held, c.n) < -TOO_NARROW_Z { Verdict::NotReal } else { Verdict::Real },
        });
    }
    out.push(Claim {
        claim: "Today's news says where the price goes next.".into(),
        result: NEWS_EVIDENCE.into(),
        verdict: Verdict::NotReal,
    });
    // Brownian motion's prediction for how the spread grows: the 1-day range × √time (0.19).
    match report.diffusion.as_ref().map(|d| d.sqrt_t.as_slice()) {
        Some(c) if !c.is_empty() => {
            let off: Vec<String> = c
                .iter()
                .filter(|x| held_z(x.held, x.n) < -TOO_NARROW_Z)
                .map(|x| horizon_label(x.horizon).to_string())
                .collect();
            out.push(Claim {
                claim: "Its spread grows with time like a random walk's (the 1-day range × √days).".into(),
                result: format!(
                    "Scaled from the last two years' 1-day range and checked on past stretches it hadn't seen, the 90% range held {}.{}",
                    c.iter()
                        .map(|x| format!("{} of {} stretches of {}", pct_of(x.held), x.n, horizon_label(x.horizon)))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if off.is_empty() {
                        " The random-walk rule is good enough here.".to_string()
                    } else {
                        format!(" Too narrow over {}: big moves bunch together more than a random walk allows.", off.join(" and "))
                    }
                ),
                verdict: if off.is_empty() { Verdict::Real } else { Verdict::NotReal },
            });
        }
        _ => out.push(Claim {
            claim: "Its spread grows with time like a random walk's (the 1-day range × √days)."
                .into(),
            result: "Too little history to check on past stretches.".into(),
            verdict: Verdict::TooLittleData,
        }),
    }
    // Extreme value theory's 1-in-100-day loss, checked like the other loss limits (0.19).
    let claim = "Its 1-in-100-day loss limit holds (extreme value theory).";
    match report.tails.as_ref().and_then(|t| t.backtest_evt.as_ref().zip(t.backtest_hist.as_ref())) {
        Some((evt, hist)) => out.push(Claim {
            claim: claim.into(),
            result: format!(
                "Set each day from the two years before it, the limit was passed on {} days ({} of days; 1% is the aim){}. Simply replaying the past was passed on {} days ({}).",
                evt.exceptions,
                pct_of(evt.rate),
                if evt.pass { ", and not in bunches" } else { ": too often, or in bunches" },
                hist.exceptions,
                pct_of(hist.rate)
            ),
            verdict: if evt.pass { Verdict::Real } else { Verdict::NotReal },
        }),
        None => out.push(Claim {
            claim: claim.into(),
            result: "Too little history to check on past days.".into(),
            verdict: Verdict::TooLittleData,
        }),
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_avoid_lean_sets_the_holders_answer_and_headline() {
        let mut p = super::Plain {
            action: super::Action::IndexInstead,
            headline: "Buy the index fund instead. If you own it: keep it all.".into(),
            answers: vec![super::Answer {
                question: "If you own it".into(),
                verdict: "Keep it all".into(),
                why: "calm".into(),
            }],
            ranges: Vec::new(),
            direction: None,
            how: None,
            track_record: None,
            drag: None,
        };
        p.holder_follows_avoid("trailed".into());
        assert_eq!(
            p.headline,
            "Buy the index fund instead. If you own it: sell or trim."
        );
        assert_eq!(
            (p.answers[0].verdict.as_str(), p.answers[0].why.as_str()),
            ("Sell or trim", "trailed")
        );
    }

    #[test]
    fn three_horizons_answer_in_rupees_and_the_3_year_one_comes_from_the_study() {
        let pct: Vec<f64> = (0..=100).map(|i| (i as f64 - 50.0) / 1000.0).collect();
        let row = |h: usize| RangeRow {
            horizon_days: h,
            label: String::new(),
            returns: [0.0; 5],
            held: 0.9,
            n_tested: 100,
            n_stretches: 2_000,
            percentiles: pct.clone(),
            dip_percentiles: vec![0.0; 101],
            peak_percentiles: vec![],
            model: String::new(),
        };
        let costs = crate::asset::costs("RELIANCE.NS", crate::asset::AssetClass::Share);
        // A week that drifts 3% down: after costs a loss is more likely.
        let mut five = row(5);
        five.percentiles = pct.iter().map(|r| r - 0.03).collect();
        let h = horizons(
            &[five, row(21)],
            100_000.0,
            costs,
            Some(super::super::lean::Action::BuyNow),
            true,
        );
        assert_eq!(h.len(), 3);
        assert!(h[0].verdict.starts_with("Not worth it"), "{h:?}");
        assert!(h[1].verdict.starts_with("Leans buy"), "{h:?}");
        assert_eq!(h[2].label, "Hold it 3 years");
        assert!(
            h[2].line
                .starts_with("On NSE since 2016, ₹1,00,000 in a typical share rising and calm"),
            "{}",
            h[2].line
        );
        let us = horizons(&[row(5)], 10_000.0, costs, None, false);
        assert_eq!(us.last().unwrap().verdict, "Not tested on this market");
        // A Buy now lean on a US share never borrows NSE's record.
        let us = horizons(
            &[row(21)],
            10_000.0,
            costs,
            Some(super::super::lean::Action::BuyNow),
            false,
        );
        assert!(
            us[0].verdict.starts_with("No tested lean on this market"),
            "{us:?}"
        );
        assert_eq!(group(1_234_567.0), "12,34,567");
        assert_eq!(group(999.0), "999");
    }

    #[test]
    fn the_most_likely_value_is_the_peak_of_the_spread() {
        use statrs::distribution::{ContinuousCDF, LogNormal, Normal};
        let q = |f: &dyn Fn(f64) -> f64| -> Vec<f64> {
            (0..=100)
                .map(|i| f((i as f64 / 100.0).clamp(0.001, 0.999)))
                .collect()
        };
        // Symmetric: the peak is the middle.
        let normal = Normal::new(100.0, 10.0).unwrap();
        let peak = most_likely(&q(&|p| normal.inverse_cdf(p))).unwrap();
        assert!((peak - 100.0).abs() < 1.5, "{peak}");
        // Skewed right (like a share's value after years): the peak sits below the median.
        let skew = LogNormal::new(0.0, 0.5).unwrap();
        let net = q(&|p| skew.inverse_cdf(p));
        let peak = most_likely(&net).unwrap();
        assert!(
            peak < net[50] && peak > net[5],
            "peak {peak}, median {}",
            net[50]
        );
        // The true mode is exp(mu - sigma^2) = 0.78; a 99-point kernel estimate lands near it.
        assert!((peak - (-0.25f64).exp()).abs() < 0.12, "{peak}");
        assert!(most_likely(&[1.0; 50]).is_none());
    }

    use super::*;
    use crate::analysis::{AnalysisInput, analyze};
    use chrono::NaiveDate;

    fn report(vol_now_scale: f64) -> AnalysisReport {
        use rand::SeedableRng;
        let mut rng = rand_chacha::ChaCha8Rng::seed_from_u64(3);
        let n = 2600;
        let mut price = 100.0;
        let start = NaiveDate::from_ymd_opt(2015, 1, 1).unwrap();
        let prices: Vec<(NaiveDate, f64)> = (0..n)
            .map(|i| {
                let z: f64 =
                    rand_distr::Distribution::sample(&rand_distr::StandardNormal, &mut rng);
                let sd = if i > n - 40 {
                    0.01 * vol_now_scale
                } else {
                    0.01
                };
                price *= (0.0004 + sd * z).exp();
                (start + chrono::Days::new(i as u64), price)
            })
            .collect();
        analyze(&AnalysisInput {
            symbol: "TEST",
            prices: &prices,
            benchmark: None,
            horizons: &[5, 21, 63],
            n_paths: 200,
            seed: 1,
            long_run_drift_from: None,
        })
        .unwrap()
    }

    #[test]
    fn one_or_two_separate_periods_are_too_little_history_for_a_3_year_answer() {
        let mut r = report(1.0);
        let verdict = |r: &mut AnalysisReport, n: usize| {
            let three = r
                .long_run
                .as_mut()
                .unwrap()
                .iter_mut()
                .find(|l| l.years == 3)
                .unwrap();
            three.n_independent = n;
            plain(r, None, 0.07, Kind::Other).answers[0].clone()
        };
        assert_ne!(
            verdict(&mut r, MIN_PERIODS).verdict,
            "Too little history to tell"
        );
        for n in [1, 2] {
            let a = verdict(&mut r, n);
            assert_eq!(a.verdict, "Too little history to tell", "{n}");
            assert!(a.why.contains('%'), "{}", a.why);
        }
    }

    #[test]
    fn never_a_bare_hold_and_every_answer_has_a_number_or_reason() {
        let r = report(1.0);
        for kind in [Kind::SingleStock, Kind::Currency, Kind::Other] {
            let p = plain(&r, None, 0.07, kind);
            assert!(!p.headline.trim().eq_ignore_ascii_case("hold"), "{p:?}");
            assert_eq!(p.answers.len(), 3);
            assert!(
                p.answers
                    .iter()
                    .all(|a| !a.verdict.is_empty() && !a.why.is_empty())
            );
        }
        let stock = plain(&r, None, 0.07, Kind::SingleStock);
        assert_eq!(stock.action, Action::IndexInstead);
        assert_eq!(stock.answers[2].verdict, "Don't trade it short term");
        assert_eq!(stock.ranges.len(), 5);
        assert!(
            stock
                .ranges
                .iter()
                .all(|row| row.returns[0] < row.returns[4] && row.held > 0.7)
        );
        assert!(stock.direction.is_some() && stock.how.is_some() && stock.track_record.is_some());
    }

    #[test]
    fn profit_and_loss_after_costs_shrinks_with_costs_and_scales_with_the_amount() {
        let r = report(1.0);
        let p = plain(&r, None, 0.07, Kind::Other);
        assert_eq!(
            p.ranges.iter().map(|r| r.horizon_days).collect::<Vec<_>>(),
            vec![1, 3, 5, 21, 63]
        );
        assert_eq!(p.ranges[1].label, "3 days");
        let day = pnl(&p.ranges[0], 10_000.0, Default::default());
        // ₹25 of delivery costs plus the DP charge.
        assert!((day.costs - 40.93).abs() < 1e-9, "{day:?}");
        assert!(
            day.low < 0.0 && day.high > 0.0 && day.low <= day.mid_low && day.mid_high <= day.high
        );
        assert!(day.dip_1_in_20 <= 0.0);
        // Over one day, costs are a large share of the typical move: fewer than half profit.
        assert!(day.profit_chance < 0.5, "{day:?}");
        // A larger amount spreads the fixed DP charge thinner.
        let big = pnl(&p.ranges[0], 1_000_000.0, Default::default());
        assert!(big.profit_chance >= day.profit_chance);
    }

    #[test]
    fn the_scoreboard_calls_ranges_real_and_direction_not_on_a_random_walk() {
        let r = report(1.0);
        let board = scoreboard(&r, None);
        let find = |start: &str| {
            board
                .iter()
                .find(|c| c.claim.starts_with(start))
                .unwrap()
                .verdict
        };
        assert_eq!(
            find("The profit-or-loss ranges"),
            Verdict::Real,
            "{board:?}"
        );
        assert_eq!(find("It can tell whether"), Verdict::NotReal, "{board:?}");
        assert_eq!(find("A timing rule"), Verdict::TooLittleData);
        assert_eq!(find("Today's news"), Verdict::NotReal);
        assert!(board.iter().all(|c| !c.result.is_empty()));
    }

    /// Chances are said as percentages with what they count ("58% of futures"), never as natural
    /// frequencies ("58 in 100"): the owner found those unclear (30 Nov 2026).
    #[test]
    fn chances_are_percentages_not_frequencies() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/analysis");
        let banned = [
            " in 100",
            "9 in 10",
            "1 in 10",
            "1 in 20",
            "2 in 3",
            " of 100 ",
            "of 100 possible",
        ];
        let mut found = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let code = text.split("\n#[cfg(test)]").next().unwrap();
            for (i, line) in code.lines().enumerate() {
                let t = line.trim_start();
                if t.starts_with("//") {
                    continue;
                }
                // Only what is inside string literals reaches the reader.
                let quoted: String = line
                    .split('"')
                    .skip(1)
                    .step_by(2)
                    .collect::<Vec<_>>()
                    .join(" ");
                if banned.iter().any(|b| quoted.contains(b)) {
                    found.push(format!("{}:{}: {}", path.display(), i + 1, t));
                }
            }
        }
        assert!(found.is_empty(), "frequency wording:\n{}", found.join("\n"));
    }

    #[test]
    fn the_mountain_holds_the_middle_98_in_100_and_peaks_near_the_middle() {
        let r = report(1.0);
        let p = plain(&r, None, 0.07, Kind::Other);
        let m = mountain(&p.ranges[1], 10_000.0, 25, Default::default());
        assert_eq!(m.len(), 25);
        let total: f64 = m.iter().map(|b| b.share).sum();
        assert!((total - 0.98).abs() < 1e-6, "{total}");
        let peak = m.iter().position(|b| b.peak).unwrap();
        assert!(
            (8..=16).contains(&peak),
            "a random walk peaks in the middle: {peak}"
        );
        assert!(m.windows(2).all(|w| (w[0].hi - w[1].lo).abs() < 1e-6));
    }

    #[test]
    fn jumpy_holding_is_trimmed_by_the_tested_rule_and_never_raised() {
        let calm = plain(&report(0.5), None, 0.07, Kind::Other);
        assert_eq!(
            calm.answers[1].verdict, "Keep it all",
            "calm never means hold more: {calm:?}"
        );
        let stormy = plain(&report(3.0), None, 0.07, Kind::Other);
        assert_eq!(stormy.action, Action::Trim, "{stormy:?}");
        assert!(stormy.answers[1].verdict.starts_with("Sell "), "{stormy:?}");
    }
}
