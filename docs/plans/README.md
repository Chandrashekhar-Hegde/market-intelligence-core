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
| [Phase 0.20: when to buy (graded leans), and a UI as good as the maths](phase-0.20.md) | 2026-12-04 | Approved | #275–#280 |

Decision documents (`decision-*.md`) are added here by the research issues (#83, #85, #89, #65).

## Writing a new plan

1. Copy the shape of an existing plan: goal, a picture of the dependencies, steps in order (each
   one an issue), cross-cutting rules, and "done when".
2. Open one issue per step from the **Work package** template, then link the issues in the plan.
3. Add a row to this table and to [ROADMAP.md](../ROADMAP.md) in the same PR.
