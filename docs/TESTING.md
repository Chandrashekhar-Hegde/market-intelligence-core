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
| Dependency audit | `cargo audit --deny warnings` (skipped if not installed; CI always runs it) |
| The app (macOS) | `cd apps/desktop`: `cargo fmt --check`, `cargo clippy -D warnings`, `cargo test` (GPUI UI tests and logic) |
| The app for the browser | `cargo +nightly-2026-10-31 check --lib --target wasm32-unknown-unknown` (warnings fail) |
| Web app smoke | `scripts/build_web.sh`, serve it, `tests/browser/smoke.mjs` in Chromium and WebKit (skipped without the web toolchain or with `--fast`) |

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
- `GET /ready` returns readiness and persistence status.
- `GET /version` returns service and model versions.
- `GET /openapi.json` exposes the contract paths.
- Payment state reports Razorpay test mode with live billing disabled.
- Payment order creation returns a deterministic test order and checkout
  signature fixture.
- Checkout signature verification succeeds for the fixture and webhook
  verification succeeds for a signed raw body.
- `POST /decide` answers 410 Gone and points to `/api/v1/analyze` (retired, #65).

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
| Futures legend | good / middle / bad end at 10, 48 and 88 in 100 higher on NIFTY 50, 1 month (fixed: 10 / 41 / 92 by chance before) |
| Compare 1y and 10y | change the table (246 vs 2,467 shared days, different growth and falls) |
| News desk dock scrolls under a plain wheel | works |

## Performance Gates

```bash
make perf-check
```

This runs:

- `cargo test -p gm-domain --test decision_perf --all-features`

The Rust decision-path check measures score plus decision generation over a
deterministic fixture. Default budget: `DECISION_P95_MAX_MICROS=25000`.

The browser p95 check of the old `/decide` workflow was removed with the Event lab (#100).

## PostgreSQL Migration Check

```bash
make verify-postgres
```

This starts local PostgreSQL through Docker Compose when Docker is available.
When Docker is not installed and `DATABASE_URL` is not set, it starts a
temporary local PostgreSQL cluster, applies SQLx migrations through `gm-worker`,
and checks that the expected schema exists.

## Domain Coverage

Current unit tests cover:

- keyword word-boundary matching
- event classification
- macro normalization and sector weighting
- indicators and feature as-of cutoffs
- GBM quantile determinism
- flow adjustment caps
- event-study forward-return math
- BUY/SELL/HOLD decision behavior
- deterministic decision IDs
- provider adapter fixtures for market data, events, filings, entity mapping,
  payments, and paper execution
- payment API state, order, checkout verification, signed webhook, and
  bad-signature contracts
- Event Inbox API list/detail contracts and component filtering
- Decision Workbench component and browser smoke coverage
- primary-screen accessibility scan
- pure decision-path and UI decision-flow p95 performance gates

## What Still Needs Coverage

- repository read integration tests against PostgreSQL
- replay tests that rebuild projections from append-only facts
- live broker execution state-machine tests
- NSE tick coverage and lag of the Yahoo stream in market hours (#44)
