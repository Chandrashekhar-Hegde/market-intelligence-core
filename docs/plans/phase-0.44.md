# Phase 0.44: the UI against the owner's rules, old and new

Approved by the owner on 24 Dec 2026, 03:30 IST, after they rejected three earlier plans: "see
the old rules and the new rules and see what has been broken… verify what has to be broken now
as per the latest plans."

## 1. Context
The owner asked for:
1. a complete UI rework before the 24 Dec session, with research on the UI framework;
2. a fix for the Day trading screen: "When we click on that it does not go to any places. It
   does not take us to stocks and none of the results are actually shown. The charts… are not
   live" (and no buy-in, buy-out or stop-loss).

**The method:** every rule was read in its source (memory, AGENTS, plans 0.11–0.37,
CHART-TO-QUANT §26–§28, STATUS 0.37–0.43, ROADMAP) and put on a timeline. **A newer owner
direction wins over an older one.**

## 2. The timeline: old rules the newer ones replaced
| Old rule (date) | Newer rule (date) | Status |
|---|---|---|
| Native app, no browser (0.11, 28 Nov) | The browser is the product (0.37, 21 Dec) | Replaced; GPUI stays as the technology |
| News votes in advice (27 Nov, 5 Dec) | News is context only; leans on Indian listings only (14 Dec) | Replaced |
| Horizons up to 3 years (5 and 10 Dec) | No long-term content (0.37 §6) | 3-year parts replaced |
| Day-trade answers wanted (0.11) | No intraday rule earns its costs; "none will be shown as a signal" (§26, 22 Dec) | Replaced, then reshaped below |
| §26 "none shown as a signal"; 0.37 "nothing the user can't act on" | "Every trading solution is built on the Live screen… the trades drawn on them" (23 Dec); the owner wants buy-in, buy-out and stop-loss on day-trade results (24 Dec) | **Amended:** paper trades with their record on Live, outlined, never a call (§26 note) |
| 0.37's nine screens | Five screens (Today, Share, Markets, Experimental, Settings) plus Live (22–23 Dec) | Replaced; #403's "More" fold is a halfway house |
| Never build toward a daily target (14 Dec) | +10% a trade with the loss capped by the level; stay out in a storm (§28, 22–23 Dec) | Reconciled: per-trade target at capped risk, tested in §28; no daily-% promise on screen |
| Plan's goal planner | The trade planner (0.37 §6, #385); Live 0.43 shows each level's stop, target and day limit | The goal parts go |

### Still in force
- **Principle 1 core:** calls only from proven rules; leans outlined with their record; records
  name their market.
- **Words:** ₹ and %; chances as % of what; meaningful terms kept.
- **Layout:** the page never jumps; every screen has an address; the wheel scrolls the page.
- **Markets and levels:** the US is primary (lists split NYSE and NASDAQ; facts, not leans);
  the risk levels' numbers (0.37 §7).
- **Never:** orders; printed tokens.
- **Process:**
  - Rust only;
  - one PR per step, from main;
  - docs in the same PR;
  - the merge chain;
  - no deploys 08:45–15:35 IST;
  - no AI trailers;
  - a browser walk in Chromium and WebKit.
- **The beta's notice:** private beta with a "not SEBI-registered advice" notice (27 Nov).
- **Today's core:** the live desk brief (sell, buy and watch lists).

## 3. What has to change, per the latest plans
1. Day trading's trades go onto Live, clickable and drawn on the live chart. Its test results go
   to Experimental, and `#/daytrading` redirects to Live.
2. §26's "None will be shown as a signal" is amended (done in PR 1).
3. **"More" goes:**
   - My trades becomes part of Today (with #384's "Your day");
   - News is on Today's desk already (the headlines dock stays);
   - How it works becomes a Settings page (`#/guide` kept, for #94 and the smoke);
   - Plan's goal planner goes, and `#/plan` redirects to Live.
4. **Long-term remnants go (#382):**
   - Share's 1Y/5Y futures;
   - Share's "Your goal";
   - Settings' Planner page;
   - Plan's 1- and 3-year periods.

## 4. Old rules the app broke by accident
| Rule | Broken where | Fix |
|---|---|---|
| Not-SEBI-registered notice | Missing everywhere | One line on Today and Live (PR 1) |
| The page never jumps | `.ok()` turned errors into "Loading…" for ever (Live, Day trading, Experimental) | Live in PR 1 (FAILURES 2f); the rest with the fold |
| Cite or calibrate | "+0.17%, t 0.9" for the 09:20 day trade; the file says +0.14%, t 0.26 | Corrected in PR 1; Today's 0.84%/51% literals with #384 |
| Each answer once | Buy three times on Today; Share's answers three times | With #384 and the Share PR |
| Stay out in a storm (§28) | No storm check on Live | §28 round 6 first: it must be tested before it drives a trade |
| US primary; intraday on SPY/QQQ (0.37) | Live is NSE-only | After a session; the 0.43 rehearsal's US mode is the start |
| Stale facts | How it works lists old screens | Rewritten with the fold |

## 5. Research
- **The framework: stay on GPUI** (gpui-kit and gpui-component).
  - **The risk:** gpui-kit's own docs rate WebAssembly as "Showcase only: used to demonstrate
    components in a browser, not to ship web apps yet". They also warn:
    - it's painted into a canvas, with no web accessibility semantics;
    - one window;
    - fonts are bundled;
    - the gallery builds on nightly Rust.

    Source: https://gpui-kit.com/docs/webassembly and https://gpui-kit.com/docs/.
  - **Why it's acceptable:** our own proof run (0.13) passed, in Chromium and WebKit at 7.8 MB
    and about 2.5 s to start, and the app has served production since 29 Nov.
  - **The alternatives are weaker for a live canvas dashboard:**
    - Leptos was downgraded to "Assess" after its maintainer said it will be "lightly
      maintained";
    - Dioxus is "Trial", pre-1.0 with breaking minor releases;
    - egui is "Hold" for customer-facing work;
    - Iced is "Assess";
    - one benchmark gave Dioxus an 11.8× larger bundle than Leptos.

    Sources: decebaldobrica.com, 26 Aug 2026; setjoin/setjoin issue #618.
  - Switching means rewriting about 15,000 lines of UI.
- **The gpui-kit 1.1 upgrade** (from 0.11) crosses three breaking releases. Source:
  https://github.com/longbridge/gpui-kit/releases.
  - **0.12:** `gpui-pre` features, Wry 0.57, menu-item fields.
  - **0.13:** `open_window` is async; dialogs return ids.
  - **1.0:** official GPUI 0.3.0, `IconName` non-exhaustive, `SidebarMenu::children` appends,
    `Colorize::mix` reweighted.
  - **1.1:** no breaking changes.
  - It gets its own PR outside trading hours.
- **Trading-screen conventions:** clicking a list row updates the chart; positions and orders
  are drawn on the chart; lists are compact with a stable column order. Sources: TradingView
  trading-terminal docs; adminlte.io and nexusfi.com 2026 guides. Live already had the chart,
  its lines and click-to-select; Day trading had none of them.
- **The data:** `/api/v1/daytrading` already carries every trade (symbol, rule, side, entry,
  stop, minute in and out, last price, result, stopped).
  - None of these rules is proven: §20 0 of 18, §21 none of 72, §22 none of 354, §26 every rule
    lost; rows at t ≤ −2 are hidden.
  - These rules have no target: out at the stop or the time exit.

## 6. The work
- **PR 1, before the 24 Dec session** (no screen or route changes):
  - Live's "Other rules today" board (clickable, drawn on the live chart, ₹ at your level, the
    rule's record);
  - Day trading's 5- and 30-minute tabs point to Live;
  - a kept, dimmed board on a failed refresh;
  - the not-advice line;
  - the §26 note;
  - the corrected 09:20 record.
- **After the session, one PR each, from main:**
  1. merge the 0.43 US rehearsal;
  2. #382's remnants;
  3. the fold (§3);
  4. #384 Today;
  5. Share (chart under the answer, each answer once, one company card);
  6. Markets and Experimental tidy;
  7. later, each with its own test or plan first: the storm check, SPY/QQQ on Live, the
     gpui-kit upgrade.

## 7. Verification
- App tests, `scripts/check.sh`, and a browser walk in Chromium and WebKit with a
  cache-bypassing reload. The walk: Live → Other rules today → click a long, a short and a
  stopped trade → the chart and its lines → Open the whole answer → Back.
- After each deploy: the production smoke, `audit_live` and health.
