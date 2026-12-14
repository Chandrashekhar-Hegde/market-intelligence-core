//! Today's news and market moves, turned into one stance per share (owner decision, 5 Dec 2026:
//! news changes the action both ways, labelled "no track record yet").
//!
//! Three parts, each +1, −1 or 0:
//! 1. **Company news**: the headlines naming it, read and voted (`news_reader::news_vote`).
//! 2. **Market news**: the desk's lean on each asset (banks, metals, crude, ...) times how much
//!    this share moves with that asset beyond its market (`exposure::exposures`).
//! 3. **Moves it hasn't caught up with**: for an Indian share, what copper, crude, the rupee and
//!    Wall Street did since its last close, times its next-day beta to them. It counts only when
//!    the expected move reaches one typical day of the share.
//!
//! Parts that agree give the stance. Parts that disagree give none, and the words say so.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use gm_domain::analysis::{
    exposure::{EXPOSURE_DAYS, Exposure, MIN_TIE_BETA, exposures},
    lean::Driver,
    macro_news::ASSETS,
    news_reader::NewsVote,
};
use serde::Serialize;

use crate::{AppState, DeskRead};

/// How long fetched asset prices and the desk reading are reused.
const FACTOR_TTL: Duration = Duration::from_secs(15 * 60);
const CONTEXT_TTL: Duration = Duration::from_secs(60);

type Closes = BTreeMap<NaiveDate, f64>;

/// The desk's assets' daily closes (two years), plus NIFTY 50 as India's market.
pub struct Factors {
    nifty: Closes,
    /// (asset, label, symbol, closes)
    assets: Vec<(&'static str, &'static str, &'static str, Closes)>,
}

/// Prices and the desk reading, shared by every share in one pass.
pub struct Context {
    pub factors: Arc<Factors>,
    pub desk: Arc<DeskRead>,
    /// NSE is in its session: overnight moves elsewhere are then already in the price (0.26).
    pub in_session: bool,
}

/// 09:15–15:30 IST on the clock now.
fn nse_session_now() -> bool {
    let t = (chrono::Utc::now() + chrono::Duration::minutes(330)).time();
    t >= chrono::NaiveTime::from_hms_opt(9, 15, 0).expect("time")
        && t < chrono::NaiveTime::from_hms_opt(15, 30, 0).expect("time")
}

pub type Cache = Arc<std::sync::Mutex<Option<(Instant, Arc<Context>)>>>;
type Overlay = Arc<std::sync::Mutex<Option<(Instant, Arc<HashMap<String, NewsLean>>)>>>;
type TieCache = Arc<std::sync::Mutex<Option<(NaiveDate, Arc<HashMap<String, Vec<Tie>>>)>>>;
type FactorCache = Arc<std::sync::Mutex<Option<(Instant, Arc<Factors>)>>>;

#[derive(Default, Clone)]
pub struct Caches {
    context: Cache,
    factors: FactorCache,
    /// Per NSE listing: the lean as news changed it (only listings whose stance isn't 0).
    overlay: Overlay,
    /// Per NSE listing, its ties, for the store's latest day.
    nse_ties: TieCache,
}

/// Per NSE listing (symbol without suffix), the lean wherever today's news changed it. Ties are
/// worked out once per NSE day; the news is read again every minute.
pub async fn nse_overlay(state: &AppState) -> Arc<HashMap<String, NewsLean>> {
    if let Some((at, m)) = state.news_moves.overlay.lock().expect("overlay").as_ref()
        && at.elapsed() < CONTEXT_TTL
    {
        return m.clone();
    }
    let ctx = context(state).await;
    let company = crate::today::company_news(state).await;
    let shared = state.exchange.clone();
    let tie_cache = state.news_moves.nse_ties.clone();
    let map = tokio::task::spawn_blocking(move || {
        let guard = shared.read().expect("exchange lock");
        let (store, screened) = &*guard;
        let dated = |pts: &[crate::exchange::Point]| -> Vec<(NaiveDate, f64)> {
            pts.iter()
                .zip(crate::exchange::closes_of(pts))
                .filter_map(|(p, c)| Some((*store.days.get(p.0 as usize)?, c)))
                .collect()
        };
        let last = store.days.iter().max().copied().unwrap_or_default();
        let cached = tie_cache
            .lock()
            .expect("ties")
            .as_ref()
            .filter(|(d, _)| *d == last)
            .map(|(_, t)| t.clone());
        let ties = cached.unwrap_or_else(|| {
            let t: Arc<HashMap<String, Vec<Tie>>> = Arc::new(
                screened
                    .iter()
                    .filter_map(|s| {
                        let pts = store.series.get(&s.symbol)?;
                        let ties = ties_for(&ctx.factors, &format!("{}.NS", s.symbol), &dated(pts));
                        (!ties.is_empty()).then(|| (s.symbol.clone(), ties))
                    })
                    .collect(),
            );
            *tie_cache.lock().expect("ties") = Some((last, t.clone()));
            t
        });
        let out = HashMap::new();
        let mut flips = Vec::new();
        for s in screened {
            let sym = format!("{}.NS", s.symbol);
            let news = company.get(&sym);
            let Some(t) = ties
                .get(&s.symbol)
                .cloned()
                .or_else(|| news.map(|_| Vec::new()))
            else {
                continue;
            };
            let Some(pts) = store.series.get(&s.symbol) else {
                continue;
            };
            let closes = dated(pts);
            let name = store
                .names
                .get(&s.symbol)
                .map_or(s.symbol.as_str(), String::as_str);
            let nm = judge(
                &ctx,
                name,
                &closes,
                t,
                news.map(|(v, _, st)| (v, st.as_ref())),
            );
            if nm.stance == 0 {
                continue;
            }
            // News is context only (owner, 14 Dec 2026): the lean stays as it is, but where the
            // old rule would have held a Buy now back, the hold-back is still recorded and
            // scored (Calibration → news flips), so its record keeps growing.
            let raw: Vec<f64> = closes.iter().map(|c| c.1).collect();
            if gm_domain::analysis::lean::news_would_hold_back(&raw, nm.stance) {
                flips.push((
                    sym.clone(),
                    gm_domain::analysis::lean::Action::Wait,
                    nm.stance,
                    nm.driver.clone(),
                ));
            }
        }
        (out, flips)
    })
    .await
    .unwrap_or_default();
    let (map, flips) = map;
    for (sym, action, stance, driver) in flips {
        let lean = serde_json::json!({"news_driven": true, "action": action, "driver": driver});
        remember(state, &sym, &lean, stance);
    }
    let map = Arc::new(map);
    *state.news_moves.overlay.lock().expect("overlay") = Some((Instant::now(), map.clone()));
    map
}

async fn factors(state: &AppState) -> Arc<Factors> {
    if let Some((at, f)) = state.news_moves.factors.lock().expect("factors").as_ref()
        && at.elapsed() < FACTOR_TTL
    {
        return f.clone();
    }
    let closes = |symbol: &'static str| {
        let yahoo = state.yahoo.clone();
        async move {
            yahoo
                .chart(symbol, "2y")
                .await
                .map(|c| {
                    c.bars
                        .iter()
                        .map(|b| (b.date, b.adjusted_close()))
                        .filter(|(_, c)| c.is_finite() && *c > 0.0)
                        .collect::<Closes>()
                })
                .unwrap_or_default()
        }
    };
    let (nifty, assets) = tokio::join!(
        closes("^NSEI"),
        futures_util::future::join_all(
            ASSETS
                .iter()
                .map(|&(a, l, s)| async move { (a, l, s, closes(s).await) })
        )
    );
    let f = Arc::new(Factors { nifty, assets });
    *state.news_moves.factors.lock().expect("factors") = Some((Instant::now(), f.clone()));
    f
}

pub async fn context(state: &AppState) -> Arc<Context> {
    if let Some((at, c)) = state.news_moves.context.lock().expect("context").as_ref()
        && at.elapsed() < CONTEXT_TTL
    {
        return c.clone();
    }
    let (factors, desk) = tokio::join!(factors(state), crate::desk_read(state));
    let c = Arc::new(Context {
        factors,
        desk: Arc::new(desk),
        in_session: nse_session_now(),
    });
    *state.news_moves.context.lock().expect("context") = Some((Instant::now(), c.clone()));
    c
}

#[derive(Debug, Clone, Serialize)]
pub struct Part {
    pub source: &'static str,
    pub stance: i8,
    pub words: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tie {
    pub asset: &'static str,
    pub label: &'static str,
    pub beta: f64,
    /// Next-day tie (the asset trades after India closes).
    pub next_day: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct NewsMove {
    /// +1 news and moves favour buying, −1 against, 0 quiet or mixed.
    pub stance: i8,
    pub driver: Option<Driver>,
    pub parts: Vec<Part>,
    /// What the share is measurably tied to, beyond its market.
    pub ties: Vec<Tie>,
}

/// What the lean became once news was counted, for Explore's lists.
#[derive(Debug, Clone, Serialize)]
pub struct NewsLean {
    pub action: gm_domain::analysis::lean::Action,
    pub news_driven: bool,
    pub driver: Option<Driver>,
}

/// Keeps a news-driven lean in `news_flips.jsonl` (once per listing, action and day), so the
/// calibration can score it later.
pub fn remember(state: &AppState, symbol: &str, lean: &serde_json::Value, stance: i8) {
    let (Some(rec), true) = (&state.recorder, lean["news_driven"] == true) else {
        return;
    };
    let Ok(action) = serde_json::from_value(lean["action"].clone()) else {
        return;
    };
    let flip = crate::recorder::Flip {
        at: chrono::Utc::now(),
        symbol: symbol.to_string(),
        action,
        stance,
        driver: lean["driver"]["words"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    };
    if let Err(e) = rec.record_flip(&flip) {
        tracing::warn!(error = %e, "cannot record a news-driven lean");
    }
}

/// Indian listings and indices answer to NIFTY 50; everything else to the S&P 500.
pub(crate) fn indian(symbol: &str) -> bool {
    symbol.ends_with(".NS")
        || symbol.ends_with(".BO")
        || symbol.starts_with("^NSE")
        || symbol.starts_with("^CNX")
        || symbol == "^BSESN"
}

/// Trades while India is closed (US hours or round the clock), so it leads Indian shares.
fn after_hours(symbol: &str) -> bool {
    symbol.contains('=') || symbol == "^GSPC" || symbol == "^NDX"
}

/// The close on the latest day before `d` (strictly) or at/before it.
fn before(c: &Closes, d: NaiveDate) -> Option<f64> {
    c.range(..d).next_back().map(|(_, v)| *v)
}
fn at(c: &Closes, d: NaiveDate) -> Option<f64> {
    c.range(..=d).next_back().map(|(_, v)| *v)
}

/// Daily log returns of dated closes: (previous day, day, return).
fn day_returns(closes: &[(NaiveDate, f64)]) -> Vec<(NaiveDate, NaiveDate, f64)> {
    closes
        .windows(2)
        .filter(|w| w[0].1 > 0.0 && w[1].1 > 0.0)
        .map(|w| (w[0].0, w[1].0, (w[1].1 / w[0].1).ln()))
        .collect()
}

/// The stance for one share. `closes`: its dated daily closes, oldest first.
pub fn for_share(
    ctx: &Context,
    symbol: &str,
    name: &str,
    closes: &[(NaiveDate, f64)],
    company: Option<(&NewsVote, Option<&gm_integrations::news::Story>)>,
) -> NewsMove {
    let ties = ties_for(&ctx.factors, symbol, closes);
    judge(ctx, name, closes, ties, company)
}

/// What the share moves with beyond its market, measured on its last two years. Changes only
/// with a new close, so Explore works it out once a day per listing.
pub fn ties_for(f: &Factors, symbol: &str, closes: &[(NaiveDate, f64)]) -> Vec<Tie> {
    let ind = indian(symbol);
    let market: &Closes = if ind {
        &f.nifty
    } else {
        f.assets
            .iter()
            .find(|a| a.0 == "us")
            .map(|a| &a.3)
            .unwrap_or(&f.nifty)
    };
    let market_symbol = if ind { "^NSEI" } else { "^GSPC" };
    // Aligned daily log returns: the share, its market, and each asset (the day before for an
    // asset that trades while India is closed).
    let days = day_returns(&closes[closes.len().saturating_sub(EXPOSURE_DAYS + 1)..]);
    let ret = |c: &Closes, d0: NaiveDate, d1: NaiveDate, lag: bool| -> Option<f64> {
        let (a, b) = if lag {
            (before(c, d0)?, before(c, d1)?)
        } else {
            (at(c, d0)?, at(c, d1)?)
        };
        Some((b / a).ln())
    };
    let mut ties = Vec::new();
    for (asset, label, sym, c) in &f.assets {
        if *sym == market_symbol || *sym == symbol || c.len() < 2 {
            continue;
        }
        let lag = ind && after_hours(sym);
        let (mut s, mut m, mut x) = (Vec::new(), Vec::new(), Vec::new());
        for &(d0, d1, r) in &days {
            if let (Some(mr), Some(xr)) = (ret(market, d0, d1, false), ret(c, d0, d1, lag))
                && mr.is_finite()
                && xr.is_finite()
            {
                s.push(r);
                m.push(mr);
                x.push(xr);
            }
        }
        if let Some(Exposure { beta, .. }) = exposures(&s, &m, &[(asset, x.as_slice())])
            .into_iter()
            .next()
        {
            ties.push(Tie {
                asset,
                label,
                beta,
                next_day: lag,
            });
        }
    }
    ties
}

/// The stance from company news, market news through `ties`, and moves since the last close.
pub fn judge(
    ctx: &Context,
    name: &str,
    closes: &[(NaiveDate, f64)],
    ties: Vec<Tie>,
    company: Option<(&NewsVote, Option<&gm_integrations::news::Story>)>,
) -> NewsMove {
    let mut parts = Vec::new();
    if let Some((vote, story)) = company
        && vote.stance != 0
    {
        parts.push(Part {
            source: "company news",
            stance: vote.stance,
            words: match story {
                Some(s) => format!("\"{}\" ({}).", s.title, s.publisher),
                None => "Today's headlines about it".into(),
            },
            url: story.map(|s| s.url.clone()),
        });
    }
    let f = &ctx.factors;
    // Market news: the desk's leans, only through strong ties (the share moves at least half as
    // much as the asset beyond its market). Small cross-sector betas are not a channel: summing
    // them let one headline about carmakers move 471 IT and pharma shares (5 Dec 2026).
    let desk = &ctx.desk;
    let through: Vec<(f64, &Tie, &gm_domain::analysis::macro_news::AssetLean)> = ties
        .iter()
        // Same-sign ties only (0.26): a share that moves against an asset beyond the market is
        // usually the other side of a sector rotation, not a channel (an IT share "−1.2× banks"
        // came from regressing on NIFTY and banks together, ROADMAP 22c).
        .filter(|t| t.beta >= MIN_TIE_BETA)
        .filter_map(|t| {
            let l = desk
                .leans
                .iter()
                .find(|l| l.asset == t.asset && l.lean != 0)?;
            Some((f64::from(l.lean) * t.beta.signum(), t, l))
        })
        .collect();
    let ups = through.iter().any(|x| x.0 > 0.0);
    let downs = through.iter().any(|x| x.0 < 0.0);
    if ups != downs
        && let Some((sign, t, l)) = through.iter().max_by(|a, b| {
            (a.2.score * a.1.beta)
                .abs()
                .total_cmp(&(b.2.score * b.1.beta).abs())
        })
    {
        let story = l.drivers.first().and_then(|&i| desk.stories.get(i));
        let way = if l.lean > 0 { "up" } else { "down" };
        parts.push(Part {
            source: "market news",
            stance: *sign as i8,
            words: format!(
                "{}Today's market news points {way} for {}; {name} usually moves {:.1}× as much as them, beyond the market.",
                story.map_or(String::new(), |s| format!("\"{}\" ({}). ", s.title, s.publisher)),
                t.label,
                t.beta,
            ),
            url: story.map(|s| s.url.clone()),
        });
    }
    // Moves since its last close in the assets that lead it: only before NSE opens. Once the
    // session starts, the open has priced them in (0.26).
    if let (false, Some(&(last, _))) = (ctx.in_session, closes.last()) {
        let typical = {
            let days = day_returns(&closes[closes.len().saturating_sub(251)..]);
            let r: Vec<f64> = days.iter().map(|d| d.2).collect();
            let m = r.iter().sum::<f64>() / r.len().max(1) as f64;
            (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / r.len().max(2) as f64).sqrt()
        };
        let pending: Vec<(f64, f64, &Tie)> = ties
            .iter()
            .filter(|t| t.next_day)
            .filter_map(|t| {
                let c = &f.assets.iter().find(|a| a.0 == t.asset)?.3;
                let since = (c.values().next_back()? / before(c, last)?).ln();
                Some((t.beta * since, since, t))
            })
            .collect();
        let expected: f64 = pending.iter().map(|p| p.0).sum();
        if typical > 0.0
            && expected.abs() >= typical
            && let Some((_, since, t)) = pending
                .iter()
                .filter(|p| p.0.signum() == expected.signum())
                .max_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
        {
            parts.push(Part {
                source: "market moves",
                stance: expected.signum() as i8,
                words: format!(
                    "{} {} {:.1}% since {name}'s last close. {name} usually follows {:.2}× the next day, so expect about {:+.1}% beyond the market (a typical day is ±{:.1}%).",
                    t.label,
                    if *since > 0.0 { "rose" } else { "fell" },
                    since.abs() * 100.0,
                    t.beta,
                    expected * 100.0,
                    typical * 100.0,
                ),
                url: None,
            });
        }
    }
    let up = parts.iter().any(|p| p.stance > 0);
    let down = parts.iter().any(|p| p.stance < 0);
    let (stance, driver) = match (up, down) {
        (true, true) => (
            0,
            Some(Driver {
                words: "Today's news points both ways, so it doesn't change the answer.".into(),
                url: None,
            }),
        ),
        (false, false) => (0, None),
        _ => {
            let p = &parts[0];
            (
                p.stance,
                Some(Driver {
                    words: p.words.clone(),
                    url: p.url.clone(),
                }),
            )
        }
    };
    NewsMove {
        stance,
        driver,
        parts,
        ties,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context(
        assets: Vec<(&'static str, &'static str, &'static str, Closes)>,
        nifty: Closes,
        desk: DeskRead,
    ) -> Context {
        Context {
            factors: Arc::new(Factors { nifty, assets }),
            desk: Arc::new(desk),
            in_session: false,
        }
    }
    use gm_domain::analysis::macro_news::AssetLean;

    fn walk(rets: &[f64], days: &[NaiveDate]) -> Vec<(NaiveDate, f64)> {
        let mut p = 100.0;
        days.iter()
            .zip(rets)
            .map(|(d, r)| {
                p *= r.exp();
                (*d, p)
            })
            .collect()
    }

    fn story(title: &str) -> gm_integrations::news::Story {
        gm_integrations::news::Story {
            title: title.into(),
            url: "https://www.rbi.org.in/x".into(),
            publisher: "RBI press releases".into(),
            source: "RBI press releases".into(),
            seen_at: chrono::Utc::now(),
            summary: None,
        }
    }

    /// A bank share follows its sector beyond the market; a metal maker follows copper the day
    /// after. RBI news that lifts banks buys the first; copper's overnight fall sells the second.
    #[test]
    fn market_news_and_overnight_moves_reach_the_shares_tied_to_them() {
        // A fixed-seed generator (gm-api has no rand): uniform noise with a 1% daily spread.
        let mut state = 3u64;
        let mut z = move || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.0346
        };
        let n: usize = 600;
        let start = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let days: Vec<NaiveDate> = (0..n)
            .map(|i| start + chrono::Days::new(i as u64))
            .collect();
        let mkt: Vec<f64> = (0..n).map(|_| z()).collect();
        let bank: Vec<f64> = (0..n).map(|_| z()).collect();
        let mut copper: Vec<f64> = (0..n).map(|_| z() * 1.5).collect();
        let hdfc: Vec<f64> = (0..n).map(|i| mkt[i] + 0.9 * bank[i] + z() * 0.5).collect();
        // Follows copper's previous day.
        let hind: Vec<f64> = (0..n)
            .map(|i| mkt[i] + if i > 0 { 0.6 * copper[i - 1] } else { 0.0 } + z() * 0.5)
            .collect();
        // Copper trades on after the shares' last close and falls 6%.
        copper.push(-0.06);
        let mut copper_days = days.clone();
        copper_days.push(*days.last().unwrap() + chrono::Days::new(1));
        let closes = |c: Vec<(NaiveDate, f64)>| c.into_iter().collect::<Closes>();
        let shares_days = &days;
        let assets = vec![
            (
                "banks",
                "Indian banks",
                "^NSEBANK",
                closes(walk(&bank, shares_days)),
            ),
            (
                "copper",
                "Copper (US$, COMEX)",
                "HG=F",
                closes(walk(&copper, &copper_days)),
            ),
        ];
        let desk = DeskRead {
            sources: vec![],
            stories: vec![story("RBI raises repo rate by 50 bps to 6%")],
            readings: vec![],
            leans: vec![AssetLean {
                asset: "banks",
                label: "Indian banks",
                symbol: "^NSEBANK",
                score: 0.5,
                lean: 1,
                drivers: vec![0],
            }],
            built: chrono::Utc::now(),
            n_model: 0,
        };
        let ctx = test_context(assets, closes(walk(&mkt, shares_days)), desk);

        let bank_share = for_share(
            &ctx,
            "HDFCBANK.NS",
            "HDFC Bank",
            &walk(&hdfc, shares_days),
            None,
        );
        assert!(
            bank_share
                .ties
                .iter()
                .any(|t| t.asset == "banks" && !t.next_day),
            "{bank_share:?}"
        );
        assert_eq!(bank_share.stance, 1, "{bank_share:?}");
        let d = bank_share.driver.unwrap();
        assert!(
            d.words.contains("RBI raises repo rate") && d.url.is_some(),
            "{}",
            d.words
        );

        let metal = for_share(
            &ctx,
            "HINDALCO.NS",
            "Hindalco",
            &walk(&hind, shares_days),
            None,
        );
        let tie = metal
            .ties
            .iter()
            .find(|t| t.asset == "copper")
            .expect("copper tie");
        assert!(tie.next_day && (tie.beta - 0.6).abs() < 0.15, "{tie:?}");
        assert_eq!(metal.stance, -1, "{metal:?}");
        let w = metal.driver.unwrap().words;
        assert!(
            w.starts_with("Copper") && w.contains(" fell ") && w.contains("Hindalco"),
            "{w}"
        );

        // A small cross-sector tie carries no news (production, 5 Dec 2026: one headline moved
        // 471 shares through betas of −0.1 to −0.3).
        let weak = Tie {
            asset: "banks",
            label: "Indian banks",
            beta: -0.3,
            next_day: false,
        };
        let it = judge(&ctx, "Infosys", &walk(&mkt, shares_days), vec![weak], None);
        assert_eq!(it.stance, 0, "{it:?}");

        // Company news against the market news: no stance, and the words say why.
        let vote = NewsVote {
            score: -1.0,
            stance: -1,
            n_stories: 1,
            drivers: vec![0],
        };
        let mixed = for_share(
            &ctx,
            "HDFCBANK.NS",
            "HDFC Bank",
            &walk(&hdfc, shares_days),
            Some((&vote, None)),
        );
        assert_eq!(mixed.stance, 0);
        assert!(mixed.driver.unwrap().words.contains("both ways"));
    }
}
