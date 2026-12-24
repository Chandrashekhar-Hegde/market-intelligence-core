# Plans

Design plans for the project, kept in the repo so humans and AI agents work from the same
thinking. **The rule:** a plan is committed before significant work starts, and is marked
**Done** or **Superseded** when it ships. GitHub issues hold the executable work packages; plans
explain the *why* and the *order*.

| Plan | Date | Status | Issues / PRs |
|---|---|---|---|
| [Phase 0 roadmap: from fixture console to live quant analysis](2026-11-22-phase-0-roadmap.md) | 2026-11-22 | Shipped (0.1–0.5) | PRs #72–#78 |
| [Make it live: real data in the UI, local gate, board](2026-11-24-live-data-and-gate.md) | 2026-11-24 | Done | PRs #72, #76 |
| [Collaboration: plans, roadmap and work packages on GitHub](2026-11-25-collaboration.md) | 2026-11-25 | Done | #95, #97 |
| [Phase 0.6: live data and validated advice](phase-0.6-advice.md) | 2026-11-26 | Done | #102–#106 |
| [Phase 0.7: find any listing, understand the advice, real forecasts, news](phase-0.7.md) | 2026-11-27 | Done | #115–#120, #122 |
| [Phase 0.8: today's actions, every asset, news desk, live probabilities, modular UI](phase-0.8.md) | 2026-11-27 | Done | #130–#137 |
| [Phase 0.9: actions that mean something, numbers from data, Gemini](phase-0.9.md) | 2026-11-27 | Done | #144–#150 |
| [Phase 0.10: does the advice pay, at every holding period?](phase-0.10.md) | 2026-11-28 | Done | this PR |
| [Phase 0.11: readable actions, Gemini, short horizons, native desktop app](phase-0.11.md) | 2026-11-28 | Done | #153–#156 |
| [Phase 0.12: interactive UI, P&L after costs, is the maths real, whole exchange, planner](phase-0.12.md) | 2026-11-28 | Done (replay and live checks open: #163, #164) | #157–#162 |
| [Phase 0.13: one GPUI app for desktop and web](phase-0.13.md) | 2026-11-29 | Approved | #165–#173 |
| [Phase 0.14: how the forecasts are made, why, and what comes next](phase-0.14.md) | 2026-11-30 | Approved | #174, #191–#193 |
| [Phase 1: real events and fundamentals](phase-1-events-and-fundamentals.md) | 2026-11-25 | Planned | #64, #67, #80–#88, #13, #17, #65, #66 |
| [Phase 2: portfolio, accounts, broker data](phase-2-portfolio.md) | 2026-11-25 | Planned | #91–#93, #89, #90, #18, #68, #69, #70 |
| [Phase 0.16: live prices fixed, plain wording, the 5-Star Setup in numbers](phase-0.16.md) | 2026-12-03 | Approved | see ROADMAP |
| [Phase 0.20: when to buy (graded leans), and a UI as good as the maths](phase-0.20.md) | 2026-12-04 | Shipped | #275–#284 |
| [Phase 0.21: news and market moves change the lean](phase-0.21.md) | 2026-12-05 | Superseded (news only holds a lean back since 0.26) | #285–#291 |
| [Phase 0.22: bug hunt](phase-0.22.md) | 2026-12-05 | Shipped | #292–#298 |
| [Phase 0.23: the owner's 15 points](phase-0.23.md) | 2026-12-06 | Shipped | #301–#312 |
| [Phase 0.24: day trades, Sell now, chart tools](phase-0.24.md) | 2026-12-07 | Shipped | #316, #317, #319 |
| [Phase 0.25: penny shares and multibaggers](phase-0.25.md) | 2026-12-07 | Shipped; its "next 10×" score failed | #321 |
| [Phase 0.26: reasoned suggestions](phase-0.26.md) | 2026-12-08 | Shipped | #322–#330 |
| [Phase 0.27: honest numbers, the business, every market](phase-0.27.md) | 2026-12-10 | Shipped | #331–#337 |
| [Phase 0.28: housekeeping, sources, the proof rule, every market](phase-0.28.md) | 2026-12-11 | Shipped | #338–#342 |
| [Phase 0.29: the Plan per period, the US as a primary market, penny shares and intraday](phase-0.29.md) | 2026-12-11 | Shipped | #343–#345 |
| [Phases 0.30–0.32: structure, day trading on every timeframe, the owner's daily target](phase-0.30-0.32.md) | 2026-12-14 | Shipped | #348–#358 |
| [Phase 0.33: the Brief's figures, a holder no-trade band, the US reversal, housekeeping](phase-0.33.md) | 2026-12-16 | Shipped | #361, #362, and this PR |
| [Phase 0.34: live-judged intraday rules, slot-filled Brief leads, the band retest, no stagnant penny shares](phase-0.34.md) | 2026-12-17 | Shipped | #366–#370 |
| [Phase 0.36: where the app stands, and the next batch](phase-0.36.md) | 2026-12-18 | In progress | this PR and after |
| [Phase 0.37–0.41: zero to hero, intraday and swing, browser first](phase-0.37.md) | 2026-12-21 | In progress | #374–#385 |
| [Phase 0.44: the UI against the owner's rules, old and new; day trades on Live](phase-0.44.md) | 2026-12-24 | In progress | PR 1 (Live); the fold after the session |

Decision documents (`decision-*.md`) are added here by the research issues (#83, #85, #89, #65).

## Writing a new plan

1. Copy the shape of an existing plan: goal, a picture of the dependencies, steps in order (each
   one an issue), cross-cutting rules, and "done when".
2. Open one issue per step from the **Work package** template, then link the issues in the plan.
3. Add a row to this table and to [ROADMAP.md](../ROADMAP.md) in the same PR.
