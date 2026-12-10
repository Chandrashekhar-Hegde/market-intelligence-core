# Market Intelligence Core

Market Intelligence Core is a Rust service for turning market events and
as-of market facts into deterministic, explainable trading decisions.

The core rule is simple: the decision path never calls live services, reads the
clock, or generates random identifiers. Every decision is computed from explicit
inputs: a normalized event, rule definitions, macro context, price facts,
technical features, prediction records, and bounded relationship modifiers.

License: PolyForm Noncommercial 1.0.0. This repository is source-available for
noncommercial use and is not open-source licensed.

## What Works Now

**Start with [docs/STATUS.md](docs/STATUS.md)**: what is live, what runs on fixtures, and
known limits. Planned work, in order: [docs/ROADMAP.md](docs/ROADMAP.md).

- Live market data for any exchange (Yahoo): search, adjusted daily history, delayed quotes,
  a Server-Sent Events price stream, and a data-quality report.
- An analysis engine for any symbol: fat-tail statistics, predictability tests, GARCH-t
  volatility, Monte Carlo forecast ranges, VaR/ES, drawdowns and home-market beta. It is
  checked against scipy/statsmodels/arch; see [docs/METHODOLOGY.md](docs/METHODOLOGY.md).
  Both are shown in the **Markets** view.

- **Compare** 2–10 instruments: correlation, the shared market factor, cointegrated pairs and
  relative performance.
- **Out-of-sample validation:** every forecast model is scored against a baseline before it is
  presented as useful.
- **How it works:** a plain-language guide in the app covering data sources, what is stored, and
  how to read each number.

## Release Status

Phase 0 (0.1–0.5) is live as a private beta: real market data, the analysis engine, validation,
comparison and the guide. Next comes Phase 1 (events and fundamentals), then Phase 2 (portfolio);
see [docs/ROADMAP.md](docs/ROADMAP.md). There is no live broker order placement, ever.

## Roadmap and contributing

- **What's done and what's next, in order:** [docs/ROADMAP.md](docs/ROADMAP.md)
- **Design plans:** [docs/plans/](docs/plans/README.md) (Phase 0 history, Phase 1 events and fundamentals, Phase 2 portfolio)
- **How to pick up an issue, and the Definition of Done:** [CONTRIBUTING.md](CONTRIBUTING.md)
- **Setup, commands and gotchas, for humans and AI agents:** [AGENTS.md](AGENTS.md)
- **Ready-to-start work:** issues labelled [`agent-ready`](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/issues?q=is%3Aopen+label%3Aagent-ready)
- **Questions and ideas:** [Discussions](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/discussions)

## Workspace

| Crate | Purpose |
| --- | --- |
| `gm-domain` | Pure domain logic: rules, classification, scoring, indicators, features, predictions, event studies, risk checks. |
| `gm-integrations` | Provider traits and deterministic adapters for market data, events, filings, entity mapping, payments, and paper execution. |
| `gm-api` | HTTP API over the domain core. |

## Quick Start

**Run the Mac app:** `make app`. It opens the app connected to the live server. The first build
takes a few minutes; after that it starts in seconds.

- You need Rust (`curl https://sh.rustup.rs -sSf | sh`), `jq` (`brew install jq`), and either
  `GM_ACCESS_TOKEN` set in your shell or the Railway CLI logged in (`railway login`, then
  `railway link` in this folder).
- `make app-local` runs the app against an API on your own computer instead (no token needed).
- `make app-bundle` builds it once; then `apps/desktop/target/release/gm-desktop` starts it at once
  (set `GM_ACCESS_TOKEN` first).

Agents and new contributors: read [AGENTS.md](AGENTS.md) first.

```bash
git config core.hooksPath .githooks          # pre-push quality gate
scripts/check.sh                             # full gate, same as CI minus Docker
make run-api                                 # API on :8000
(cd apps/desktop && GM_API_URL=http://127.0.0.1:8000 cargo run --release)   # the app
# The same app in the browser: make web, then WEB_ASSETS_DIR=target/web make run-api
```

In another terminal:

```bash
make smoke-api
```

For PostgreSQL migration verification:

```bash
make verify-postgres
```

## Container

Build the combined API and web image:

```bash
make docker-build
```

Run it locally without PostgreSQL persistence:

```bash
docker run --rm -p 8000:8000 market-intelligence-core:local
```

The image serves API routes and the built web app from the same process. It keeps its files
(news, the NSE store, company data) in `GM_DATA_DIR`; there is no database.

## API

Full contract: [docs/API.md](docs/API.md) and `GET /openapi.json`.

Market data and analysis (behind the access gate):

- `GET /api/v1/instruments/search?q=`
- `GET /api/v1/bars?symbol=&range=`
- `GET /api/v1/quote?symbol=`
- `GET /api/v1/analyze?symbol=&range=&benchmark=`
- `GET /api/v1/compare?symbols=&range=`

Operational:

- `GET /health`
- `GET /ready`
- `GET /version`
- `GET /openapi.json`

## Documentation

- [Agent guide](AGENTS.md)
- [Status](docs/STATUS.md)
- [History and decisions](docs/HISTORY.md)
- [Methodology](docs/METHODOLOGY.md)
- [API](docs/API.md)
- [Architecture](docs/ARCHITECTURE.md)
- [Integrations](docs/INTEGRATIONS.md)
- [Testing](docs/TESTING.md)
- [Roadmap](docs/ROADMAP.md)
