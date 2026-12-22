# AGENTS.md

Operating guide for anyone, human or AI agent, picking this repo up cold. Read this first, then
`docs/STATUS.md` (what works today) and
[docs/ROADMAP.md](docs/ROADMAP.md) (what's next, in order).
The history of how we got here is in `docs/HISTORY.md`.

## What this is

A hosted market-analysis app. A user types **any stock, index, ETF, fund, crypto or FX symbol on
any exchange** and gets the following, built on real data:
- a live quote and daily history, with data-quality checks;
- an evidence-based analysis: return distribution, predictability tests, GARCH volatility, Monte
  Carlo forecast ranges, VaR/ES and benchmark beta;
- **out-of-sample validation** of every forecast model against a baseline.

Forecasts are always distributions. Buy/Hold/Sell advice appears only when a signal has proven itself
out of sample on that instrument (Phase 0.6).

- **Live:** https://gm-api-production-911a7e90.up.railway.app (private beta, token-gated).
- **Repo:** https://github.com/Chandrashekhar-Hegde/market-intelligence-core.
- **License:** PolyForm Noncommercial. No paid features without revisiting the license.

## Principles (non-negotiable)

1. **Calls only when proven.** Every forecast is quantiles or a fan with a horizon. A Buy/Sell call
   comes only from a rule that passed an out-of-sample test, shown with its evidence (record,
   sample size, horizon); otherwise the app says so. The app advises; it never decides or places
   orders. **Frozen by the owner on 2026-12-10** (`docs/plans/phase-0.27.md` review):
   - Today and Instrument show only tested answers: proven calls, the **lean** (Buy now / Wait /
     Avoid, from trend, momentum, swings and a recent big fall, `analysis/lean.rs`, tested on NSE:
     Buy now +0.84% a month over the average share, t 2.9), the tested Sell now rules, and Buy
     today as a basket. A lean is drawn outlined and says "Not a proven edge".
   - News is **context only** (owner, 14 Dec 2026): it never changes a lean. Recorded news
     hold-backs did no better after their day (−0.03%, 42% beat costs), and on 14 Dec 107 leans
     were held back, some by headlines about other businesses. Would-be hold-backs are still
     recorded and scored. Company facts can still hold a lean back. The 5-Star check is not part
     of the lean (0.26).
   - The lean is given on **Indian listings only**: on the S&P 500 every lean group was flat
     (0.32). Its headline quotes the pooled NSE test, not the share's own "days like today",
     which did not predict.
   - Anything untested (day trades, news-moved leans, business reasons, multibagger candidates)
     belongs in an Experimental area with a forward scoreboard until it earns its place.
   - Records name the market they were tested on; elsewhere the app says "not tested on this
     market".
2. **A model earns its place.** It must beat historical simulation out of sample (Diebold–Mariano)
   and pass VaR backtests (Kupiec, Christoffersen). Otherwise the app says "no evidence".
3. **Cite or calibrate.** Every constant is estimated from data or cites a source, and is listed
   with its kind in `docs/CONSTANTS.md` (a test enforces it for `gm-domain`). No magic numbers.
4. **Provenance is visible.** Every result shows its source, fetch time and data-quality report.
5. **The domain is pure.** `gm-domain` never touches the network, the clock or unseeded randomness.
   Providers fetch, the API passes data in, and Monte Carlo uses seeded ChaCha8 (same seed gives
   byte-identical output).
6. **No live order placement.** `ExecutionMode::Live` stays disabled.
7. **Rust only, forever** (owner, 3 Dec 2026). App, API, domain, studies and audits are all Rust,
   and new studies are `gm-api` binaries (like `bin/five_star.rs`).
   - The old `scripts/research/*.py` are a frozen record; their results are quoted. Port one to
     Rust when it is next re-run.
   - **One exception, with its reason:** `scripts/gen_reference.py` stays Python. A maths check
     is only independent if a different implementation (scipy, statsmodels, arch) produces the
     reference. It makes test data, never shipped code.
   - The gate's shell scripts stay.
8. **Words people can read.** Every number on screen says what happened in rupees or %, out of
   what, how sure we are, and what to do. Jargon appears only under "How this is worked out".
   Rules: [docs/WRITING.md](docs/WRITING.md). Gemini words an answer (`POST /api/v1/explain`), the
   app's own sentences are the fallback, and every number Gemini writes must come from the facts.
9. **Chart to quant.** A trading idea from a person or a book gets an entry in
   [docs/CHART-TO-QUANT.md](docs/CHART-TO-QUANT.md) before it can drive a call. The entry has six
   headings: original idea, what we did, the maths, who it comes from, references, and the result
   on NSE. References go in `docs/REFERENCES.md` only after their DOI or source is checked.
10. **Verify for real.** After any change to the analysis, run `audit_live` against production
    and check Settings → "Is it working?" (`/api/v1/health/detail`). Report what wasn't verified.

## Repo map

```
crates/
  gm-domain/          pure logic (no I/O)
    src/analysis/     the engine: distribution, predictability, volatility (EWMA, GARCH-t),
                      montecarlo, risk, validation (walk-forward), multi (comparison),
                      numeric (OLS, Nelder–Mead)
    src/analysis/diffusion.rs  Brownian check, DFA diffusion exponent, √t ranges (0.19)
    src/analysis/tails.rs      power-law tail, extreme value theory, 99% backtest (0.19)
    src/analysis/rmt.rs        random matrices: Marchenko-Pastur band, clipping, min-variance (0.19)
    src/analysis/impact.rs     square-root market impact, Amihud, Corwin-Schultz (0.19)
    src/analysis/statmech.rs   permutation entropy and negentropy (0.19)
    src/analysis/aftershock.rs Omori aftershocks after big falls vs exponential fading (0.19)
    src/analysis/lean.rs       the lean: Buy now / Wait / Avoid with the record of days like today (0.20)
    src/asset.rs      asset classes, costs by Indian route, how a resident can hold each (0.18)
    src/analysis/setup.rs   the partner's 5-Star Setup: checklist, honest fills, exits, deflated Sharpe
    src/analysis/sizing.rs  position size, target-before-stop odds, Kelly, chance of a fall
    src/quality.rs    data-quality report for bar series
    src/indicators.rs  chart indicators and the chart signals scored in bin/chart_vs_maths
    tests/fixtures/   5y real adjusted closes (AAPL, ^GSPC, ^NSEI) + reference.json
  gm-integrations/    providers
    src/yahoo.rs        Yahoo chart/search client (retries, TTL cache), parsing, validation
    src/yahoo_stream.rs Yahoo live WebSocket → protobuf ticks → broadcast (shared upstream)
    src/markets.rs      suffix → home-market benchmark + TradingView name (34 exchanges + US)
    src/{bhavcopy,news,amfi,openfigi,llm}.rs   NSE files, news feeds, funds, search backup, the model
    src/us_listings.rs  every US common stock by exchange (Nasdaq Trader's directory), for the NYSE and NASDAQ boards
    tests/fixtures/     recorded Yahoo responses and stream frames
  gm-api/             Axum HTTP: /api/v1/{instruments/search,bars,quote,live,analyze,why,...},
                      access gate, CORS
    src/setup.rs        /api/v1/setup: the 5-Star check on one share (record: five_star.json)
    src/explain.rs      /api/v1/explain: Gemini words an answer; numbers checked, template fallback
    src/exchange.rs     NSE daily-file store, the screen, the momentum lean and the 5-Star watch
    src/bin/            physics (markets as a physical system, on NSE), five_star (the setup study), audit_live (recompute production),
                        wording_review (Gemini reads the UI's sentences), backfill_news, replay_plan
apps/desktop/         THE app; the browser is the product (owner, 21 Dec 2026). Rust, GPUI via gpui-kit 0.11, Longbridge's
                      gpui-component): one library for the desktop (src/main.rs) and the browser
                      (wasm, `run` in src/lib.rs, web/index.html, fonts/); its own workspace and
                      toolchain (Rust 1.100.1; the web build needs nightly-2026-10-31, as GPUI's
                      web platform does). Production serves the web build at / (old /app/ links
                      redirect). React was retired on 29 Nov 2026 (#171).
  src/shell.rs        the frame: title bar, sidebar, dock of screen panels, status bar, Settings
  src/settings.rs     saved choices (a file on the desktop, localStorage in the browser)
  src/tokens.rs       every size and colour (a test bans bare ones in screens)
  src/api.rs          the API client (GPUI's HTTP client: fetch on the web, ureq on the desktop)
  src/{today,instrument,explore,plan,daytrading,experimental,news,guide}.rs   the screens
  src/{futures,chart,numbers}.rs   futures chart, price chart, every number behind an answer
tests/browser/        browser smoke: loads the web app in Chromium and WebKit (Playwright)
scripts/
  check.sh            the local gate (what the pre-push hook runs)
  smoke_api.sh        end-to-end API checks; works against Railway with a token
  gen_reference.py    regenerates analysis reference values with scipy/statsmodels/arch
.githooks/pre-push    runs scripts/check.sh
docs/                 STATUS, METHODOLOGY, FORMULAS (every formula from first principles), FAILURES (with guards), CONSTANTS (every number and its source), API, TESTING, HISTORY, ...
```

## Setup from a clean clone

Needs:
- Rust 1.96+ and `cargo install cargo-audit --locked` (without it the local gate skips the audit
  that CI runs);
- for the web app: `rustup toolchain install nightly-2026-10-31 --target wasm32-unknown-unknown`,
  `cargo install wasm-bindgen-cli --version 0.2.130 --locked`, and Node 24 for the browser smoke
  (`cd tests/browser && npm ci && npx playwright install chromium webkit`); without them the gate
  skips the web smoke, which Docker and CI still run;
- only when regenerating maths references: Python 3.12 and `uv`.

Steps that need production access are done by a maintainer: Railway spikes, the production smoke
test, reading the access token. Outside contributors say in their PR which of these are left for a
maintainer.

```bash
git clone https://github.com/Chandrashekhar-Hegde/market-intelligence-core.git
cd market-intelligence-core
git config core.hooksPath .githooks        # enables the pre-push gate
scripts/check.sh                            # full gate: must print "All checks passed."
```

Run locally:

```bash
cargo run -p gm-api                         # API on :8000; no DB, no token needed locally
cd apps/desktop && GM_API_URL=http://127.0.0.1:8000 cargo run --release     # desktop app
scripts/build_web.sh target/web && WEB_ASSETS_DIR=target/web cargo run -p gm-api   # web app at :8000/
```

Production-like (gated): add `GM_ACCESS_TOKEN=...` to the server.

## Commands you'll use

| Goal | Command |
|---|---|
| Full gate (same as CI minus Docker) | `scripts/check.sh` or `make gate` |
| Quick iteration (skip the browser smoke) | `scripts/check.sh --fast` |
| Before a deploy: also hit real Yahoo | `scripts/check.sh --live` or `make gate-live` |
| One Rust test | `cargo test -p gm-domain analysis::tests::aapl` |
| App tests (UI and logic) | `cd apps/desktop && cargo test` |
| Web app starts in browsers (a running server) | `cd tests/browser && node smoke.mjs http://127.0.0.1:8000/ [shots-dir]` (`GM_ACCESS_TOKEN` for a gated one) |
| Smoke a running API | `BASE_URL=http://127.0.0.1:8000 scripts/smoke_api.sh` |
| Smoke production | `BASE_URL=https://gm-api-production-911a7e90.up.railway.app GM_ACCESS_TOKEN=$(railway variable list --service gm-api --json \| jq -r .GM_ACCESS_TOKEN) scripts/smoke_api.sh` |
| Measure NSE stream lag (09:15–15:30 IST) | `LIVE_STREAM_SYMBOL=RELIANCE.NS cargo test -p gm-integrations -- --ignored live_stream --nocapture` |
| Backfill news history, then load it into production | `cargo run --release -p gm-api --bin backfill_news -- <dir>`, then `backfill_news read <dir>` (needs `GM_LLM_*`), then `BASE_URL=… GM_ACCESS_TOKEN=… scripts/upload_backfill.sh <dir>` |
| Does the app's wording make sense? (Gemini review, suggestions only) | `GM_LLM_BASE_URL=… GM_LLM_MODEL=… GM_LLM_API_KEY=… cargo run --release -p gm-api --bin wording_review -- out.md`, then apply by hand per `docs/WRITING.md` |
| Test the partner's 5-Star Setup on every NSE listing (writes `target/five_star/results.md`; copy `results.json` to `crates/gm-api/src/five_star.json` to update the app) | `cargo run --release -p gm-api --bin five_star` (about 30 min the first time, then seconds) |
| Is production really doing the maths? | `GM_ACCESS_TOKEN=… cargo run --release -p gm-api --bin audit_live` (recomputes 5 instruments from production's own bars; every number must match) |
| Run the Mac app against production (optional: the browser is the product) | `make app` (token from `GM_ACCESS_TOKEN` or Railway; never printed) |
| Run the Mac app against a local API | `make app-local` (starts the API, no token) |
| Build the Mac app once, start it instantly later | `make app-bundle`, then `apps/desktop/target/release/gm-desktop` |
| Build the app for the browser | `scripts/build_web.sh <dir>` and `WEB_ASSETS_DIR=<dir> cargo run -p gm-api`; open `http://127.0.0.1:8000/` |
| Desktop screenshot (no screen-recording permission needed) | `cargo run --release --features screenshot` with `GM_DESKTOP_SCREEN=today\|instrument\|news`, `GM_DESKTOP_SYMBOL`, `GM_DESKTOP_SCREENSHOT=out.png` |
| Regenerate analysis references | `uv venv .refenv && VIRTUAL_ENV=.refenv uv pip install numpy scipy statsmodels arch pandas && .refenv/bin/python scripts/gen_reference.py` |

## Workflow (how work lands)

0. **Verify before planning** ([docs/FAILURES.md](docs/FAILURES.md) 6a). Don't plan from an
   issue's text: grep the code (it may already exist), call the endpoint or data source (it may
   not serve what you assume), measure the size of a change, and read the issue's last comment.
1. Pick the first `agent-ready` row in [docs/ROADMAP.md](docs/ROADMAP.md) whose blockers are
   closed. **ROADMAP order wins**: `gh issue list` sorts by date, not priority. Claim it with a
   comment. Maintainers also move it to In Progress on their private board.
2. Branch from `main` as `<milestone>-<short-slug>` (e.g. `0.1-bhavcopy`). `main` is protected,
   so every change goes through a PR.
3. Build with tests at every layer you touch (see "Testing rules"). Update docs in the same change:
   - `docs/STATUS.md` when what works changes;
   - `docs/METHODOLOGY.md` for any new statistic;
   - `docs/API.md` and the `/openapi.json` handler for any route;
   - `scripts/smoke_api.sh` for any route or response field changed (the gate never runs its
     market-data checks; they first run against production, FAILURES 1e);
   - `docs/CHART-TO-QUANT.md` and `docs/REFERENCES.md` for any trading idea (principle 9);
   - `docs/CONSTANTS.md` for any constant.
4. `git push` runs the full gate through the pre-push hook. **While the gate runs, the checkout is
   the gate's:** it tests the working tree, so work on anything else in a `git worktree`
   ([docs/FAILURES.md](docs/FAILURES.md) 8d). Don't bypass it with `--no-verify`.
5. Open a PR with "Closes #N". CI (`.github/workflows/ci.yml`) must be green.
6. Merge with a merge commit. **Railway deploys `main` automatically.** Wait for that deployment
   to reach SUCCESS (`railway deployment list --service gm-api --json`), then run the production
   smoke command above.
7. Closed issues move to Done on the board automatically. Partially done issues get a comment
   saying what's left.
8. Commit messages: imperative subject, a body that says why. **No AI co-author trailers and no
   "Generated with" lines** in commits or PRs (owner's standing rule).

## Testing rules

- **Domain maths.** Every statistic is checked against an independent implementation
  (`reference.json`, tolerances in `analysis/tests.rs`). It also gets a behavioural test on
  simulated data where the truth is known (for example GARCH parameter recovery, or the harness
  rating the true model as earning its place).
- **Determinism.** The same seed must give byte-identical projections.
- **API.** Tests run against in-process Yahoo stubs (`yahoo_stub`, `stream_stub` in
  `gm-api/src/lib.rs`). No network in non-ignored tests. Live checks are `#[ignore]` with a
  `live` name.
- **The app (desktop and web).**
  - GPUI UI tests (`#[gpui_kit::test]`, headless windows, real clicks): every screen opens and
    draws, tabs change the futures fan, the dock and settings persist.
  - Logic as plain unit tests (formatting, the numbers behind an answer, compare words); no
    screen may write a bare size or colour (`tokens::tests`), and every label passes 3:1
    contrast in both themes.
  - The browser smoke (`tests/browser/smoke.mjs`) loads the wasm build in Chromium and WebKit
    and fails on page errors, a failed start, no canvas, or no API calls. CI runs it on the
    Docker image; the gate runs it when the web toolchain is installed.
  - A canvas app has no DOM to audit, so the old axe accessibility check has no equivalent yet;
    screen-reader support is a known gap.

## Deployment and secrets

- **Railway:**
  - Project `market-intelligence-core`, service `gm-api`, environment `production`.
  - It is connected to GitHub `main` and builds from the `Dockerfile`.
  - No database is attached. A small volume holds the news recorder's file (`/data/news.jsonl`).
- **Environment variables:** `GM_ACCESS_TOKEN` (the beta gate) and `RUST_LOG`. Optional:
  `GM_LLM_BASE_URL`, `GM_LLM_MODEL`, `GM_LLM_API_KEY` turn on a model that reads news headlines
  (any OpenAI-compatible endpoint; production uses Gemini `gemini-3.1-flash-lite` at
  `https://generativelanguage.googleapis.com/v1beta/openai`, keys in Railway only; `GM_LLM_API_KEY` lists three keys from three Google projects (about 1,500 requests a day in all), separated by commas, used in turn as each reaches its daily limit); without them the built-in reader is used. `GM_UPSTOX_TOKEN` (the owner's read-only Upstox Analytics Token, a year long; used by
  `bin/indicators upstox` for NSE 1-minute history since 2022; never print it). `GM_DATA_DIR`
  turns on the news recorder (Phase 0.8). In production it points at a Railway volume mounted at
  `/data`, with `RAILWAY_RUN_UID=0` so `docker-entrypoint.sh` can give the volume to the `gm`
  user before dropping root. The server itself never runs as root. The Dockerfile sets
  `GM_CORS_ORIGINS=none`. Railway injects `PORT`, which the server reads before `GM_PORT`.
- **The access token lives only in Railway.** Read it with `railway variable list --service gm-api`.
  Never commit it, print it in logs, or paste it into issues or PRs.
- **Railway CLI login:** `railway login`. If the browser OAuth times out, the human runs it with `!`.
- **GitHub:** `gh` is authenticated with the `project` scope. The project board is the owner's
  *private* working view; the public queue is `docs/ROADMAP.md`, so keep both in step.
  - The board is user project #3, node `PVT_kwHOAydiks4Bs_d6`.
  - Its Status field is `PVTSSF_lAHOAydiks4Bs_d6zhrK-6w`, with options Backlog `3537a9a7`,
    Todo `5e35da4d`, In Progress `d963a666`, In Review `daf0f9f5`, Done `1cf45f5c`.

## Do and don't (owner, 21 Dec 2026; the plan is docs/plans/phase-0.37.md)

- **When building:**
  - **Do:**
    - write the hypothesis and its bar in CHART-TO-QUANT first, and check the earlier results
      there;
    - make leaks impossible, so a strategy can only read data stamped before its decision;
    - include costs and next-bar fills; test in segments, against random entries, with the
      multiple-testing bar;
    - reuse the shared maths, and check every formula against an independent library;
    - check the browser app with a cache-bypassing reload (TESTING);
    - for every failure, add an entry with its guard to [docs/FAILURES.md](docs/FAILURES.md).
  - **Don't:**
    - chase a daily % target;
    - judge from one session;
    - tune on the data you report;
    - let a model see the future;
    - let an untested signal become a call;
    - place orders; print tokens;
    - merge without every check passing (`scripts/merge_chain.sh`).
- **When trading (the planner says the same):**
  - **Do:**
    - choose a risk level first; size from the stop;
    - put the stop beyond normal noise;
    - stop for the day at the level's loss limit;
    - follow "sell"; keep the record;
    - start on paper under ₹1 lakh.
  - **Don't:** move a stop down; add to a loser; raise leverage after losses; treat "not proven"
    as proven; hold past square-off.

## Gotchas we already paid for

Every failure, with its root cause and the guard that now catches it, is in
[docs/FAILURES.md](docs/FAILURES.md). The ones below are the data and platform quirks.

- **rustls provider.** When two rustls backends are linked (sqlx brought ring until 0.28),
  `yahoo_stream::install_crypto_provider()` must run before any `wss://` connect, or the stream
  task panics. It is still called, and a regression test exists, in case a new dependency brings
  ring back.
- **statrs Student-t quantile.** It never returns for huge ν (from near-normal data).
  `risk.rs` and `validation.rs` switch to the normal above ν = 200. Keep that guard on any new
  t-quantile call.
- **macOS has a case-insensitive filesystem.** `Markets.tsx` and `markets.ts` collide, which is
  why the helpers live in `marketData.ts`.
- **GPUI on the web.** It needs nightly Rust (gpui-kit enables the web platform's threads,
  whose crate uses a nightly feature), a bundled font set (`apps/desktop/fonts`, incl. IBM Plex
  Sans, which GPUI's web text system expects), and `gpui_kit::init` before touching the theme.
  Network calls go through GPUI's `HttpClient` (`api::init`): the browser's fetch on the web,
  `api::Ureq` on the desktop. Never call blocking I/O or `SystemTime::now()` in shared code:
  both fail in the browser. Headless checks: Playwright Chromium with `--use-angle=swiftshader`
  (WebGL2) and WebKit both render it. Icons load over HTTP from `<base>/assets/icons`, and that
  loader needs an absolute base URL (`web/index.html` passes it). Add dock panels with
  `panel_handle(entity)`: a bare entity shows its internal name instead of its title.
- **macOS has no `timeout`.** Use `perl -e 'alarm N; exec @ARGV' cargo test ...`. A test that
  hangs keeps spinning after cargo dies; `pkill -f gm_domain-` cleans it up.
- **Yahoo trading periods.**
  - Holidays and weekends show the previous session's `currentTradingPeriod`, so
    `market_open` is computed from it (no holiday calendar needed).
  - 24 Nov 2026 was an NSE holiday.
  - Measured live on 25 Nov 2026: the Yahoo streamer delivers NSE at about 2 s lag and about
    1 tick/s, BSE at exactly 15 min, and crypto/FX at 1–3 s. `liveState` labels an exchange-delayed
    feed "DELAYED N MIN" rather than LIVE.
- **Yahoo is unofficial.** It can rate-limit or block. The fallbacks are NSE bhavcopy for
  end-of-day data (#45) and a broker feed for licensed live ticks (#68, which needs the owner's
  account). The NSE website JSON API stays unused; NSE's archive files and RSS feeds are used by the owner's decision for this internal tool (30 Nov 2026, `docs/plans/decisions-0.14.md`).
- **Yahoo search can come back empty from cloud IPs.** Search then falls back to NSE's
  listings and OpenFIGI (`search_with_backups`; the response's `sources` says which answered).
  Tests keep OpenFIGI off unless they point `openfigi_url` at a stub.
- **Yahoo can send odd bodies from cloud IPs.** Never default a missing upstream field to
  "empty". Surface it as an error carrying the body (see the search incident in `docs/HISTORY.md`).
  If production search or bars look empty, check `railway logs --service gm-api` for warnings.
- **Yahoo answers some symbols under an alias** (USDINR=X comes back as INR=X, some minutes).
  Anything keyed on the symbol (the Monte Carlo seed, the report's name) uses the symbol asked
  for, not `meta.symbol`; `audit_live` caught a USD/INR mismatch from this on 13 Dec 2026.
- **NSE trades some weekends, and throttles fast clients.**
  - Diwali's Muhurat session, Budget-day Saturdays and Sundays, and 2024's disaster-recovery
    Saturdays are real sessions: 12 since 2015.
  - Skipping one makes the next day's previous close look like a split, so fetch every calendar
    day.
  - Only a 404 means no session. A 403 is NSE throttling a client that fetches too fast; retry it
    later and never record it as a holiday.
- **Futures and currencies on Yahoo.**
  - Currency pairs (`=X`) report zero volume every day, so screens that need traded value must
    skip them.
  - Futures (`=F`) are continuous front-month series: a contract roll is a jump, not a split.
  - A futures day is dated by its session's start (Sunday evening in New York for Monday).
  - WTI crude's 20 Apr 2020 close was negative (−$37.63); it is left out as a bad print.
  - CME prices come about 10 minutes late.
- **TradingView has no data API.** We only embed its widget for display.
- **Analysis on short histories.**
  - Under 60 returns the request is rejected with 400.
  - Under 250 there is no GARCH (the UI says so).
  - Under 600 there is no validation.
  - Ranges `1y` and below are too short for validation; the default is `10y` (trading rules always use 10y).
- **`gm-api` test helper names.** In `gm-api` tests the request helper is `get_req`, not `get`,
  because `get` shadows axum's router function.

## Where we are and what's next

**The single source of truth is [docs/ROADMAP.md](docs/ROADMAP.md).** It lists what's done, with
PRs, and the ordered queue, with each item's state and blockers. Each item is a GitHub issue
written as a full work package. Pick the first `agent-ready` row whose blockers are closed
(`gh issue list --label agent-ready`), claim it, and follow [CONTRIBUTING.md](CONTRIBUTING.md)
including its Definition of Done.

The design behind the queue is in [docs/plans/](docs/plans/README.md). Commit a plan there
*before* starting significant new work.

Snapshot (2026-11-30):
- **Shipped:** 0.1–0.14. 0.14 is the owner's round:
  - the page never jumps, and screens have addresses;
  - news every minute in NSE hours from 18 sources, NSE filings included;
  - chances as percentages, with the formulas and research (`docs/RESEARCH.md`, `docs/REFERENCES.md`);
  - futures with today's volatility (FHS) and the bull/bear regime;
  - warnings;
  - NSE cross-check and fallback;
  - the market-model event study;
  - pasted-holdings risk;
  - the planner's replayed track record, with choices by period and amount.
- **Decided on 30 Nov** ([decisions](docs/plans/decisions-0.14.md)):
  - NSE archive files are used (the owner accepted the terms risk for internal use);
  - no accounts and no Postgres;
  - Gemini stays;
  - Yahoo for fundamentals.
- **0.15 (30 Nov):** live Explore, short-range live charts in five styles, Moneycontrol back, Gemini paced by its keys, Compare fixed; #164's NSE-hours checks done.
- **0.16 (3 Dec, [plan](docs/plans/phase-0.16.md)):** live prices keep moving (#226), `make app`; then verify the analysis (#227), plain wording (#228), the partner's "5-Star Setup" tested on NSE and explained as maths (#229–#232).
- **Next after 0.16:** #173 constants, #86→#88 fundamentals, then #176.
