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

## Next, in order

| Order | Issue | Goal | State | Blocked by |
|---|---|---|---|---|
| 1 | [#166](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/166) | U1: our GPUI app in the browser (wasm proof run, go / no-go) | `agent-ready` | — |
| 2 | [#164](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/164) | Watch the live parts in NSE hours (close range, 1-day P&L, brief refresh, evening bhavcopy) | `agent-ready` | a trading day |
| 3 | [#167](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/167) | U2: app chrome (dock panels, sidebar, toggles, settings, status bar) | `blocked` | [#166](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/166) |
| 4 | [#168](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/168) | U3: one light/dark theme everywhere, design tokens | `blocked` | [#167](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/167) |
| 5 | [#172](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/172) | Seed from the data, Monte Carlo error shown | `agent-ready` | — |
| 6 | [#169](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/169) | U4: futures chart back (1D–5Y, three highlighted futures) | `blocked` | [#168](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/168), [#172](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/172) |
| 7 | [#170](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/170) | U5: Compare and Guide in GPUI | `blocked` | [#167](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/167) |
| 8 | [#171](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/171) | U6: retire React; one release path | `blocked` | [#169](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/169), [#170](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/170) |
| 9 | [#173](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/173) | Constants register for `gm-api` and UI tokens | `agent-ready` | — |
| 10 | [#163](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/163) | Replay the planner's past picks | `agent-ready` | — |
| 11 | [#174](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/174) | 0.14 warning system: unusual activity before big moves | `blocked` | [#165](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/165) |
| 12 | [#175](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/175) | 0.15 diversification by amount and period | `blocked` | [#163](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/163), [#165](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/165) |
| 13 | [#176](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/176) | 0.16 investor-formula scores (Buffett, Piotroski, Greenblatt, …) | `blocked` | [#85](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/85), [#86](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/86) |
| 14 | [#109](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/109) | GDELT blocks Railway's IP (news works via Google News, ET, Mint); record real GDELT fixtures | `needs-owner-input` | — |
| 15 | [#45](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/45) | NSE bhavcopy: Yahoo cross-check and `/bars` fallback (parser and Railway reachability done in 0.12) | `agent-ready` | — |
| 16 | [#71](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/71) | Replace chrono (RUSTSEC advisory) | `agent-ready` | — |
| 17 | [#64](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/64) | Market-model event study (α + β, CAR significance) | `agent-ready` | — |
| 18 | [#91](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/91) | Portfolio risk from pasted holdings (stateless) | `agent-ready` | — |
| 19 | [#9](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/9) | Operations status panel: provider health, cache, stream | `agent-ready` | — |
| 20 | [#94](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/94) | Link each panel to its How it works section (good first issue) | `agent-ready` | — |
| 21 | [#67](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/67) | Two-state HMM regimes, kept only if validation says so | `agent-ready` | — |
| 22 | [#80](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/80) | Attach Postgres on Railway; event store | `needs-owner-input` (cost) | — |
| 23 | [#83](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/83) | Decide a lawful India announcements source | `needs-owner-input` | — |
| 24 | [#85](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/85) | Decide a free fundamentals source | `needs-owner-input` | — |
| 25 | [#89](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/89) | Decide the authentication approach | `needs-owner-input` | — |
| 26 | [#81](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/81), [#82](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/82) | GDELT news; SEC EDGAR filings | `blocked` | #80 |
| 27 | [#107](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/107) | Store daily news tone and test it as a trading rule | `blocked` | #80 |
| 28 | [#121](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/121) | Claude reads the news headlines | `needs-owner-input` (key) | — |
| 29 | [#84](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/84) | Link events to instruments | `blocked` | #81, #82 |
| 30 | [#13](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/13) | Event markers and CAR chart | `blocked` | #64, #84 |
| 31 | [#86](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/86) → [#87](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/87) → [#88](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/88) | Fundamentals provider → quality metrics → Monte Carlo DCF | `blocked` | #85, #80 |
| 32 | [#90](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/90) | Accounts and sessions; retire the shared token | `blocked` | #89, #80 |
| 33 | [#92](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/92) | Sizing and rebalancing ranges | `blocked` | #91 |
| 34 | [#93](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/93) | Saved portfolios | `blocked` | #90, #91 |
| 35 | [#18](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/18) | Broker holdings sync (read-only) | `needs-owner-input` (keys) | #93 |
| 36 | [#68](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/68) | Broker live ticks | `needs-owner-input` (keys) | — |

The 0.13 UI work comes first by the owner's priority (2026-11-29); see [plan](plans/phase-0.13.md). Parent [#165](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/165).

Parent issues that group the steps: [#17](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/17)
(events), [#66](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/66) (fundamentals),
[#69](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/69) (accounts),
[#70](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues/70) (portfolio).

## Dependencies

```mermaid
flowchart LR
    subgraph now["Ready now"]
        I45["#45 bhavcopy"]; I71["#71 chrono"]; I64["#64 event study"]; I91["#91 portfolio risk"]
        I9["#9 ops panel"]; I94["#94 guide links"]; I67["#67 HMM"]
    end
    subgraph owner["Owner decisions"]
        I80["#80 Postgres (cost)"]; I83["#83 India source"]; I85["#85 fundamentals source"]; I89["#89 auth"]
    end
    I80 --> I81["#81 GDELT"] & I82["#82 EDGAR"] & I107["#107 news tone rule"]
    I81 & I82 --> I84["#84 entity linking"]
    I64 & I84 --> I13["#13 event views"]
    I85 & I80 --> I86["#86 fundamentals"] --> I87["#87 metrics"] --> I88["#88 DCF"]
    I89 & I80 --> I90["#90 accounts"]
    I91 --> I92["#92 sizing"]
    I90 & I91 --> I93["#93 saved portfolios"] --> I18["#18 broker sync"]
```

## Principles every item follows

These are the six in [AGENTS.md](../AGENTS.md#principles-non-negotiable): distributions not
calls, models earn their place out of sample, cite or calibrate, visible provenance, and a pure
domain layer. No live order placement, ever.

## Operating rule (from v0.1.0)

Do not add live network calls, clocks, random identifiers or database writes to the domain
scoring path. External inputs are collected upstream and passed in as explicit facts.
