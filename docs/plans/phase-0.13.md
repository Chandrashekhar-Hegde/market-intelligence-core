# Phase 0.13: one GPUI app for desktop and web (answers first, then the plan)

**Status:** approved 2026-11-29; done 2026-11-29 (U1–U6, #172, plus the search backups #181). Issues: parent #165; U1 #166, U2 #167, U3 #168, U4 #169, U5 #170, U6 #171; seed policy #172; constants register #173; then #174 (0.14 warnings), #175 (0.15 horizon diversification, after #163 replay), #176 (0.16 investor formulas). Open checks from 0.12: #163 (planner replay), #164 (NSE-hours checks).

## Context
- **Where we are:** Phase 0.12 is live (PRs #157–#162).
- **Today there are two different UIs:**
  - a GPUI desktop app (`apps/desktop`, gpui-kit 0.11);
  - a React web app (`apps/web`).
- **They have drifted apart:**
  - the web app has no Explore, Plan or probability mountain;
  - the desktop app has no Compare or Guide;
  - the Monte Carlo future-paths chart was removed from both;
  - dark mode only follows the system setting.
- **The owner wants:**
  - one GPUI UI that looks identical on desktop and web, with proper app chrome (dockable panels that can be shown or hidden, toggle switches, a settings page, a dark/light switch that covers the charts);
  - the Monte Carlo futures chart back, with 1D / 1W / 1M / 1Y / 5Y ranges and three highlighted futures;
  - no hard-coded numbers;
  - answers on the seed of 42;
  - status, documentation and issues saved first.
- **What follows the UI, in order:** the warning system, horizon-specific diversification, and the investor-formula expansion.

## Part A: answers to the owner's questions

### Can GPUI Kit render the web app too? Yes, with one proven risk to test first
- `gpui-kit` 0.11, which we already use and which is published by Longbridge, compiles to `wasm32-unknown-unknown`.
  - In the browser it runs through its web platform (`gpui_kit::web` → `gpui-pre-web`).
  - It draws on a canvas with WebGPU, falling back to WebGL2.
  - It is the same widget code as the desktop app, so one codebase can give identical pixels.
- Its own guide (gpui-kit.com/docs/webassembly) labels web support **"showcase only: not yet validated for full apps"**. The known limits:
  - one window per tab, so dialogs use `Root`;
  - fonts must be bundled (`include_bytes!`);
  - text input goes through a hidden HTML field;
  - a canvas is weaker for screen readers;
  - networking must go through the browser's `fetch`. Our desktop app's blocking HTTP client, `ureq`, will not work there.
- Longbridge Pro, Longbridge's own trading app, is built on gpui-component (which `gpui-kit` bundles): dock, panels, tabs, sidebar, switches, charts, tables, notifications, title bar and settings. We use the same components.
- **So step 1 is a 1–2 day proof run.** Our real app is built to wasm and served by `gm-api`.
- **Pass criteria:**
  - Today, Instrument, Plan and Explore render in Chrome and Safari;
  - typing in the inputs works;
  - data loads through `fetch` with the sign-in cookie;
  - the download is under about 15 MB compressed;
  - it is ready in under 3 s on a warm load.
- **If it passes:** the React app is deleted and GPUI is the only UI.
- **If it fails:** I report exactly what broke. My recommended fallback is a desktop-only app plus a frozen, read-only web page, until GPUI's web support matures.

### Why the seed is 42, and does it need to be truly random?
- **Why 42:** the seed is fixed (`unwrap_or(42)` in `gm-api/src/lib.rs` lines 910 and 1162) so the same data gives the same answer. That makes:
  - tests reproducible;
  - two people looking at the same stock see the same numbers.
  It is not what makes a forecast current. **The inputs do that:** today's live price and the latest returns are fed in on every request. The seed only decides which of countless equally likely shuffles is drawn.
- **Is true randomness needed? No.**
  - With 10,000 paths, changing the seed moves a 5–95% range by about ±0.3 percentage points of probability. That is noise, not information.
  - Truly random seeds would make the numbers flicker on every reload, with no gain in accuracy.
- **What changes:**
  - The literal 42 goes.
  - The seed is **derived from the data itself**: a hash of the symbol, the last close date and the live price. Every new price gives a fresh, independent draw, and the same data still gives the same answer.
  - Each fan shows its own Monte Carlo error ("±0.3 in 100 from simulation").
  - An optional `seed=random` (OS entropy, API layer only, so the maths crate stays pure) is available for anyone who wants to see the noise.

### No hard-coded numbers
- `docs/CONSTANTS.md` plus a test already enforce this for `gm-domain`. The test will be extended to `gm-api`, where literals like 42, 2000 paths, `HISTORY` and the cache ages live.
- In the UI, every size, gap and colour moves into one design-token module (`ui/tokens.rs`) on the theme. Screens use tokens, never bare `px(1080.)`.

### "Where there's smoke, there's fire": a warning system (phase 0.14, after the UI)
It is evidence-based, like everything else:
- **Smoke detectors, computed per stock every scan and compared with the stock's own history:**
  - traded volume against its median (z-score);
  - the overnight gap;
  - jumps in GARCH conditional volatility;
  - a burst of news on the stock or its industry;
  - the stock moving apart from its sector.
- **Research first:** on 10 years of bhavcopy plus the news archive, measure whether a detector firing came before a large move (more than 2 daily σ in the next 1–5 days) more often than chance. Measure the hit rate and the false-alarm rate per detector.
- **What the app shows:**
  - "Unusual activity: volume 6× normal, 14 headlines in 2 h" with the measured hit rate.
  - It escalates to "sell now / buy now" only for detectors that proved themselves out of sample, the same rule as calls today.
- Literature for why this can work: abnormal volume often runs ahead of news (Meulbroek 1992 on informed trading; Llorente et al. 2002).

### Strategy expansion (phase 0.16)
- **Fundamentals-based scores**, each back-tested on the whole NSE before it may rank stocks:
  - Buffett-style quality (ROE, ROIC, owner earnings, low debt);
  - Piotroski F-score;
  - Greenblatt's Magic Formula;
  - Graham number;
  - Altman Z (distress);
  - Beneish M (earnings manipulation).
- They need a fundamentals source, which is the owner decision #85, still open.
- **Price-based ideas from quant research:** quality-minus-junk, betting-against-beta, time-series momentum (Moskowitz–Ooi–Pedersen), the HMM regime model (#67).

### Diversification that depends on the amount and the time (phase 0.15)
- The planner's choices will change with the period:
  - **1 day / 1 week:** cash-like funds, ETFs.
  - **1 month / 6 months:** ETFs, gold, low-volatility.
  - **12 months / long-term:** index funds, the momentum lean, later the quality scores.
- The number of holdings will change with the amount, because of the per-stock charges.
- **The honest limit stays visible:** no tested method picks *which single stock* wins over days. Short-term diversification therefore means funds and ETFs, and the app says why.

## Part B: the plan

### Step 0. Save the state first (one docs PR, before any UI work)
- **Docs:**
  - `docs/ROADMAP.md`: add 0.11 and 0.12 to Done (#153–#162) and the new ordered queue below;
  - `docs/HISTORY.md`: a 0.12 entry with the research results;
  - `AGENTS.md`: snapshot and repo map (Plan, Explore, the planner);
  - `docs/plans/phase-0.13.md`: this plan.
- **New GitHub issues, each written as a full work package:**
  - (a) walk-forward replay of the planner's past picks against one ETF, 1/N and an FD;
  - (b) Monday NSE-hours checks: live close range, the 1-day P&L moving with the price, the brief refreshing only on change;
  - (c) 0.13 UI parent plus children U1–U6 below;
  - (d) seed policy (data-derived seed, MC error shown);
  - (e) constants register extended to `gm-api` and UI tokens;
  - (f) warning-system research and alerts (0.14);
  - (g) horizon- and amount-specific diversification (0.15);
  - (h) investor-formula scores (0.16, blocked on #85).
- Close what 0.12 finished: #45, the bhavcopy fallback, shipped as the exchange store. Comment on partly done issues.
- Keep the private project board in step.

### 0.13: one GPUI app (UI first, as the owner asked)
Each step is its own PR with the gate, deploy, production smoke and screenshots.

**U1. Proof run: our app in the browser**
- **Crate split:**
  - move the views into a library (`apps/desktop/src/lib.rs`);
  - `main.rs` (desktop) and a `#[wasm_bindgen] run()` entry for web both call one `app::open(cx)`.
- **Networking:** replace `ureq` with GPUI's own HTTP client (`cx.http_client()`; fetch on web, native on desktop), so there is one async code path in `api.rs`. Disk cache on desktop, `localStorage` on web, behind one tiny trait.
- **Settings:** environment variables become a settings store (desktop: a file; web: URL and `localStorage`).
- **Build:** `wasm-bindgen --target web`, bundled fonts, a minimal `index.html` loader. `gm-api` serves the output at `/` from `WEB_ASSETS_DIR`, with the same cookie gate.
- **Decide against the pass criteria in Part A, then report before U2.**

**U2. App chrome on gpui-component, the Longbridge Pro layout**
- `TitleBar` with a theme switch;
- a collapsible `Sidebar`;
- a `DockArea` whose panels (watchlist, chart, the futures fan, P&L, news, the maths scoreboard) can be opened, closed, resized and re-docked, with the layout saved;
- `Switch` toggles for show/hide sections;
- a `StatusBar` showing data age, stream state and the reader's state;
- `Notification` for errors and, later, alerts;
- a **Settings** page (`setting` module): theme (system / light / dark), API address, default amount, loss limit, horizon.

**U3. One theme everywhere**
- `Theme::change(ThemeMode)` plus `sync_system_appearance`.
- Every colour, including chart candles, fan bands, mountain bars and red/green, comes from `cx.theme()`.
- `ui/tokens.rs` holds all sizes and spacing. Verified by screenshots of every screen in both modes.

**U4. The futures chart is back**
- The data already exists in `/analyze` → `projections[]`: `fan` quantiles, `sample_paths`, `typical_path`.
- **Range tabs** 1D / 1W / 1M / 3M / 1Y / 5Y set the horizon, and the API horizons are extended to 1, 5, 21, 63, 250 and 1,250 days.
- **The chart shows:**
  - candles of the past;
  - the 5–95% and 25–75% bands;
  - about 30 faint sample futures;
  - **three highlighted futures:** the *typical* one (closest to the median, already computed) and a *good* and a *bad* one (the simulated paths closest to the 90th and 10th percentile tracks), each labelled with its end value and its chance;
  - hover shows the value on any day.
- **Ranges beyond 3 months are labelled "not tested: only N separate periods in 10 years".** This follows principle 1: calls only when proven.
- The seed change from Part A lands here.

**U5. Parity: everything in one app**
- Port what only the web app has: Compare (rebased chart, correlation heatmap, pairs) and the Guide.
- Today, Instrument, Explore, Plan, Your mix and the News desk already exist in GPUI.

**U6. Retire React, one release path**
- Delete `apps/web` React code, its Vitest and Playwright suites, and oxlint.
- **Replacement tests:**
  - `gpui_kit::test` UI integration tests (headless windows, simulated clicks and typing, state checks) for every screen, run on both builds;
  - one browser smoke test that loads the wasm page, waits for the first frame and screenshots it.
- **Builds:**
  - the Dockerfile builds the wasm bundle, so every merge to `main` updates web and desktop from the same code;
  - CI builds the desktop app for macOS and, in a release job, a packaged `.app` / `.dmg`.
- Update the docs (AGENTS setup and commands, TESTING, STATUS) and the gate script. The axe accessibility check is replaced by GPUI's accessibility snapshot checks, and the canvas limitation is noted.

### After the UI, in order
- 0.14 warning system;
- 0.15 horizon- and amount-specific diversification, plus the planner replay;
- 0.16 investor-formula scores once a fundamentals source is decided.

## Files that change most
- `apps/desktop/` becomes the single app:
  - `src/lib.rs` (new), `main.rs`, `web.rs` (new);
  - `api.rs` (async client);
  - `chart.rs` (fan, three futures);
  - `ui/tokens.rs` (new), `shell.rs` (new: dock, sidebar, title bar, settings);
  - the existing screens.
- `crates/gm-api/src/lib.rs`: seed derivation, horizons, serving the wasm bundle.
- `crates/gm-domain/src/analysis/montecarlo.rs`: good and bad highlighted paths, MC error.
- `Dockerfile`, `scripts/check.sh`, `.github/workflows/ci.yml`.
- `docs/{ROADMAP,STATUS,HISTORY,API,METHODOLOGY,CONSTANTS,TESTING}.md`, `AGENTS.md`.
- `apps/web/`: deleted in U6.

## Verification
- **Every PR:** `scripts/check.sh` green and CI green on Ubuntu and macOS.
- **Screenshots** of every screen in light and dark, on desktop (Metal) and in Chrome (wasm), compared side by side for sameness.
- **UI integration tests:** theme toggle, panel open and close, range tabs changing the fan, typing an amount in Plan.
- **Domain tests:**
  - the good, typical and bad paths are ordered and come from the simulated set;
  - the data-derived seed is the same for the same data and differs when the price changes;
  - the Monte Carlo error is within its stated bound.
- **Production:** deploy, the smoke script extended to fetch `/` (the wasm loader) and the bundle, then a real browser load of the live URL.

## Not doing (with reasons)
- **Truly random seeds by default:** they add flicker, not accuracy (Part A).
- **Calls from the warning system before its detectors are tested:** principle 1.
- **Short-term single-stock picking for diversification:** no tested edge (0.11–0.12 research).
