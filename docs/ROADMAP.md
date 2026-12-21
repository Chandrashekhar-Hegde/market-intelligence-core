# Roadmap

What has been built and what comes next, in order. This file is the public source of truth for the
work queue; the GitHub issues hold the full work packages. **Update it in the same PR that closes
an issue** (part of the [Definition of Done](../CONTRIBUTING.md#definition-of-done)).

- Detailed design: [docs/plans/](plans/README.md)
- What works today, in plain terms: [docs/STATUS.md](STATUS.md)
- Why things are the way they are: [docs/HISTORY.md](HISTORY.md)
- How to work in this repo (humans and AI agents): [AGENTS.md](../AGENTS.md) and [CONTRIBUTING.md](../CONTRIBUTING.md)

## How to pick the next item

1. Take the **first row in "Next" labelled `agent-ready`** whose blockers are closed. Use this
   table's order: `gh issue list --label agent-ready` shows the same set, but sorted by date.
2. Comment "taking this" on the issue and assign yourself, so two people don't take the same item.
3. Follow its work package. Open one PR per issue that says `Closes #N`.

Item states (GitHub labels):
- **`agent-ready`:** fully specified and unblocked. Anyone can start, human or agent.
- **`needs-owner-input`:** waiting for the owner: keys, money, or a product decision. Research
  toward the decision is welcome.
- **`blocked`:** waiting on the issues listed in its *Dependencies*.

## Done

| Milestone | What shipped | PRs / issues |
|---|---|---|
| v0.1.0-mv | Deterministic fixture console: event inbox, decision workbench, Razorpay test mode, release automation | #27–#33 |
| 0.1 Data foundation | Yahoo provider (any exchange), adjusted bars, quality report, `/api/v1` search/bars/quote, access gate, live SSE stream, Markets view, TradingView widget, local pre-push gate, deploy from `main` | #72 (closes #34–#42), #43 |
| 0.1 (live data) | Measured live: NSE ~2 s, BSE 15 min delayed; the UI labels delayed feeds | #76 (closes #44) |
| 0.2 Analysis engine | Distribution, predictability tests, EWMA + GARCH-t, Monte Carlo fans, VaR/ES, drawdown, beta vs home-market index; verified against scipy/statsmodels/arch | #73 (closes #46–#52) |
| 0.3 Validation harness | Walk-forward scoring: pinball loss, Diebold–Mariano, Kupiec/Christoffersen VaR backtests, per-model verdict | #74 (closes #53–#56) |
| 0.4 Multi-instrument | Compare 2–10 instruments: correlation (daily/rank/weekly), Ledoit–Wolf, PCA, Engle–Granger cointegration, relative performance | #77 (closes #57–#60) |
| 0.5 Analyze web app | Analysis panels, Compare tab, How it works guide | #73, #77 (closes #61–#63) |
| Hardening | Search errors are no longer silent empty results | #78 |
| Docs | AGENTS.md / CLAUDE.md, history, plans, this roadmap, work packages | #75, #79, #95, #97 |
| 0.6 Usable | Intraday chart and live watchlist; six literature trading rules tested walk-forward with Buy/Hold/Sell only when proven; plain-language advice card, money cards and live close ranges; news with measured reaction and tone; `/decide` retired | #102, #103, #104, #105, #106 (closes #98–#101, #65) |
| 0.7 Find and understand | Search with market and exchange filters (BSE twins resolved); Hold explained for owners and non-owners; 10-year analysis; forecast fans from each stock's own history with per-symbol seeds and sample paths; news from Google News, ET, Mint and GDELT; a headline reader whose strong news votes in the advice (companies only, labelled, uncalibrated); Compare tab in plain words | #115–#120, #122 (closes #108, #110–#114) |
| 0.8 Today, every asset, live chances | Analysis and news in about a second (GDELT back-off); every forecast as a chance ("64 in 100") with the validation-rated model leading, a typical path and a walk-forward honesty check; the fan recalculated from live prices; a news desk (ET, Mint, Business Standard, BusinessLine, CNBC, Bloomberg, Google topics) read into per-asset leans; a calibration run recording headlines on a Railway volume, with an LLM comparison ready; a Today page across NIFTY 50, gold, silver, the rupee, US and AI with a risk-balanced mix; a modular Markets screen | #130–#136, #137 (closes #123–#129) |
| 0.9 Actions that mean something | Vendor bad prints removed; invest-vs-FD chances with honest growth (single stocks grow like their market) and size-for-today; Gemini reads company and market news; 3-year news backfill and calibration (published news doesn't keep moving prices, so it doesn't vote); timing rules graded with the NIFTY 50 panel; every constant registered | #144–#150 (closes #138–#143) |
| 0.10 Does the advice pay? | Track record of the holder rule on every instrument; rules tested at 1–63 days; day-trading evidence and 1-minute bar collection; fitted close range for today | [plan](plans/phase-0.10.md) |
| 0.11 Readable actions | Gemini in production with two keys and a queue; plain answers (never a bare Hold) with ranges tested per period; 1-day and 3-day answers; a split detector; the native GPUI desktop app; a Gemini-worded daily brief traceable to its numbers | #153–#156, [plan](plans/phase-0.11.md) |
| 0.12 Money in, money out | Interactive desktop charts and instant cached screens; profit or loss after costs at 1 day–3 months; "Is the maths real?" scoreboard; Merton jump-diffusion for the 3-month range; probability mountain; every NSE stock and ETF (bhavcopy) and every mutual fund (AMFI), screened, with a momentum lean; the time-bound planner | #157–#162, [plan](plans/phase-0.12.md) |
| 0.13 One GPUI app | U1: the GPUI app also runs in the browser at `/app/`, same code. U2: Longbridge-style frame: title bar with theme switch, folding sidebar, dock panels that open, close, resize and move (layout saved), status bar, error notifications, a Settings page (theme, panels, planner defaults, server), saved on disk or in the browser. U3: the theme reaches every chart and label (contrast-tested), all sizes named in one file. U4: the possible-futures chart (1D–5Y, three highlighted futures) and a seed from the data with its simulation error stated U5–U6: Compare, How it works and every number behind an answer in the app; the app is the website at `/`; React retired, with a browser smoke on the image in CI. Search backups (NSE listings, OpenFIGI) | #178, #179, #180, #182, #183, #184, [plan](plans/phase-0.13.md) |
| 0.13.1 Owner's round | Chart zoom without moving the page and pages that fill the panel; a markets home in Instrument; profit goals (odds, goal vs loss limit, realistic goals, goal-led plans) | #188, #189, #190 (closes #185–#187) |
| 0.14 Owner's round | Plain wheel scrolls, Ctrl/⌘ or pinch zooms; futures labels true of their path; every exchange in Explore; each forecast explains itself; the page never jumps, and the web app has addresses; news every minute in NSE hours from 18 sources, NSE filings included; chances as percentages with formulas, research and references; futures that see today's volatility (FHS) and name the bull/bear regime (jump model, used only where it beats ignoring it); warnings with a tested record; Yahoo cross-checked against NSE, with NSE as the fallback; a market-model event study; risk of pasted holdings; the planner replayed on 92 past dates, with choices by period and amount. Every owner-input issue decided ([decisions](plans/decisions-0.14.md), [plan](plans/phase-0.14.md)) | #194–#196, #198 (closes #197), #199 (closes #83), #201 (closes #200), #203 (closes #202, #67), #204 (closes #64), #205 (closes #45), #206 (closes #174), #207 (closes #91), #208 (closes #163), #175 |
| 0.15 Live everywhere | NSE-hours checks of the live parts; Explore live (pages of 50, prices every 2 s, 1D/3D/1W/1M, sorting); price charts at 1D/3D/1W/1M with a live last bar and five styles (candles, line, area, OHLC, Heikin-Ashi); Moneycontrol back through Google News and Gemini paced by its keys; Compare adds by name again | #164, #212, #213, #216, #218, #220, #222, #224 (closes #223) |

## Next, in order

| Order | Issue | Goal | State | Blocked by |
|---|---|---|---|---|
| 1 | [#226](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/226) | 0.16 live prices keep moving; Today live; `make app` | done (#233) | — |
| 2 | [#227](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/227) | 0.16 verify the analysis runs (`audit_live`) and the ops panel (pulls #9 forward) | done (#234) | — |
| 3 | [#228](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/228) | 0.16 wording people can read (WRITING.md, Gemini explainer, wording test) | done (#234) | — |
| 4 | [#229](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/229) | 0.16 study the 5-Star setup on every NSE stock | done (this PR) | — |
| 5 | [#230](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/230) | 0.16 Setup check on Instrument (size, no-edge odds, Kelly) | done (this PR) | — |
| 6 | [#231](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/231) | 0.16 Explore 5-Star watch | done (#236) | — |
| 7 | [#232](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/232) | 0.16 CHART-TO-QUANT.md and the AGENTS.md rules | done (#236) | — |
| 8 | [#257](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/257) | 0.18 asset classes, real costs by Indian route, cards by class | done (#260) | — |
| 9 | [#258](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/258) | 0.18 results in rupees for foreign-currency instruments | done (#261) | — |
| 10 | [#259](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/259) | 0.18 Explore Currencies and Metals & energy, Today, home, Plan | done (this PR) | — |
| 11 | [#263](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/263) | 0.19 physics: plan, doc skeleton, Brownian check and diffusion | done (#269) | — |
| 12 | [#264](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/264) | 0.19 physics: fat tails (power law, extreme value theory) | done (#270) | — |
| 13 | [#265](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/265) | 0.19 physics: random matrices (real vs noise correlations) | done (#271) | — |
| 14 | [#266](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/266) | 0.19 physics: mechanics (square-root impact in orders) | done (#272) | — |
| 15 | [#267](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/267) | 0.19 physics: statistical mechanics (entropy, temperature) | done (#273) | — |
| 16 | [#268](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/268) | 0.19 physics: aftershocks, the synthesis and the Guide section | done (#274) | — |
| 17 | [#275](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/275) | 0.20 the lean: Buy now / Wait / Avoid with its record | done (#281) | — |
| 18 | [#276](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/276) | 0.20 serve the lean, sparklines and cost of ₹10 lakh | done (#282) | — |
| 19 | [#277](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/277) | 0.20 UI kit: cards, badges, lights, meters, sparklines, tiles | done (#283) | — |
| 20 | [#278](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/278) | 0.20 Instrument: decision card, tiles, How it moves | done (#283) | — |
| 21 | [#279](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/279) | 0.20 Today cards by lean; Explore lean, sparkline and cost columns | done (#284) | — |
| 22 | [#280](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/280) | 0.20 Plan and Compare cards, News lights, Guide, open UI fixes | done (0.22: #292–#298) | — |
| 22a | — | 0.21 news, rates and commodity moves change the action ([plan](plans/phase-0.21.md)); the owner's 5 Dec rounds also shipped in #285 and #287 | done (#288–#291) | — |
| 22b | — | 0.22 bug hunt ([plan](plans/phase-0.22.md)): routing, charts everywhere, Compare, Your mix, Plan with today's leans, a live brief, news without the wait | done (#292–#298) | — |
| 22c | — | Next: a news tie counts only when the share moves *with* the asset (today a −1.2× bank beta turns IT shares to Buy now on bad bank news: sector rotation, not a channel); check flip counts on production after | done (#323: same-sign ties only, news only lowers a lean) | — |
| 22d | — | 0.23 housekeeping and the owner's 15 points ([plan](plans/phase-0.23.md)): every open bug and P1, News as a screen, Explore and Compare in plain words, Holdings with a hedge, chart tools, a Plan you can steer (intraday, pools, weights, a fan) | done (#301–#311, #312) | — |
| 22e | [#313](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/313) | 0.24 day trade today: live picks with orders and a scored record ([plan](plans/phase-0.24.md)) | done (#316) | — |
| 22f | [#314](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/314) | 0.24 Sell now: live alert when a price breaks its stop | done (#317) | — |
| 22g | [#315](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/315) | 0.24 chart tools: 5–200 averages, Bollinger, VWAP, RSI, MACD, levels, consolidation | done (#319) | — |
| 22h | [#320](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/320) | 0.25 penny shares and multibaggers: study, safer list, small-cap window, Explore view ([plan](plans/phase-0.25.md)) | done (#321) | — |
| 22j | — | 0.26 reasoned suggestions ([plan](plans/phase-0.26.md)): live check, logic fixes, company facts, Buy today with four-sided reasons, today's close odds, plain penny answer, charts vs maths, why for every share | done (#322–#329) | — |
| 22k | — | Next (0.26 left over, reasons in the plan): Gemini reads material NSE filings (needs Gemini capacity; 503s on 8 Dec); a multibagger watch from quarterly profit growth (needs a quarterly history study first); Sell now and day trades inside Buy today's panel | `agent-ready` | — |
| 22l | — | 0.27 honest numbers ([plan](plans/phase-0.27.md)): instant search, the most probable result, the corporate-action fix (every study rerun), a few days / a month / 3 years against the index fund, the business against its industry, every market by what it is | done (#331–#336) | — |
| 22m | — | Next (0.27 left over, reasons in the plan): Buy today as a basket with single-pick odds; a US lean study before a US Buy today and US close odds; test the business reasons once the book holds a year | done in 0.28 (#341 basket; US lean study: no edge) | — |
| 22n | — | 0.28 housekeeping, sources, proof rule, every market ([plan](plans/phase-0.28.md)): retired code removed, NSE files back Yahoo, US 23/5 sessions, Experimental, multibaggers by business numbers, the US lean tested | done (#338–#342) | — |
| 22o | — | Next (0.28 left over, reasons in the plan): broker live ticks (owner's Upstox or Angel One key), NSE XBRL results parser, Stooq and FRED as second sources (owner's free keys), health row per source | `needs-owner` (keys), then `agent-ready` | — |
| 22p | — | 0.29 the owner's 11 Dec points ([plan](plans/phase-0.29.md)): Explore sees today, the Plan per period, NYSE and NASDAQ boards, penny shares with potential (NSE and US), intraday signals (NSE, US, currencies), all tested first | done (#343–#345) | — |
| 22q | — | 0.30 the traders' structure method (CHART-TO-QUANT §21: none of 72 variants passed), boards that survive restarts, a UI walk ([plan](plans/phase-0.30-0.32.md)) | done (#348–#351) | — |
| 22r | — | 0.31 a Day trading screen that always shows data; seven indicator rules on every bar size (§22: none of 270 passed); five years of NSE minutes from Upstox (none of 84 passed; the 1-minute gap fade was the auction print); the forecast seeded with the symbol asked for | done (#352–#355) | — |
| 22s | — | 0.32 the +10%-a-day goal simulated as stated (§23: the rules that reach +10% most often lose the most); the 14 Dec live check's fixes; news context only; leans on Indian listings only; the lean's live record | done (#356–#358) | — |
| 22t | — | 0.33 the Brief's figures tied to what they describe; a 30-point no-trade band for the holder rule (#92); the S&P 500 reversal tested on point-in-time members (§24); five screens walked; housekeeping ([plan](plans/phase-0.33.md)) | done (#361, #362, this PR) | — |
| 22u | — | 0.34 live intraday rules judged on their own record by sessions; the Brief's lead written with tokens the app fills; the holder band's retest wired up; the owner's "stagnant penny share" rule tested (§25) ([plan](plans/phase-0.34.md)) | done (#366–#370) | — |
| 22v | — | June 2027: the holder band retest decides 20% or 30% on 120+ NSE sessions after 16 Dec 2026 (`holder_band --since 2026-12-17`, rule in the plan) | waiting for data | 120 sessions |
| 22w | — | 0.35 Explore sorts the rows on screen at once, says when the full sort failed, and words a reversed sort; CI runs only what a PR touches; the merge chain needs every check to pass | done (#370, #371) | — |
| 22x | — | 0.36 a Brief lead that passed stays up all day (refilled by market); ROADMAP and issue labels brought into step; then #71 chrono, #87 → #88 ([status and plan](plans/phase-0.36.md)) | done (#372; #373 in review) | — |
| 22y | — | 0.37–0.41 the zero-to-hero plan: intraday and swing focus, browser first, failures with guards, one checked maths library, the formula book, a time-gated research engine, §26 validation, the app refocused (rows 38–59; [plan](plans/phase-0.37.md)) | in progress | — |
| 22i | [#318](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/318) | audit_live: USDINR=X differs since 8 Dec (not a code change; same from production's commit) | done (#322; audit all OK since) | — |
| 23 | [#238](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/238) | 0.17 delayed feeds (BSE, CME) labelled as delayed, not live | done (#260, #302) | — |
| 24 | [#239](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/239) | 0.17 production speed in market hours (smoke test fails on warm analyze) | done (#304; smoke passed in NSE hours on 8 Dec) | — |
| 25 | [#240](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/240) | 0.17 Gemini news reader: keep partial replies, smaller batches on timeout, health records success | done (#301) | — |
| 26 | [#242](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/242) | 0.17 web app starts in seconds (compressed wasm, progress, no console spam) | done (#303) | — |
| 27 | [#251](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/251) | 0.17 hedge a holding or a mix (β hedge, basis risk), with a CHART-TO-QUANT entry | done (#309: NIFTY futures, β × value) | — |
| 28 | [#241](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/241) | 0.17 Today rows never silently stale | done (#301) | — |
| 29 | [#250](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/250) | 0.17 JSON 401 for API calls without a token | done (#301) | — |
| 30 | [#244](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/244) | 0.17 warnings dated by their file, not "today" | done (#301) | — |
| 31 | [#245](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/245) | 0.17 warnings: no pump alarms on ETFs | done (#301) | — |
| 32 | [#246](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/246) | 0.17 brief: no chances from 1–3 independent periods | done (#301) | — |
| 33 | [#243](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/243) | 0.17 Compare in plain words | done (#308) | — |
| 34 | [#247](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/247) | 0.17 Explore periods include today's live move | done (#302) | — |
| 35 | [#252](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/252) | 0.17 stream ticks complete; BSE close range | done (#301) | — |
| 36 | [#248](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/248) | 0.17 news list never jumps | done (#302) | — |
| 37 | [#249](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/249) | 0.17 tab strip never clips a label | done (#302) | — |
| 38 | [#374](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/374) | 0.37 docs/FAILURES.md: every failure with its root cause and a guard that exists | `agent-ready` | — |
| 39 | [#375](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/375) | 0.37 one maths library (EWMA, variance, quantile, z values, days a year, ATR, RSI, costs) | `agent-ready` | — |
| 40 | [#376](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/376) | 0.37 independent reference checks (deflated Sharpe, target_first, ATR, RSI, bridge, BGK, HAR, event study, PBO) | `agent-ready` | — |
| 41 | [#377](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/377) | 0.37 docs/FORMULAS.md: every formula from first principles | `agent-ready` | — |
| 42 | [#378](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/378) | 0.37 Brief lead: keep named markets, no doubled words, the right note | `agent-ready` | — |
| 43 | [#173](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/173) | 0.37 constants register for gm-api (the UI half was already enforced by `tokens::tests`) | in review (#373) | — |
| 44 | [#379](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/379) | 0.38 a time-gated replay engine shared by studies and live signals | `agent-ready` | — |
| 45 | [#380](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/380) | 0.38 evaluation kit: walk-forward, CPCV, PBO, deflated Sharpe, Holm over a tries ledger | `agent-ready` | — |
| 46 | [#381](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/381) | 0.38 CHART-TO-QUANT §26: intraday and swing validation (tests A–G) | `blocked` | #379, #380 |
| 47 | [#382](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/382) | 0.39 remove long-term content and clutter (13 screens → 9) | `agent-ready` | — |
| 48 | [#383](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/383) | 0.39 My trades: the tracker, stored in the browser (supersedes #93) | `agent-ready` | — |
| 49 | [#384](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/384) | 0.39 risk levels and capital tiers | `agent-ready` | — |
| 50 | [#385](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/385) | 0.40 the intraday planner and live signals, after §26 | `blocked` | #381 |
| 51 | [#92](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/92) | 0.41 sizing bounds within the risk levels (rebalancing shipped in #362) | `agent-ready` | — |
| 52 | [#9](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/9) | 0.41 "Is it working?": Yahoo, Upstox and stream health | `agent-ready` | — |
| 53 | [#94](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/94) | 0.41 a link from each panel to How it works | `agent-ready` | — |
| 54 | [#176](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/176) | 0.41 investor-formula scores, as swing context (honest about Yahoo's 4 years) | `agent-ready` | — |
| 55 | [#82](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/82) | 0.41 SEC EDGAR filings (to a file on /data) | `agent-ready` | — |
| 56 | [#84](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/84) | 0.41 link events to instruments by exact identifiers | `blocked` | #82 |
| 57 | [#13](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/13) | 0.41 event markers and a CAR chart on Instrument | `blocked` | #84 |
| 58 | [#88](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/88) | 0.41 DCF: deprioritised (long-term valuation, outside the intraday and swing focus); parent #66 | deprioritised | owner |
| 59 | [#71](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/71) | 0.41 replace chrono: deferred (about 600 uses, informational advisory; reasons on the issue) | deferred | a vulnerability |

No P0, P1 or owner-input issue is open once 0.14's PRs land: every owner-input issue was decided
on 30 Nov ([decisions](plans/decisions-0.14.md)). Not built yet, with the reason: conformal
correction of the bands (filtered replay already fixes most short-period misses).

## Dependencies

```mermaid
flowchart LR
    subgraph now["Ready now"]
        I173["#173 constants"]; I71["#71 chrono"]; I9["#9 ops panel"]; I94["#94 guide links"]
        I92["#92 sizing"]; I82["#82 EDGAR"]; I93["#93 saved portfolios"]
    end
    I86["#86 fundamentals"] --> I87["#87 metrics"] --> I88["#88 DCF"]
    I86 --> I176["#176 investor formulas"]
    I84["#84 entity linking"] --> I13["#13 event views"]
```

## Principles every item follows

These are the six in [AGENTS.md](../AGENTS.md#principles-non-negotiable): distributions not
calls, models earn their place out of sample, cite or calibrate, visible provenance, and a pure
domain layer. No live order placement, ever.

## Operating rule (from v0.1.0)

Do not add live network calls, clocks, random identifiers or database writes to the domain
scoring path. External inputs are collected upstream and passed in as explicit facts.
