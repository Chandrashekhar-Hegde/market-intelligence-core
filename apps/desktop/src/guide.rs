//! How it works: what each screen does, where the data comes from, what is stored, how far to
//! trust each number, and a glossary. Formulas and sources are in docs/METHODOLOGY.md.
use gm_domain::analysis::lean::{Action as LeanAction, State, Vote};
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, Div, FontWeight, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div,
};

use crate::{tokens, ui};

/// The NSE study of the lean (`bin/lean_study`, liquid NSE shares at each month's start since
/// 2016, corrected for unadjusted splits in 0.27): the share of months that rose more than costs,
/// and the average month after costs. Wait is every share that is neither Buy now nor Avoid, from
/// the study's totals.
pub(crate) const LEAN_STUDY: [(Option<LeanAction>, f64, f64); 4] = [
    (Some(LeanAction::BuyNow), 0.509, 0.0182),
    (Some(LeanAction::Wait), 0.484, 0.0105),
    (Some(LeanAction::Avoid), 0.482, 0.0056),
    (None, 0.491, 0.0114),
];

/// "How to read a lean", drawn with the same pieces the screens use.
fn how_to_read_a_lean(cx: &App) -> Div {
    let muted = cx.theme().muted_foreground;
    let badge = |a, proven, words: &'static str| {
        v_flex()
            .w(tokens::TILE_W)
            .gap_1()
            .child(div().child(ui::lean_badge(a, proven, cx)))
            .child(div().text_sm().text_color(muted).child(words))
    };
    let vote = |name: &str, state, words: &str, means: &'static str| {
        h_flex()
            .gap_3()
            .child(div().w(tokens::COL_WIDE).child(ui::signal_light(
                &Vote {
                    name: name.into(),
                    state,
                    words: words.into(),
                },
                cx,
            )))
            .child(div().flex_1().text_sm().text_color(muted).child(means))
    };
    ui::card(cx)
        .mt_3()
        .child(ui::section(
            "How to read a lean",
            "Every instrument says whether to buy it now, wait or stay away, and how often days like today went well before.",
            cx,
        ))
        .child(
            h_flex()
                .gap_3()
                .flex_wrap()
                .child(badge(LeanAction::BuyNow, false, "Going up, calm, no bad news. Outlined: a lean, not a proven edge."))
                .child(badge(LeanAction::Wait, false, "The signs disagree, or it is swinging hard. Look again later."))
                .child(badge(LeanAction::Avoid, false, "Going down. Don't add to it now."))
                .child(badge(LeanAction::BuyNow, true, "Solid: a rule that beat costs on this instrument's own past.")),
        )
        .child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child("The lights behind it"))
        .child(vote("Trend", State::For, "above its 200-day average", "Green when the price is above its average of the last 200 days."))
        .child(vote("Momentum", State::Against, "down from a year ago to a month ago", "Red when the past year (leaving out the last month) fell."))
        .child(vote("Swings", State::Against, "swinging more than usual", "Red when it moves more than usual: wait for it to settle."))
        .child(vote("Big fall", State::Neutral, "none this month", "Red after one of its worst days in the last month: moves stay larger for weeks after."))
        .child(vote("News", State::Against, "bad news today", "Today's headlines about it. Bad news can hold a share back; good news never makes it Buy now, because on NSE news showed no edge after its day."))
        .child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child("The bar"))
        .child(div().text_sm().text_color(muted).child(
            "How often past days with the same lights rose more than trading costs within a month. The tick is the same for any day, so a bar past its tick means days like today did better than usual.",
        ))
        .child(div().mt_2().font_weight(FontWeight::SEMIBOLD).child("Has it worked? On 1,185 NSE shares since 2016"))
        .children(LEAN_STUDY.iter().map(|(a, rose, month)| {
            let (label, color) = match a {
                Some(a) => (ui::lean_label(*a, false), tokens::lean_color(*a, cx)),
                None => ("Any day", muted),
            };
            h_flex()
                .gap_3()
                .items_center()
                .child(div().w(tokens::COL_LABEL).font_weight(FontWeight::SEMIBOLD).child(label))
                .child(ui::meter(*rose, Some(LEAN_STUDY[3].1), color, cx))
                .child(div().text_sm().child(format!(
                    "{:.1}% of months rose more than costs; average month {:+.1}%",
                    rose * 100.0,
                    month * 100.0
                )))
        }))
        .child(div().text_sm().text_color(muted).child(
            "Buy-now days did better than any day, and avoid days worse, before 2021 and after it. The edge is small and the study can't count shares that were delisted, which flatters every row. That is why it is a lean and not a call.",
        ))
}

const SECTIONS: &[(&str, &[&str])] = &[
    (
        "What this app does",
        &[
            "Pick any stock, index, ETF, fund, cryptocurrency or currency pair, on any exchange. The app fetches its price history and latest price, checks the data, and turns ten years of it into plain answers: what to do if you own it, what to do if you don't, and what ₹10,000 could become over a day, a week, a month and longer, after costs.",
            "It gives a Buy or Sell call only when a rule has proven itself on that instrument's own past, judged fairly: each day's signal uses only what was known that day, after trading costs, in both halves of the history, allowing for having tried many rules. Otherwise it says what to do instead (keep, trim, buy the index fund, a deposit is as good). It never places orders and is not personal financial advice.",
        ],
    ),
    (
        "The screens",
        &[
            "Today: each holding as a card with its lean (buy now, wait or avoid), six weeks of prices and the one reason, and the live brief on top: what to sell, buy and watch, and what is moving markets, rebuilt every 2 minutes with links to the stories.",
            "Markets: the indices, the rupee, gold and Bitcoin, NSE's biggest movers, what you opened last and the headlines; click any to open it. Instrument: one instrument in full (search, or open one from Markets, Today or Explore; Back returns there), including your odds of a profit goal. The answer, profit or loss after costs from 1 day to 3 months, the probability mountain, the price chart, possible futures from 1 day to 5 years, whether the advice has paid off here, and every number behind it.",
            "Explore: pick an exchange. India's NSE complete (every stock and ETF from its daily files) and its BSE listings; the US, UK, Germany, Europe, Japan, Hong Kong, China and Singapore through their main index's members. Each is screened the same way; India also has every index mutual fund. For NSE and BSE each row shows its lean, six weeks of prices and how far a ₹10 lakh order moves the price, and \"Buy now\" lists only the shares to buy now, ranked by their past year's rise.",
            "Plan: say how much, for how long, the most you can lose and (if you like) how much you want to make; each real choice is played out 10,000 times in whole units after every charge.",
            "Your mix: up to ten holdings sized so each adds about the same risk; or paste your own holdings (symbol and quantity) for their risk and which holding carries it. Nothing you paste is stored.",
            "Compare: two to ten instruments side by side, whether they move together, and what holding them all would do to the swing.",
            "News desk: today's headlines read for what they mean for Indian shares, banks, IT, oil, gold and the rupee.",
            "Settings: theme, panels, the planner's starting values and (on the desktop) the server. Panels can be closed, dragged into splits or the side dock, resized and zoomed; the layout is remembered.",
        ],
    ),
    (
        "Where the data comes from",
        &[
            "Prices and history: Yahoo Finance (free, unofficial). Closing prices are adjusted for splits and dividends, so a payout doesn't look like a crash. While the market is open the Instrument screen shows the live price (Yahoo's stream, about 2 seconds behind on NSE), checked every 2 seconds with the time of the last trade; the possible futures and today's close range are recomputed from it as it moves. The price chart offers 1 day, 3 days, 1 week and 1 month in short bars, and 3 months to 10 years in daily candles, as candles, a line, an area, bars or Heikin-Ashi (smoothed prices, not trades).",
            "NSE's own daily files (bhavcopy) for every listed share and ETF, and AMFI for every mutual fund's daily value.",
            "When Yahoo's search finds nothing, the search falls back to NSE's listings and OpenFIGI, Bloomberg's free symbol service, and says so.",
            "News: Google News, Economic Times, Mint, Business Standard, BusinessLine, CNBC and Bloomberg feeds, read by Gemini when its key is set, otherwise by the built-in reader.",
            "Data checks run on every price series: impossible prices, missing trading days, stale data and one-day jumps that come straight back are listed under the chart.",
        ],
    ),
    (
        "What is stored",
        &[
            "About you: nothing but a sign-in cookie (web) and your settings (this computer's settings folder, or this browser's storage). There are no accounts, names or emails, and the app keeps no record of what you look at.",
            "On the server: two years of NSE's daily files, the fund list, today's list and brief, and a record of headlines for testing the news reader. Prices from Yahoo are held in memory for minutes and refetched, because adjusted prices change whenever a company pays a dividend.",
            "Forecasts are recomputed from fresh data. Their random draws are seeded from the data itself (the symbol, the last close and the price), so the same data gives the same numbers and every new price gives a fresh draw.",
        ],
    ),
    (
        "How to read the numbers",
        &[
            "Ranges, not predictions. \"90% between A and B\" means that in the instrument's own past, 90% of periods of that length ended in that range. The width is reliable; where the centre sits is not, because average growth is very uncertain (its ± is shown). Every chance in the app is a percentage of something counted: of past periods, of past calls, or of the 2,000 simulated futures.",
            "Possible futures: 2,000 simulated paths, each replaying real past days of the instrument in runs (so calm and stormy spells stay together), not numbers drawn from a bell curve. The bands hold 90% and 50% of them on each day. Three are picked out: a good future that only 10% of futures ended above, the median future (half ended above it), and a bad future that only 10% ended below. None of the three is a prediction; no single path is likely. A single company is given its market's long-run growth, because its own past growth can't be told apart from its market's. Under each chart, \"How this forecast is made\" lists that forecast's own numbers.",
            "How far to trust each period depends on how much history there is, not on the simulation. The simulation adds about ±2 percentage points. Ten years hold 2,467 separate days but only 117 separate months, 39 separate quarters, 9 separate years and 1 separate five-year stretch, so a chance estimated from them is good to about ±2, ±9, ±16 and ±33 points, and at five years it can't be estimated. Ranges up to 3 months are tested on past periods they hadn't seen; beyond that the chart says it is a sketch.",
            "What no forecast here can see: anything the history hasn't shown, such as price rigging in a thinly traded share, a fraud, a ban or tomorrow's news.",
            "Warnings (Watch out today, and a banner on an NSE or BSE share): each day every NSE listing is compared with its own last 60 sessions. Unusual activity means volume, a move or an opening gap far outside its normal. Manipulation risk means the patterns of operator-driven trading: heavy volume that was barely taken as delivery, a thinly traded share pinned at its price-band limit, or a thin share suddenly trading or moving. They are cautions with their facts, never buy or sell. The study under them counts how often each sign was followed by a big move within a week, on a year the signs weren't tuned on; only a sign that passes may ever say more.",
            "Is the maths real? One line per claim, each tested on past data and marked real or not, then every number behind them.",
        ],
    ),
    (
        "Your setup in numbers (the partner's 5-Star Setup)",
        &[
            "The setup, from the book The Power of One Setup: a stock above its 50- and 200-day averages builds a base of 4 to 8 months under one high, falls 25% or less, goes quiet on the right side, shows a big green candle with a smaller one inside it (or touches the high twice), and trades more on up days than down days. You buy as it closes above the high, with the stop under the right side's low.",
            "Risk to reward on its own gives no edge. If a share's moves can't be told in advance, a trade aiming for 3 times its risk reaches the target before the stop 25% of the time (1 ÷ (1 + 3)), and a 1:2 trade 33% of the time (1 ÷ (1 + 2)). That comes from the maths of random paths (Bachelier, Feller, Doob). A setup has an edge only if it wins more often than that after costs.",
            "We tested it on every NSE share from 2016 to 2026, delisted ones included: 2,918 breakouts, of which 141 passed the whole checklist, about 13 a year. With NIFTY and the Smallcap 100 above their 10-day averages, a 1:3 target won 36% of 105 trades and made 0.34 times the risk a trade after costs. Random shares bought on the same days with the same stop made 0.20: less, but not by more than chance, and the edge shrank in the second half of the decade. The market's mood did most of the work, not the pattern.",
            "The book's exit (half at 3 times the risk, the rest on a close under the 10-day average) and the call's +10% in two days did worst of the nine exits tried: the 10-day average is crossed soon after a breakout, so winners are cut early. The market filter is right that falls get bigger when NIFTY is under its 10-day average, so risking less then (the book's 0.25%) is sound.",
            "So the app makes no call on this setup. Instrument shows the checklist on any share with its numbers, the size the stop allows for ₹10 lakh, the odds and the tested record. Explore's 5-Star watch lists today's matches. Every step, with its maths, sources and results, is in docs/CHART-TO-QUANT.md.",
        ],
    ),
    (
        "The maths, with sources",
        &[
            "Returns: r(t) = ln(S(t) / S(t−1)), the log change of the closing price S. Numbers in [brackets] are entries in docs/REFERENCES.md.",
            "Brownian motion (geometric): dS = μS dt + σS dW. By Itô's lemma, S(T) = S(0)·exp((μ − σ²/2)T + σW(T)): the −σ²/2 is why a swinging price grows slower than its average return (volatility drag). Used only as a benchmark, because it gave ranges that were too wide on the NIFTY 50.",
            "Today's volatility, GARCH(1,1) with Student-t days: σ²(t) = ω + α·ε²(t−1) + β·σ²(t−1) [R16]. Fitted by maximum likelihood; checked against Python's arch library.",
            "Jumps, Merton (1976): dS/S = (μ − λκ) dt + σ dW + (J − 1) dN, where N counts jumps (λ a year) and J is a jump's size. It gives the 3-month range, where it was better calibrated than replaying the past.",
            "Replaying the past, the stationary bootstrap (Politis & Romano 1994): runs of past days whose lengths are random with mean b, and b is chosen from the data (Politis & White 2004). Calm and stormy spells stay together; crashes recur at the rate they happened.",
            "Filtered replay (Barone-Adesi et al. 1999 [R17]): each past day divided by its GARCH volatility then, z(t) = r(t)/σ(t), replayed, and rescaled by the volatility the path reaches from today's: r* = σ(t)·z*. A stormy market gives a wider fan than a calm one. The chart uses it for a period only where, on that instrument's own past, its 90% range held closer to 90% than replaying the past as it was; the chart says which it used and both numbers.",
            "Bull or bear: a statistical jump model [R2, R3] splits the past into an uptrend and a downtrend regime by minimising Σ‖x(t) − θ(s(t))‖² + λ·(number of switches), on each day's 21-day return, 21-day downside swings and distance from the 200-day average; each day's regime is worked out from that day's data only. Every chart names today's regime and what past days in it did. It moves the forecast only where knowing it beat ignoring it on periods it hadn't seen (Brier score, Diebold–Mariano, Holm-corrected, in both halves of the history); research finds that rare asset by asset [R5], and the chart says so when it didn't.",
            "Bands that hold what they say: adaptive conformal inference [R12, R13], which nudges a band's miss rate towards its aim, α(t+1) = α(t) + γ(α − miss(t)), is not built yet. The filtered replay above already brings short-period bands close to 90% where plain replay missed; conformal correction is the next step if a band still misses on production instruments.",
            "Risk: VaR is the loss beaten on only the worst 1% (or 5%) of days; expected shortfall is the average loss on those days. The planner keeps the average of the worst 5% of futures (CVaR, Rockafellar & Uryasev 2000: min over ζ of ζ + E[(L − ζ)⁺]/(1 − β)) within your limit.",
            "How a chance is checked: a percentage p from n separate periods is good to about ±1.96·√(p(1−p)/n). Models are compared on data they hadn't seen with the Diebold–Mariano test; VaR with Kupiec's and Christoffersen's tests; many rules at once with Holm's correction.",
            "What research since 2021 says, and what the app does with it, is in docs/RESEARCH.md: for example, off-the-shelf AI forecasting models did worse than a simple average on daily stock returns [R10], and trend-following is weak asset by asset [R5], so neither is used to make calls.",
        ],
    ),
    (
        "How a model earns trust",
        &[
            "With enough history (about two and a half years), the app replays the past one day at a time. Each day each model forecasts the next using only what it knew then, and is scored against what happened and against the simplest baseline: the next day will look like the last two years.",
            "A model earns its place only if it beats that baseline by more than luck and its bad-day estimates hold up. Many instruments have no winner. That is a finding, not a failure.",
        ],
    ),
    (
        "Markets as a physical system",
        &[
            "Physicists have studied prices since 1900. The app tests seven of their ideas on NSE's own data (1,185 shares traded every day since 2015) and keeps only what holds up on data it hadn't seen.",
            "A price is not a pure random walk. The direction of tomorrow's move is close to a coin toss, but calm and stormy spells come in runs, and big moves are far more common than a bell curve allows: a 1-in-100-day fall is about three times the typical day.",
            "Ranges widen with time roughly as a random walk's do (with the square root of time). The app's ranges for a week, a month and a quarter held about 83–88% of the time against a 90% aim, so read them as a little too narrow.",
            "Most of what looks like shares moving together is chance: of the 200 most traded, only 9 patterns are real, and the whole market explains about 28% of their swings. Ignoring the chance part nearly halved the swings of a portfolio built to be safe.",
            "Buying moves the price against you, growing with the square root of the order: about 0.08% for ₹1 lakh of a typical liquid share and 0.8% for ₹1 crore. Plan's orders and the 5-Star card say so for each order.",
            "After a big fall, moves stay larger than usual for weeks. Whether that calming follows a physicist's power law or fades the way the app's volatility model assumes couldn't be told apart, so the model is unchanged.",
            "What physics can't do: markets have no fixed laws. People learn, and a pattern that is traded on tends to fade. Crash-prediction formulas from physics have not worked on data they hadn't seen, and none is used here.",
        ],
    ),
    (
        "Limits to keep in mind",
        &[
            "Past behaviour describes risk; it doesn't promise returns.",
            "Yahoo is free and unofficial: occasionally slow, delayed or briefly unavailable. Errors say so, and the status bar shows when the server last answered.",
            "Returns are in each instrument's own currency; comparisons across currencies include exchange-rate moves.",
            "Company fundamentals (earnings, debt) are not in the analysis yet.",
        ],
    ),
];

const GLOSSARY: &[(&str, &str)] = &[
    ("Return", "How much the price changed, as a percentage."),
    (
        "Volatility",
        "How much the price typically swings in a year. 20% means a year usually ends within about ±20% of its average.",
    ),
    (
        "Drawdown",
        "How far the price fell from its previous high; the worst drawdown is the deepest such fall.",
    ),
    (
        "VaR (value at risk)",
        "\"On the worst 1% of days the loss went beyond X%.\" A threshold, not the worst case.",
    ),
    (
        "Expected shortfall",
        "The average loss on the days beyond the VaR threshold: how bad the bad days are.",
    ),
    (
        "Sharpe ratio",
        "Return per unit of risk, per year. Around 0.5 is typical for shares; shown with its ±.",
    ),
    ("Beta", "How much it moves when its home market moves 1%."),
    (
        "Alpha",
        "Return the market doesn't explain. Usually indistinguishable from zero once you see its ±.",
    ),
    (
        "p-value",
        "How surprising the data would be if nothing were going on. Below 0.05 is called significant.",
    ),
    (
        "Fat tails",
        "Extreme days happen far more often than a bell curve says. Almost every real market has them.",
    ),
    (
        "Correlation",
        "Whether two move together day to day: 1 together, 0 unrelated, −1 opposite.",
    ),
    (
        "Cointegration",
        "Whether two prices stay tied over the long run, so the gap keeps closing.",
    ),
    (
        "Half-life",
        "For a gap that closes over time: trading days to close halfway.",
    ),
];

pub struct GuideView;

impl Render for GuideView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ready(window, cx, "guide");
        let muted = cx.theme().muted_foreground;
        v_flex()
            .w_full()
            .max_w(tokens::PROSE_MAX)
            .gap_2()
            .child(div().text_2xl().font_weight(FontWeight::BOLD).child("How it works"))
            .child(div().text_color(muted).child("What you are looking at, and how far to trust it."))
            .child(how_to_read_a_lean(cx))
            .children(SECTIONS.iter().map(|(title, paragraphs)| {
                v_flex()
                    .mt_3()
                    .gap_1()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child(*title))
                    .children(paragraphs.iter().map(|p| div().child(*p)))
            }))
            .child(div().mt_3().text_lg().font_weight(FontWeight::BOLD).child("Glossary"))
            .children(GLOSSARY.iter().map(|(term, meaning)| {
                div().child(format!("{term}: {meaning}"))
            }))
            .child(div().mt_2().text_sm().text_color(muted).child(
                "Every formula, with its source and how it was checked, is in docs/METHODOLOGY.md in the project's repository.",
            ))
    }
}
