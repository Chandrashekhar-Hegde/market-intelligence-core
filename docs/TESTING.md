# Testing

Testing focuses on proving that the domain math is deterministic and that the
runtime paths work locally.

## Local Gate (runs before every push)

```bash
git config core.hooksPath .githooks   # once per clone: enables the pre-push hook
scripts/check.sh                      # what the hook runs; same checks as CI minus Docker
scripts/check.sh --fast               # skip the web app's browser smoke while iterating
scripts/check.sh --live               # also hit real Yahoo and OpenFIGI (run before a deploy)
```

`scripts/check.sh` runs, and stops at the first failure:

| Step | Command |
|---|---|
| Rust format | `cargo fmt --all -- --check` |
| Rust lint | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| Rust tests | `cargo test --workspace --all-features` |
| Dependency audit | `cargo audit --deny warnings` (skipped if not installed; CI runs it whenever Rust is touched) |
| The app (macOS) | `cd apps/desktop`: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` (GPUI UI tests and logic) |
| The app for the browser | `cargo +nightly-2026-10-31 check --lib --target wasm32-unknown-unknown` (warnings fail) |
| Web app smoke | `scripts/build_web.sh`, serve it, `tests/browser/smoke.mjs` in Chromium and WebKit (skipped without the web toolchain or with `--fast`) |

**CI runs what a pull request touches (0.34).** A `changes` job lists the PR's files:
- **The Rust checks** (fmt, clippy, tests, audit) run for `crates/`, `Cargo.*`, and the two docs
  the tests read: `docs/CONSTANTS.md` and `docs/WRITING.md`.
- **The image and browser smoke** run for the server crates (not the study binaries in
  `crates/gm-api/src/bin`), `apps/desktop/`, the Dockerfile and `tests/browser/`.
- **The macOS desktop job** runs for `apps/desktop/` and `crates/gm-domain` (its only path
  dependency).
- **Always:** a change to `ci.yml` runs everything, and so does every push to `main`.
- **The required `quality` check** always reports. It fails if the `changes` job failed, so a
  skipped check never passes by default.

The React site and its Vitest, Playwright and axe suites were retired on 29 Nov 2026 (#171): the
web app is the GPUI app compiled to WebAssembly. Its UI tests run headless GPUI windows with real
clicks; the browser smoke checks the wasm build starts (no page errors, a canvas, API calls).
Real-network checks are opt-in:

- `cargo test --workspace -- --ignored live` hits Yahoo chart, search and the streamer, and
  OpenFIGI. Set `LIVE_STREAM_SYMBOL=RELIANCE.NS` in NSE hours (09:15–15:30 IST) to measure NSE lag.

### What the market-data tests cover

- Provider parsing on recorded Yahoo responses: adjustment, null rows, partial session bar,
  splits, not-found, search filtering, input validation.
- Stream decoding on recorded protobuf frames, plus an in-process WebSocket stub that hangs
  up after each replay to prove reconnects. A regression test makes sure TLS works with
  both rustls backends linked (sqlx brings ring, reqwest brings aws-lc-rs).
- API behaviour against in-process Yahoo stubs: bars + quality report, quote and market
  state, 404 / 503 mapping, search filtering, access gate on market routes, stream limits.
- UI: live/delayed/closed logic, tick-to-candle merging across exchange dates, TradingView
  symbol mapping, search → select flow, readable errors, failing quality reports.

## Fresh-Data Validation (`.github/workflows/validate.yml`, 0.33)

CI checks the code; this workflow checks the data and services the code depends on.

- **Weekdays, 20:00 IST:** the live provider tests (Yahoo, NSE's daily files, AMFI, OpenFIGI) and
  production's `/health`. With the `GM_ACCESS_TOKEN` repository secret it also runs the smoke test
  and `audit_live` against production; without it, the run says the secret is missing.
- **Saturdays, 08:00 IST, on demand, and on pull requests that touch the lean or its study:**
  `five_star` tops up NSE's daily files (kept in the Actions cache), `lean_study` re-runs the
  lean, and `bin/claims` compares the result with the numbers the app quotes
  (`lean::BUY_NOW_EDGE`, `lean::AVOID_EDGE`). The run turns red when a record's sign flips, its
  |t| falls under 2, the app's number is more than 0.25 points a month away, or the newest NSE
  file is more than 10 days old. The table is in the run summary, the artifact, and on the pull
  request.
- **NSE throttles fast clients with 403.** The records job waits for the live checks, so the two
  never fetch from NSE at once, and the live NSE test backs off for about 3 minutes before failing.

## Checking the browser app by hand (docs/FAILURES.md 2d)

A browser check is worth something only if it runs the new build:
1. Build it (`scripts/build_web.sh <dir>`) and serve it (`WEB_ASSETS_DIR=<dir> cargo run -p gm-api`).
2. **Reload with the cache bypassed** (Shift-reload; in a driven browser, `Page.reload` with
   `ignoreCache`). A navigation to the same `#/…` address does *not* reload the page: on 17 Dec
   2026 it kept the old app running.
3. Confirm the served build is the new one: a string added in the change is in the served
   `gm_desktop_bg.wasm`, or a new button shows.
4. For a change that waits on the server, add delay (Chromium: `Network.emulateNetworkConditions`,
   latency 2000 ms). Production answers in 1–2 s, a local server at once, and the Explore sort
   bug showed only with the delay.
5. Use a clean profile (clear `localStorage`) when a cached answer could stand in for the
   behaviour under test.

## API Smoke Test

Start the API:

```bash
make run-api
```

In another terminal:

```bash
make smoke-api
```

The smoke test verifies:

- `GET /health` returns `ok`.
- `GET /ready` returns ready.
- `GET /version` returns the service version.
- `GET /openapi.json` exposes the contract paths.
- The routes retired in 0.28 (`/decide`, `/events`, payments, `/api/v1/stream`) are gone.

## Browser Smoke Test

```bash
make web && WEB_ASSETS_DIR=target/web make run-api     # in one terminal
make browser-smoke                                     # in another
```

`tests/browser/smoke.mjs` loads the web app in Chromium (WebGL2 through SwiftShader, since
headless Chrome has no GPU) and WebKit. It fails on any page error, a loader that reports a failed
start, no canvas, or no API calls, and saves a screenshot per browser when given a folder. CI runs
it on the Docker image after building it.

It also wheels down over the page and fails if nothing moved (a chart under the pointer must not
swallow the page's scroll), and fails if Ctrl + wheel zoomed the browser.

It checks routing too:
- opening How it works sets the address to `#/guide`;
- a reload on `#/plan` reopens the Plan screen;
- Back from How it works returns to `#/plan`, and the app follows the address rather than
  rewriting it.

### Layout stability (0.14, after the owner saw the page jump)

Rule: a screen never removes content while it loads. The old content stays dimmed
(`tokens::STALE_OPACITY`), and status lines and hover read-outs have fixed heights
(`tokens::STATUS_H`, `HINT_H`).

| Screen | Control | Test |
|---|---|---|
| Instrument, futures | every period tab: ready, loading or failed | `futures::tests::changing_period_never_moves_the_page` checks that the scroll offset, tab position and chart size stay identical. It fails against the old code ("futures-1W: the page moved"). |
| Instrument, futures | Ctrl + wheel and pinch step ranges; a plain wheel scrolls | `futures::tests::the_wheel_steps_through_ranges` |
| Instrument, price chart | 1Y/5Y/10Y, Ctrl + wheel, drag | `chart::tests::a_plain_wheel_scrolls_the_page_and_ctrl_wheel_zooms_the_chart` |
| Explore | exchange picker | `explore::tests::choosing_an_exchange_loads_its_list_and_hides_india_only_tabs`: the old list stays while the next one loads |
| Compare | range and add/remove | the old comparison stays, dimmed, while the next one loads (same rule; no UI test yet) |
| Every screen | opens and draws | `shell::tests::every_screen_opens_and_draws` |
| Web routing | address ↔ screen | `shell::route_tests` (every screen round-trips, and `%5E` decodes to `^`), plus the browser smoke above |

### Manual checks, 2026-11-29 (local web build against real Yahoo, Chromium)

| Screen or interaction | Result |
|---|---|
| Every sidebar screen opens and draws (Today, Instrument, Explore, Plan, Your mix, Compare, News desk, How it works, Settings) | works, no page errors |
| A plain wheel over the middle of each screen scrolls it (Plan fits without scrolling) | works |
| Instrument: wheel down from the top of NIFTY 50 to the bottom, pointer still, passing over the price and futures charts | works (fixed: the charts used to swallow the wheel) |
| Ctrl + wheel over the price chart | zooms 250 → 20 sessions; page and browser zoom stay put |
| 1Y / 5Y / 10Y | now beside the price chart; 1Y returns to the last 250 sessions (fixed: they sat in the search row) |
| Futures legend | good / middle / bad end at 10, 48 and 88% higher on NIFTY 50, 1 month (fixed: 10 / 41 / 92 by chance before) |
| Compare 1y and 10y | change the table (246 vs 2,467 shared days, different growth and falls) |
| News desk dock scrolls under a plain wheel | works |

## Domain Coverage

Current unit tests cover the analysis maths against an independent implementation
(`reference.json`), behaviour on simulated data, determinism, the API against in-process stubs,
and the app's screens (GPUI tests) and logic.

## What Still Needs Coverage

- NSE tick coverage and lag of the Yahoo stream in market hours (#44)
