//! Warnings: smoke before fire (#174, owner's choice "flag now, call later", 29 Nov 2026).
//!
//! Each detector compares a listing's latest day with its own previous `LOOKBACK` sessions using
//! robust z-scores (median and MAD, so one wild day can't hide the next). A firing is a caution
//! with its facts, never a buy or sell. Two kinds:
//! - **Unusual activity:** traded value, a move beyond its usual swing (against the market's
//!   move that day), or an overnight gap far outside its normal.
//! - **Manipulation risk:** the patterns SEBI's orders keep describing in thin shares (see
//!   METHODOLOGY): heavy volume that is barely taken as delivery (bought and sold the same day),
//!   a close pinned at its price-band limit in a thinly traded share, or a thin share suddenly
//!   trading or moving.
//!
//! `study` measures, on data the detectors weren't tuned on, whether a firing is followed by a
//! big move more often than an ordinary day (Meulbroek 1992 on pre-announcement trading;
//! Llorente et al. 2002 on volume and return dynamics). Only a detector that passes may ever
//! raise a stronger alert, and it is always shown with its hit rate.

use serde::{Deserialize, Serialize};
use statrs::distribution::{Binomial, DiscreteCDF};

use super::numeric;
use super::screen::MIN_TRADED_VALUE;

/// Sessions each day is compared with: about three months.
pub const LOOKBACK: usize = 60;
/// Days with data needed in the lookback before a detector speaks.
pub const MIN_HISTORY: usize = 40;
/// A robust z beyond this is "far outside its normal". Under a normal law |z| > 4 happens about
/// once in 15,000 days; prices have fat tails, so it fires more often, and `study` measures what
/// follows.
pub const ALERT_Z: f64 = 4.0;
/// σ ≈ 1.4826 · MAD under normality (consistent estimator).
const MAD_TO_SIGMA: f64 = 1.4826;
/// Delivery below this share of its own usual level on a volume spike: most of the volume was
/// bought and sold within the day.
pub const LOW_DELIVERY_SHARE: f64 = 0.5;
/// NSE's daily price bands for shares outside the derivatives segment: 2%, 5%, 10% or 20%
/// (NSE circulars on price bands; the band in force is set per share, so any tier is checked).
pub const PRICE_BANDS: [f64; 4] = [0.02, 0.05, 0.10, 0.20];
/// How close to a band a move must close (rounding to the tick).
pub const BAND_SLACK: f64 = 0.0025;
/// The study's horizon: a big move within this many sessions after a firing.
pub const AHEAD: usize = 5;
/// "Big" in the study: beyond this many of the listing's usual (robust) σ over `AHEAD` days.
pub const BIG_MOVE_SIGMA: f64 = 2.0;
/// A detector is proven only with at least this many firings in the test period.
pub const MIN_FIRINGS: usize = 30;
/// Family-wise error rate across the detectors (Holm 1979).
pub const FAMILY_ALPHA: f64 = 0.05;

/// One listing's trading day, as the detectors need it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Day {
    /// Exchange day index (for splitting the study by date).
    pub t: u32,
    /// Log return close to close.
    pub ret: f64,
    /// The exchange's median log return that day (the market's move).
    pub market: f64,
    /// Traded value, rupees.
    pub value: f64,
    /// Log of the open over the previous close.
    pub gap: Option<f64>,
    /// Delivered share of traded quantity, 0–100.
    pub delivery: Option<f64>,
    /// +1 closed at the day's high, −1 at its low, 0 otherwise.
    pub close_at: i8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Detector {
    VolumeSpike,
    Jump,
    Gap,
    LowDelivery,
    BandHit,
    ThinSpike,
}

impl Detector {
    pub const ALL: [Detector; 6] = [
        Detector::VolumeSpike,
        Detector::Jump,
        Detector::Gap,
        Detector::LowDelivery,
        Detector::BandHit,
        Detector::ThinSpike,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Detector::VolumeSpike => "volume far above normal",
            Detector::Jump => "a move far beyond its usual swing",
            Detector::Gap => "an overnight gap far beyond normal",
            Detector::LowDelivery => "heavy trading, little of it taken as delivery",
            Detector::BandHit => "closed at its price-band limit",
            Detector::ThinSpike => "a thinly traded share suddenly active",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    Unusual,
    Manipulation,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Flag {
    pub detector: Detector,
    pub risk: Risk,
    pub fact: String,
}

/// (median, robust σ) of a sample; None when it is too small or flat.
fn centre_scale(x: &[f64]) -> Option<(f64, f64)> {
    if x.len() < MIN_HISTORY {
        return None;
    }
    let s = numeric::sorted(x);
    let m = numeric::quantile_sorted(&s, 0.5);
    let dev = numeric::sorted(&x.iter().map(|v| (v - m).abs()).collect::<Vec<_>>());
    let sigma = MAD_TO_SIGMA * numeric::quantile_sorted(&dev, 0.5);
    (sigma > 1e-9).then_some((m, sigma))
}

fn crore(v: f64) -> String {
    if v >= 1e7 {
        format!("₹{:.1} cr", v / 1e7)
    } else {
        format!("₹{:.0} lakh", v / 1e5)
    }
}

fn pct(log: f64) -> String {
    format!("{:+.1}%", log.exp_m1() * 100.0)
}

/// The flags for the last day of `days` (oldest first), against the `LOOKBACK` days before it.
///
/// `etf`: an ETF's volume jumps when market makers create or redeem units, and arbitrage ties
/// its price to the index, so it is never called a pump (#245). `day` names the file's day
/// ("on 4 Dec"): the facts are read later, often in the next session, so never "today" (#244).
pub fn detect(days: &[Day], etf: bool, day: &str) -> Vec<Flag> {
    let Some((today, before)) = days.split_last() else {
        return Vec::new();
    };
    let past = &before[before.len().saturating_sub(LOOKBACK)..];
    let mut out = Vec::new();
    let values: Vec<f64> = past.iter().map(|d| d.value).collect();
    let usual_value = if values.is_empty() {
        0.0
    } else {
        numeric::quantile_sorted(&numeric::sorted(&values), 0.5)
    };
    let thin = usual_value < MIN_TRADED_VALUE && !etf;
    let logs: Vec<f64> = past
        .iter()
        .filter(|d| d.value > 0.0)
        .map(|d| d.value.ln())
        .collect();
    let volume_spike = today.value > 0.0
        && centre_scale(&logs).is_some_and(|(m, s)| (today.value.ln() - m) / s >= ALERT_Z);
    if volume_spike {
        out.push(Flag {
            detector: Detector::VolumeSpike,
            risk: Risk::Unusual,
            fact: format!(
                "Traded {} {day}, {:.0} times its usual {} a day.",
                crore(today.value),
                today.value / usual_value.max(1.0),
                crore(usual_value)
            ),
        });
    }
    let own: Vec<f64> = past.iter().map(|d| d.ret - d.market).collect();
    let move_today = today.ret - today.market;
    let jump = centre_scale(&own).is_some_and(|(m, s)| ((move_today - m) / s).abs() >= ALERT_Z);
    if jump {
        out.push(Flag {
            detector: Detector::Jump,
            risk: Risk::Unusual,
            fact: format!(
                "Moved {} {day} while the market moved {}: far beyond its usual daily swing.",
                pct(today.ret),
                pct(today.market)
            ),
        });
    }
    let gaps: Vec<f64> = past.iter().filter_map(|d| d.gap).collect();
    if let Some(g) = today.gap
        && centre_scale(&gaps).is_some_and(|(m, s)| ((g - m) / s).abs() >= ALERT_Z)
    {
        out.push(Flag {
            detector: Detector::Gap,
            risk: Risk::Unusual,
            fact: format!(
                "Opened {} from the previous close {day}, far outside its usual opening.",
                pct(g)
            ),
        });
    }
    let deliveries: Vec<f64> = past.iter().filter_map(|d| d.delivery).collect();
    if volume_spike
        && !etf
        && let Some(d) = today.delivery
        && deliveries.len() >= MIN_HISTORY
    {
        let usual = numeric::quantile_sorted(&numeric::sorted(&deliveries), 0.5);
        if d < LOW_DELIVERY_SHARE * usual {
            out.push(Flag {
                detector: Detector::LowDelivery,
                // In a liquid share it is a day-trading frenzy; in a thin one, the pump pattern.
                risk: if thin { Risk::Manipulation } else { Risk::Unusual },
                fact: format!(
                    "Only {d:.0}% of the volume {day} was taken as delivery, against its usual {usual:.0}%: most of it was bought and sold within the day."
                ),
            });
        }
    }
    let simple = today.ret.exp_m1();
    if let Some(band) = PRICE_BANDS.iter().find(|&&b| {
        (today.close_at > 0 && (simple - b).abs() <= BAND_SLACK)
            || (today.close_at < 0 && (simple + b).abs() <= BAND_SLACK)
    }) {
        out.push(Flag {
            detector: Detector::BandHit,
            risk: if thin {
                Risk::Manipulation
            } else {
                Risk::Unusual
            },
            fact: format!(
                "Closed {} {day} at its {:.0}% price-band limit{}.",
                if simple > 0.0 { "up" } else { "down" },
                band * 100.0,
                if thin {
                    format!(
                        ", in a share that usually trades only {} a day",
                        crore(usual_value)
                    )
                } else {
                    String::new()
                }
            ),
        });
    }
    if thin && (volume_spike || jump) && !past.is_empty() {
        out.push(Flag {
            detector: Detector::ThinSpike,
            risk: Risk::Manipulation,
            fact: format!(
                "A thinly traded share (usually {} a day) suddenly {}: the pattern of a pump. Hard to sell at a fair price if it turns.",
                crore(usual_value),
                if volume_spike { "trading heavily" } else { "moving sharply" }
            ),
        });
    }
    out
}

/// One detector's record in the study.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StudyRow {
    pub detector: Detector,
    /// Separate firings (a listing counts once per `AHEAD` days) in each half.
    pub fired_train: usize,
    pub fired_test: usize,
    /// Share of firings followed by a big move within `AHEAD` days.
    pub hit_train: f64,
    pub hit_test: f64,
    /// Share of all listing-days followed by a big move: the base rate.
    pub base_train: f64,
    pub base_test: f64,
    /// Share of test firings whose next `AHEAD` days went against the firing day's move.
    pub reversed_test: f64,
    /// One-sided binomial p of the test hits against the test base rate, and Holm-adjusted.
    pub p_test: f64,
    pub p_holm: f64,
    pub proven: bool,
}

/// Does each detector precede a big move (beyond `BIG_MOVE_SIGMA` of the listing's usual σ over
/// `AHEAD` days, market-adjusted) more often than an ordinary day? Days with `t < split` are the
/// first half, the rest the test.
pub fn study(listings: &[Vec<Day>], split: u32) -> Vec<StudyRow> {
    #[derive(Default, Clone, Copy)]
    struct Count {
        fired: usize,
        hits: usize,
        reversed: usize,
    }
    let mut counts = [[Count::default(); 2]; 6];
    let mut base = [(0usize, 0usize); 2];
    for days in listings {
        let mut last_fired = [None::<usize>; 6];
        for i in LOOKBACK..days.len().saturating_sub(AHEAD) {
            let window = &days[i - LOOKBACK..=i];
            let own: Vec<f64> = window[..LOOKBACK]
                .iter()
                .map(|d| d.ret - d.market)
                .collect();
            let Some((_, sigma)) = centre_scale(&own) else {
                continue;
            };
            let fwd: f64 = days[i + 1..=i + AHEAD]
                .iter()
                .map(|d| d.ret - d.market)
                .sum();
            let big = fwd.abs() > BIG_MOVE_SIGMA * sigma * (AHEAD as f64).sqrt();
            let half = usize::from(days[i].t >= split);
            base[half].0 += 1;
            base[half].1 += usize::from(big);
            let today = days[i].ret - days[i].market;
            for flag in detect(window, false, "") {
                let k = Detector::ALL
                    .iter()
                    .position(|d| *d == flag.detector)
                    .unwrap_or(0);
                if last_fired[k].is_some_and(|j| i - j <= AHEAD) {
                    continue;
                }
                last_fired[k] = Some(i);
                let c = &mut counts[k][half];
                c.fired += 1;
                c.hits += usize::from(big);
                c.reversed += usize::from(fwd * today < 0.0);
            }
        }
    }
    let share = |a: usize, b: usize| if b == 0 { 0.0 } else { a as f64 / b as f64 };
    let mut rows: Vec<StudyRow> = Detector::ALL
        .iter()
        .enumerate()
        .map(|(k, &detector)| {
            let [train, test] = counts[k];
            let base_test = share(base[1].1, base[1].0);
            // P(X ≥ hits) for X ~ Binomial(fired, base rate).
            let p_test = if test.fired == 0 || base_test <= 0.0 {
                1.0
            } else {
                Binomial::new(base_test.min(1.0), test.fired as u64).map_or(1.0, |b| {
                    if test.hits == 0 {
                        1.0
                    } else {
                        1.0 - b.cdf(test.hits as u64 - 1)
                    }
                })
            };
            StudyRow {
                detector,
                fired_train: train.fired,
                fired_test: test.fired,
                hit_train: share(train.hits, train.fired),
                hit_test: share(test.hits, test.fired),
                base_train: share(base[0].1, base[0].0),
                base_test,
                reversed_test: share(test.reversed, test.fired),
                p_test,
                p_holm: p_test,
                proven: false,
            }
        })
        .collect();
    // Holm's step-down: the k-th smallest p is multiplied by (m − k), never decreasing.
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| rows[a].p_test.total_cmp(&rows[b].p_test));
    let m = rows.len();
    let mut running: f64 = 0.0;
    for (rank, &i) in order.iter().enumerate() {
        running = running.max((rows[i].p_test * (m - rank) as f64).min(1.0));
        rows[i].p_holm = running;
    }
    for r in &mut rows {
        r.proven = r.p_holm < FAMILY_ALPHA
            && r.fired_test >= MIN_FIRINGS
            && r.hit_train > r.base_train
            && r.hit_test > r.base_test;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A calm liquid share: ±0.5% days, ₹50 cr a day, 60% delivery, small gaps.
    fn calm(n: usize) -> Vec<Day> {
        (0..n)
            .map(|i| Day {
                t: i as u32,
                ret: [0.005, -0.004, 0.003, -0.006, 0.002][i % 5],
                market: 0.0,
                value: 5e8 * (1.0 + 0.1 * ((i % 7) as f64 - 3.0) / 3.0),
                gap: Some([0.001, -0.002, 0.0015, -0.001][i % 4]),
                delivery: Some(55.0 + (i % 9) as f64),
                close_at: 0,
            })
            .collect()
    }

    #[test]
    fn a_calm_day_raises_nothing() {
        assert!(detect(&calm(80), false, "on 4 Dec").is_empty());
    }

    #[test]
    fn a_volume_spike_with_no_delivery_is_a_frenzy_in_a_liquid_share_and_a_risk_in_a_thin_one() {
        let mut d = calm(80);
        let last = d.last_mut().unwrap();
        last.value = 5e9;
        last.delivery = Some(8.0);
        let flags = detect(&d, false, "on 4 Dec");
        let kinds: Vec<_> = flags.iter().map(|f| f.detector).collect();
        assert_eq!(
            kinds,
            [Detector::VolumeSpike, Detector::LowDelivery],
            "{flags:?}"
        );
        assert_eq!(
            flags[1].risk,
            Risk::Unusual,
            "a liquid share: a frenzy, not a pump"
        );
        assert!(flags[0].fact.contains("10 times"), "{}", flags[0].fact);
        let mut thin: Vec<Day> = calm(80)
            .into_iter()
            .map(|x| Day {
                value: x.value / 500.0,
                ..x
            })
            .collect();
        let last = thin.last_mut().unwrap();
        last.value = 1e7;
        last.delivery = Some(8.0);
        let low = detect(&thin, false, "on 4 Dec")
            .into_iter()
            .find(|f| f.detector == Detector::LowDelivery)
            .unwrap();
        assert_eq!(low.risk, Risk::Manipulation);
    }

    #[test]
    fn a_jump_counts_against_the_market_and_a_band_close_is_recognised() {
        let mut d = calm(80);
        // The whole market fell 6%: the share falling 6% with it is not unusual.
        let last = d.last_mut().unwrap();
        (last.ret, last.market) = (-0.06, -0.06);
        assert!(detect(&d, false, "on 4 Dec").is_empty());
        // Up 10% (log), pinned at the high, alone.
        let last = d.last_mut().unwrap();
        (last.ret, last.market, last.close_at) = (1.10f64.ln(), 0.0, 1);
        let kinds: Vec<_> = detect(&d, false, "on 4 Dec")
            .iter()
            .map(|f| f.detector)
            .collect();
        assert_eq!(kinds, [Detector::Jump, Detector::BandHit]);
    }

    #[test]
    fn a_thin_share_that_spikes_is_a_pump_risk() {
        let mut d: Vec<Day> = calm(80)
            .into_iter()
            .map(|x| Day {
                value: x.value / 500.0,
                ..x
            })
            .collect();
        let last = d.last_mut().unwrap();
        (last.ret, last.value, last.close_at) = (1.05f64.ln(), 2e7, 1);
        let flags = detect(&d, false, "on 4 Dec");
        let kinds: Vec<_> = flags.iter().map(|f| f.detector).collect();
        assert!(kinds.contains(&Detector::ThinSpike), "{flags:?}");
        let band = flags
            .iter()
            .find(|f| f.detector == Detector::BandHit)
            .unwrap();
        assert_eq!(band.risk, Risk::Manipulation, "a thin share at its band");
        assert!(flags.iter().all(|f| !f.fact.contains("today")), "{flags:?}");
        assert!(
            flags.iter().any(|f| f.fact.contains("on 4 Dec")),
            "{flags:?}"
        );
        // The same day in an ETF: unusual, never a pump (#245).
        let etf = detect(&d, true, "on 4 Dec");
        assert!(!etf.is_empty());
        assert!(
            etf.iter()
                .all(|f| f.risk == Risk::Unusual && f.detector != Detector::ThinSpike),
            "{etf:?}"
        );
    }

    #[test]
    fn the_study_finds_a_planted_effect_and_not_a_fake_one() {
        // 300 listings × 500 days. Every 50th day a volume spike; in the planted world a big
        // move follows within the week, in the null world nothing does.
        let world = |planted: bool| -> Vec<Vec<Day>> {
            (0..300)
                .map(|s| {
                    let mut d = calm(500);
                    for (i, day) in d.iter_mut().enumerate() {
                        // Some ordinary noise so big moves happen at a base rate.
                        if (i * 7 + s * 13) % 97 == 0 {
                            day.ret += 0.04;
                        }
                        if i % 50 == 25 + s % 5 {
                            day.value *= 30.0;
                        }
                        if planted && i % 50 == 27 + s % 5 {
                            day.ret -= 0.08;
                        }
                    }
                    d
                })
                .collect()
        };
        let row = |rows: &[StudyRow]| {
            rows.iter()
                .find(|r| r.detector == Detector::VolumeSpike)
                .unwrap()
                .clone()
        };
        let real = row(&study(&world(true), 250));
        assert!(real.proven, "{real:?}");
        assert!(real.hit_test > 0.9 && real.base_test < 0.2, "{real:?}");
        let fake = row(&study(&world(false), 250));
        assert!(!fake.proven, "{fake:?}");
        assert!(fake.fired_test >= MIN_FIRINGS, "{fake:?}");
    }
}
