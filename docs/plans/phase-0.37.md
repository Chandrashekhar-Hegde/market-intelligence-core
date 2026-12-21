# Phase 0.37–0.41: zero to hero, refocused on intraday and swing, browser first

Approved by the owner on 21 Dec 2026, after a status check and several rounds of questions (recorded in the plan itself). Issues #374–#385 and milestones 0.37–0.41 carry the work.

## 1. Context: why this plan
**The owner's direction (21 Dec):**
- **The focus moves** from long-term holding (1–4 years, SIPs, index funds, parking cash) to
  **intraday (1 minute to 1 hour) and swing (days to about a month)**.
- **The browser is the product;** the desktop build is not required.
- **The UX clutter goes;** the strategy and the UI are redone around the new focus.
- **Intraday buy, stop and exit,** with Safe, Medium and Aggressive levels in numbers;
  self-learning, but validated first.
- Every formula documented from first principles; recent research; how the industry and
  open-source tools do it, by capital.
- Failures documented with guards; the repo tidy and tagged; deliberate, extensive planning.

**Decided with the owner:**
- a planner and a tracker;
- NSE, MCX, and US index signals traded in SPY/QQQ;
- replay history as if live, then learn live;
- "Bonapreme" read as the Brownian bridge, Bonferroni and Barone-Adesi–Whaley, each where it
  fits;
- the risk numbers in §7;
- intraday plus swing;
- "UX clutter" (the US markets stay);
- removals left to an evidence-based call (§6).

## 2. Where the project stands (inventory checked 21 Dec)
- **Proven, and all of it monthly or swing:**
  - the NSE lean (Buy now +0.84% a month over the average share, t 2.9; Avoid −1.00%, t −5.6);
  - momentum +0.71% a month (t 3.6);
  - sell warnings (a down day on 3× volume: t −5.6);
  - the Sell now rules;
  - calibrated chance-of-up-today (Brier 0.117);
  - the 30-point band;
  - the planner's loss limit.
- **No intraday edge yet:**
  - 25 CHART-TO-QUANT sections, including 354 indicator variants, 72 structure variants, the
    opening range and VWAP, and +10% a day;
  - the one near-miss (the 1-minute gap fade) was the auction print.
- **Data:**
  - Upstox 1-minute bars for NSE's top 100 (2022-01-03 to 2026-12-11, 1.7 GB cached);
  - Upstox live and history for NSE, BSE, MCX, and the S&P 500 and Nasdaq 100 index minutes
    (from about Mar 2026);
  - Yahoo for SPY/QQQ live and US 5-minute and 1-hour bars;
  - NSE daily files 2015–2026.
  - Not available: US shares on Upstox; anything below 1 minute.
- **The UI:** 13 browser screens, with long-term content spread across Explore, Plan, Instrument,
  Your mix, Compare and Markets.
- **Engineering:**
  - 105 PRs, no tags; #373 waits on a WebKit rerun;
  - a maths audit found duplicated and inconsistent formulas (§4);
  - the desktop CI job is path-filtered but still tied to GitHub's scarce macOS runners.

## 3. The research behind this plan
**Recent, 2024–2026 (checked in this session; several from abstracts and summaries, full texts
still to read):**
- **Intraday momentum on SPY:** Zarattini, Aziz & Barbon 2024 (SSRN 4824172), a noise-area
  breakout with a VWAP trail and volatility sizing, Sharpe 1.33 net. Replications disagree:
  - Delgado 2026 (SSRN 7323419) supports it;
  - Paz (SSRN 7290621) finds out-of-sample decay;
  - Dead Signals Lab 2026 finds it negative on SPY, QQQ, IWM and DIA.
- **Volatility forecasting:** Fed FEDS 2025-061 (2006–2025): no systematic tail-risk gain from
  machine learning over HAR. 2025 theses: tree models win on some assets.
- **Backtest validity:** López de Prado, Lipton & Zoonekynd 2025 (Sharpe mistakes); Guimarães &
  Herbert 2025 (multiple testing in emerging markets); Hou, Xue & Zhang (82% of 452 anomalies
  fail).
- **LLM and ML trading:** "LLM Trading Agents Earn Beta, Not Alpha" (arXiv 2611.19530); "What
  survives honest evaluation?" (arXiv 2608.27734), where a leaky strategy at Sharpe 35 passed the
  overfitting tests. **Leaks must be impossible by design.**
- **India:**
  - SEBI FY23: 71% of intraday traders lost;
  - SEBI Jul 2025: 91% of F&O traders lost in FY25;
  - SEBI Aug 2026: accounts under ₹1 lakh made 70% of the losses;
  - NSE Market Pulse Jan 2026: prop desks at 29.8% of cash turnover;
  - SEBI's retail-algo circular (4 Feb 2025; rolled out into 2026);
  - Damodaran's country risk premiums (Jan 2026).

**The foundations they build on:**
- Gao, Han, Li & Zhou 2018 (intraday momentum); Heston, Korajczyk & Sadka 2010 (time-of-day
  patterns); Nagel 2012 (reversal);
- Kaminski & Lo 2014 and Lo & Remorov 2017 (stops); Dai et al. 2021 (trailing stops);
- Harvey et al. 2018 (volatility targeting, Man AHL); Frazzini, Israel & Moskowitz (AQR's live
  costs);
- Corsi 2009 (HAR); Broadie, Glasserman & Kou 1997 (the barrier correction); Karatzas & Shreve
  (the bridge); Barone-Adesi & Whaley 1987 (optimal exercise); Magdon-Ismail et al. 2004
  (drawdowns);
- Kelly 1956; Thorp 2006; MacLean, Thorp & Ziemba 2010 (fractional Kelly);
- Harvey, Liu & Zhu 2016 (t ≥ 3); Bailey & López de Prado 2014 (deflated Sharpe); Bailey et al.
  2017 (PBO);
- Shefrin & Statman 1985 and Odean 1998 (the disposition effect).
- All are added to REFERENCES only after their DOI or SSRN id is checked. A "Read in full" column
  marks which were read from the paper itself.

**Open-source tools and firms:**
- **Tools:** LEAN, NautilusTrader, vectorbt, Qlib. They share one event-driven engine for replay
  and live, a cost model per venue, and a research workflow.
- **Firms:** Two Sigma, AQR and Man AHL publish the same steps:
  1. a hypothesis first;
  2. point-in-time data;
  3. live-calibrated costs;
  4. cross-validated out-of-sample tests with multiple-testing control;
  5. independent review;
  6. small live allocations, scaled up on evidence;
  7. decay alarms and kill switches;
  8. portfolio volatility targets.
- **Market makers and HFT** (Citadel Securities, Jane Street) rely on co-location and
  microsecond data: not reachable here, and the plan doesn't pretend otherwise.

## 4. The gaps the inventory found (fixed in Phase B)
- **EWMA:** four copies, each seeded differently.
- **Variance:** about 25 inline copies (÷n and ÷n−1).
- **Trading days a year:** 252, 250 and measured.
- **z values:** typed out (1.645, 1.96 used on a t-statistic, 2.326 twice).
- **Quantiles:** three methods.
- **ATR:** two definitions; **RSI:** three versions.
- **Pass bars:** they differ by study (t ≥ 3, 2.5, normal-Bonferroni).
- **Costs:** retyped, and a US cost as a bare 0.0002 in five places.
- **§17's text** says costs on each side; the code charges once.
- **Unchecked against an independent library:** the deflated Sharpe (the pass bar itself),
  `target_first`, `chance_of_fall`, Wilder's ATR, timeframe RSI; the event study's reference
  values are unread.
- **Replay:** no single engine (every study re-implements fills and t), and no tries ledger.

## 5. Capital tiers (zero to hero), shown in the planner
| Tier | Money | What dominates | What the app offers |
|---|---|---|---|
| 0 Learning | under ₹1 lakh | costs and mistakes (SEBI: 70% of losses) | swing lean and the planner on **paper** (tracked, no money) for 20 sessions; Safe only; no leverage |
| 1 Retail | ₹1–25 lakh | % costs (0.126% intraday; 0.25% delivery) | proven swing signals; intraday only for rules passing §26, at Safe or Medium |
| 2 Serious / small prop | ₹25 lakh – ₹5 crore | slippage, discipline | as tier 1, plus a volatility-targeted set of uncorrelated proven signals and a day loss limit |
| 3 Fund | above ₹5 crore | market impact and capacity (square-root law) | capacity per signal shown; otherwise out of scope |

## 6. The new app (browser first): what stays, what goes, and why
- **Removed.** The screens, their API routes, background jobs, docs and tests go together; the
  code is deleted, not hidden.
  - **Your mix and Compare:** long-term portfolio tools, outside intraday and swing.
  - **Markets' world boards** (UK, Germany, Europe, Japan, HK, China, Singapore): untested and
    not traded here. Explore keeps India (NSE, BSE), the US (NYSE, NASDAQ, S&P 500), and MCX
    and world metals and energy.
  - **Park cash, Index funds and Active funds** (Explore), the AMFI fund job, and Plan's
    overnight and liquid-fund suggestions.
  - **Every "buy the index fund / SIP for 3+ years" answer,** the 3-year horizon, the long-run
    answer, and Instrument's "Investing for 3+ years" section.
  - **Plan's 3-day to 3-year goal planner:** replaced by the trade planner.
  - **Holdings** (pasted-holdings risk): replaced by My trades.
- **The 9 screens:**
  1. **Today:** what to act on now: sell now, buy now (swing), today's intraday signals that
     passed, the day's loss limit used, the Brief.
  2. **Instrument:** the swing answer (lean, stop, exit, sell-by), the intraday panel (planner
     for this share), the evidence.
  3. **Explore:** NSE, BSE, US, MCX lists (Buy now, sell warnings, momentum, the 5-Star watch),
     sorted on screen at once.
  4. **Day trading:** the intraday planner (level, tier, buy price → stop with its reason and
     noise chance, size, odds, the close's range, exit) and the tested rules' records.
  5. **My trades:** the tracker (hold, raise the stop, sell; the day's loss; paper mode),
     stored in the browser.
  6. **News:** context.
  7. **Experimental:** unproven signals with their forward record.
  8. **How it works:** rewritten for the new focus.
  9. **Settings:** the risk level and tier, and "Is it working?".
- **The UX rules:**
  - one decision per screen, first;
  - numbers in ₹ and %;
  - jargon only under "How this is worked out";
  - nothing shown that the user can't act on.
  - Checked against `docs/WRITING.md` and by a screen walk in Chromium and WebKit.
- **CI:**
  - **`quality`** (including the browser smoke) stays the required check.
  - **The app's tests move to Linux** if GPUI's headless test platform runs there. Otherwise the
    macOS job stays optional and path-filtered.
  - **The desktop bundle** (`make app`) is no longer documented as a target.

## 7. How the stop and the risk are decided (each formula into FORMULAS.md)
- **Stop distance:**
  - d = σ_T·Φ⁻¹(1 − q/2), from the reflection principle (the first-passage law with drift);
  - σ_T is the better of HAR and a gradient-boosted forecast out of sample (§9-A), scaled by the
    time of day;
  - then the Broadie–Glasserman–Kou shift of 0.5826·σ·√Δt.
  - Replays read touches from bar lows; the bridge chance exp(−2(x−b)(y−b)/(σ²Δt)) is used where
    only closes exist.
  - **The noise area** (Zarattini et al.) is an alternative band, tested in §9-F.
- **Swing stop:** the 200-day average or 4% (today's rule), kept, and retested within §26's stop
  comparison.
- **Exit:**
  - intraday by the square-off time (NSE 15:15; SPY/QQQ 15:55 ET);
  - candidates: a trailing stop at the noise distance, VWAP, a calibrated target, and the
    Barone-Adesi–Whaley optimal-stopping boundary.
  - Swing: the stop or 21 sessions, as tested.
- **Size:** (risk × money) / (entry − stop + costs), capped at the level's Kelly fraction and by
  the volatility target.

| Limit | Safe | Medium | Aggressive |
|---|---|---|---|
| Risk a trade | 0.25% | 0.5% | 1% |
| Day loss limit | 0.75% | 1.5% | 3% |
| All open trades' risk | ≤ 1% | ≤ 2% | ≤ 4% |
| Kelly cap | ¼ | ½ | full |
| Leverage | 1× | 2× | 5× (SEBI's 20% margin) |
| Noise stop-out q | ≤ 10% | ≤ 20% | ≤ 30% |

- **Each level shows** its tested chance of a 10% account fall in a month, a typical month, and
  the worst 5% of days (seeded Monte Carlo on the tested record).
- **Conditional probabilities used live:**
  - the target-first chance given the price now (a martingale the tracker updates);
  - survival to the close;
  - a touch inside the next bar;
  - volatility given the time of day and the regime;
  - the chance an edge is real given its t, the tries ledger and the base rate (Bayes).

## 8. Do and don't (into AGENTS.md, and the planner's "How to use this")
- **When building:**
  - **Do:**
    - hypothesis and bar first, checked against the Rejected list and the tries ledger;
    - make leaks impossible (time-gated data);
    - costs and next-bar fills; segments; placebos; CPCV/PBO; deflated Sharpe; Bonferroni over
      the ledger;
    - shared maths with independent references;
    - verify before planning;
    - browser checks with a cache-bypassing reload;
    - a failure entry with a guard every time.
  - **Don't:**
    - chase a daily % target;
    - judge from one session;
    - tune on reported data;
    - let a model see the future;
    - promote untested signals;
    - place orders; print tokens;
    - merge without every check passing.
- **When trading:**
  - **Do:**
    - choose the level and tier first; size from the stop;
    - put the stop beyond noise;
    - stop at the day's limit;
    - follow "sell"; keep the record;
    - start on paper at tier 0.
  - **Don't:** move a stop down; add to a loser; raise leverage after losses; treat "not proven"
    as proven; hold past square-off.

## 9. Phases (milestones 0.37–0.41; each phase one or a few PRs; strict merge chain; smoke and `audit_live` after each deploy)

### Phase A (0.37): failures, housekeeping, tags
- **`docs/FAILURES.md`:** what happened, root cause, how found, fix, **guard**, plus a test that
  every guard exists. Nine groups:
  1. checks that passed wrongly;
  2. a UI that looked right but wasn't;
  3. model words unchecked;
  4. two numbers for one thing;
  5. data not what it seemed;
  6. plans on wrong assumptions;
  7. retried ideas and luck;
  8. the workstation broke;
  9. flaky checks.
- **Guards:**
  - `scripts/merge_chain.sh` in the repo, strict, with a self-test;
  - cache-bypassing browser checks in TESTING;
  - a lead pass-rate alarm;
  - the tries ledger (Phase C);
  - a test banning bare z values, 252 and 250, and costs outside constants;
  - a weekly ROADMAP-versus-issue check;
  - "verify before planning" in AGENTS;
  - a disk warning in the gate;
  - `merge=union` for STATUS and HISTORY;
  - the WebKit wheel check waits for idle and retries once.
- **Housekeeping:**
  - close milestones 0.6–0.20; create 0.37–0.41;
  - move or close React-era issues (#9, #13 and #94 rewritten for the browser app);
  - comment on #66, #88, #92, #93 and #176;
  - #71 stays deferred.
- **New fully-labelled issues** (`area:*`, `kind:*`, `priority:*`, `agent-ready`, milestone) for
  each work package in Phases A–F.
- **Tags:** annotated tags and releases v0.30–v0.36 quoting HISTORY; a tag every version from
  now on.
- **Branches:** delete merged locals.
- **#373:** rerun WebKit, then merge.
- **Docs:**
  - fix §17's cost text to match the code (rerun to confirm);
  - drop the desktop bundle from AGENTS and README as a target.

### Phase B (0.37): one maths library, checked; the formula book
- **One implementation each:**
  - EWMA (one documented seed);
  - variance (n−1, plus a named population version where a formula needs it);
  - mean; t over clusters; quantile (numpy type 7);
  - trading days a year measured per market;
  - z values from the distribution;
  - one t/normal switch;
  - Wilder's ATR; one RSI;
  - costs only from `asset.rs` (add `US_ETF`, `US_EQUITY`).
  - Every caller moves to them.
- **Independent references in `gen_reference.py`, with tests that read them:**
  - the deflated Sharpe;
  - `target_first` and `chance_of_fall`;
  - Wilder's ATR and RSI;
  - reflection, the bridge crossing and BGK;
  - HAR;
  - the event study;
  - PBO and CSCV.
- **`docs/FORMULAS.md`:** each formula in seven steps:
  1. the plain idea;
  2. first principles, step by step;
  3. assumptions and failure modes;
  4. how it's used here;
  5. where it's checked;
  6. references;
  7. evidence.
- **Chapters:**
  - stochastic calculus (Brownian motion, GBM, Itô and the drag, reflection, the scale function,
    the bridge, BGK, Merton);
  - conditional probabilities;
  - volatility; tails; risk;
  - testing (DM, clustered t, placebo, CPCV/PBO, deflated Sharpe, Bonferroni, Bayes on base
    rates);
  - sizing (fixed-fractional, Kelly, fractional Kelly, volatility targeting);
  - physics ideas; optimal stopping; costs and capacity.
- **`audit_live` lists every production number** that moved, and why.
- **The Brief lead fix** (keep named markets; no doubled words; the right note).

### Phase C (0.38): the research engine
- **One event-driven replay engine** (`gm-domain::analysis::replay`):
  - **time-gated:** a strategy sees only bars with time ≤ now; no other path to data;
  - next-bar-open fills with gaps; stops from bar lows;
  - costs from `asset.rs`; leverage and level limits;
  - outputs: trades, daily P&L, the account path.
  - The same engine runs live.
- **The evaluation kit:**
  - segmented walk-forward; CPCV with embargo;
  - PBO; deflated Sharpe;
  - Bonferroni and Holm over the **tries ledger** (`docs/tries.json`);
  - placebos; clustered t;
  - capacity per tier.
- **Studies move to the engine as they're next run.** §20 and §22 are re-run first; they must
  match within rounding, or the difference is explained.

### Phase D (0.38): the intraday and swing validation (CHART-TO-QUANT §26, written before any run)
- **Data:**
  - Upstox 1-minute bars: NSE top 100 and NIFTY 50 (2022–2026), the S&P 500 and Nasdaq 100
    index minutes (Mar–Dec 2026), MCX gold and crude;
  - NSE daily files for swing.
  - Segments: each NSE year; US 3-month blocks.
- **Tests:**
  - **A. Calibration** of the odds and ranges: deciles within ±5 points; 85–95% coverage in every
    segment; beats uncorrected and constant-σ on Brier and QLIKE. HAR against gradient boosting.
  - **B. Intraday momentum** (Gao et al.).
  - **C. Time-of-day patterns** (Heston et al.).
  - **D. Extreme-30-minute reversal** (Nagel; AQR suggests costs kill it; a control).
  - **E. The online self-learner** (recursive least squares with forgetting; replayed as if live;
    tuned on 2022 only).
  - **F. The noise-area breakout with a VWAP trail** (Zarattini et al.: an exact replication
    first, nothing tuned).
  - **G. The swing stop:** today's 200-day/4% stop against no stop, fixed 8%, 2–3× ATR, trailing
    10–20% and chandelier, on the lean's Buy now days (NSE).
  - All under the three levels and the tiers.
- **The bar:**
  - t ≥ 3 over days after costs;
  - Bonferroni and Holm over the ledger;
  - deflated Sharpe > 0; PBO < 0.2;
  - ≥ 4 of 5 NSE years (≥ 2 of 3 US blocks);
  - beats random entries.
- **Reported:** per test, market, segment, level and tier, with verdicts; a second clean-cache
  run reproduces them.

### Phase E (0.39): the new UI (the removals and the 9 screens), independent of Phase D's results
- Remove the screens, routes, jobs and docs in §6, with tests and API.md and OpenAPI updated.
- Rebuild Today, Instrument, Explore and Day trading around swing and intraday.
- Add My trades (the tracker, stored in the browser; paper mode).
- Settings gets the level and tier.
- **Checks:**
  - GPUI tests per screen;
  - the browser smoke;
  - a full screen walk in Chromium and WebKit with screenshots;
  - the production smoke updated for the removed routes.

### Phase F (0.40, after Phase D, brought back for approval): the intraday build
- **If A passes:** the planner with calibrated odds; the live engine on Upstox (NSE and MCX
  minutes) plus Yahoo (SPY/QQQ).
- **Each passing signal (B–G):** live through the engine with online learning. Experimental
  until 20 live sessions confirm it, with a decay alarm and a kill switch.
- **If none passes:** the planner and tracker alone, saying so with the numbers.

### Phase G (0.41): the rest of the queue
- #92 within the levels;
- #9 (Yahoo, Upstox and stream health in "Is it working?");
- #94;
- #176 (investor formulas: context for swing picks, honest about Yahoo's 4 years);
- #82 → #84 → #13 (events on the chart);
- **#88 (DCF) is deprioritised:** a long-term valuation, outside the new focus. Kept as an issue
  in case the owner wants it back.
- #71 stays deferred.

## 10. Verification (every phase)
- Unit and reference tests for every formula touched; GPUI and route tests.
- The full gate; the strict merge chain (every check passed).
- After each deploy: the production smoke and `audit_live`, with moved numbers explained.
- Phase D's results reproduced from a clean cache.
- UI checked in Chromium and WebKit with a cache-bypassing reload.

## 11. Needs the owner
- A broker key for licensed live ticks only if needed beyond Upstox and Yahoo.
- No order placement, ever (principle 6; SEBI's algo framework would apply).
- The FRED key is no longer needed now that #88 is deprioritised.
