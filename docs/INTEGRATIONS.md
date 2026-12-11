# Integrations

Integrations collect facts. They do not decide actions directly.

## Adapter Traits

The `gm-integrations` crate owns the adapter contracts and deterministic
fixtures. The domain crate does not depend on providers.

The integration layer should expose these boundaries:

- `MarketDataProvider`
- `EventProvider`
- `FilingProvider`
- `EntityMappingProvider`
- `PaymentProvider`
- `ExecutionProvider`

Each adapter should report:

- provider name
- mode: fixture, test, sandbox, live-read-only
- health
- last success
- last error
- rate-limit state
- retry state
- circuit-breaker state
- credential status without exposing secrets

## First Providers

### Fixture Provider

Tests use recorded responses (Yahoo chart, search, company, stream frames; NSE files; news feeds)
under `crates/*/tests/fixtures`, served by in-process stubs. No test touches the network.

### GDELT

Use for global movements, diplomatic events, conflict-related news, and broad
cross-market signals.

### Marketaux or Alpha Vantage

Use for entity-linked market news and financial sentiment where the data license
and rate limits fit the release.

### SEC EDGAR

Use for public company filings and company-structure events in the US market.

### Nasdaq Trader symbol directory (0.29, `us_listings.rs`)

Every US-listed security, by exchange, published daily as two pipe-separated files
(`nasdaqlisted.txt`, `otherlisted.txt`, [definitions](https://www.nasdaqtrader.com/trader.aspx?id=symboldirdefs)).
- **Use:** the members of Explore's NYSE and NASDAQ boards. Kept: common stocks and ADRs on
  NASDAQ, NYSE and NYSE American (about 3,400 and 2,400 on 11 Dec 2026). Left out: ETFs, test
  issues, warrants, rights, units, preferreds and notes.
- **Failure handling:** a body without the directory's header is an error, never "no
  listings". A failed fetch leaves the boards as they were.

### OpenFIGI

Use for mapping external identifiers to stable instrument metadata.

### Broker Adapters

Zerodha, Upstox, and Dhan belong behind read-only or paper interfaces for
`v0.1.0`.

Live order placement is disabled in the first release. Any future live path must
include:

- explicit configuration
- static IP and broker requirements
- rate-limit enforcement
- risk checks
- audit log
- manual enablement
- tests proving disabled-by-default behavior

The current paper execution provider rejects live orders by construction.

### NSE archive files and feeds (terms, and the owner's decision)

We use the daily files on `nsearchives.nseindia.com`:
- the bhavcopy and the full file with delivery;
- the listing file;
- since 30 Nov 2026, NSE's RSS feeds of company announcements, board meetings and corporate
  actions.

NSE's [Terms of Use](https://www.nseindia.com/nse-terms-of-use) say: "User is prohibited to
conduct any systematic or automated data collection activities (including scraping, data mining,
data extraction and data harvesting) on or in relation to our Website / Mobile Application."

On 30 Nov 2026 the owner accepted that risk. The tool is internal and for their own use, and is
not distributed. We keep the downloads polite:
- one file at a time;
- past files fetched once;
- feeds read at most once a minute in market hours.

The website's JSON API is still not used. Revisit this before anyone outside the owner uses the
tool. The licensed routes are NSE Data & Analytics, or a broker API.

### News feeds (RSS)

Headlines and links only; we never fetch or store article bodies.
- **Publishers:** ET (markets, stocks), Mint (markets, companies), Business Standard (markets,
  companies), BusinessLine (markets, companies), NDTV Profit, CNBC-TV18, CNBC and Bloomberg.
- **NSE:** the three feeds above.
- **Google News:** three topic searches.

Refresh: feeds are read again after 55 s and Google after 170 s. In NSE hours (weekdays 09:00–16:00
IST) the server reads them every minute; otherwise every 30 minutes.

Not used:
- **Moneycontrol:** its own RSS answered 403 to automated clients on 30 Nov 2026 (and earlier served a 2017 story). Its stories now come through a Google News search, `site:moneycontrol.com when:1d`, shown as "Google News: Moneycontrol".
- **Zee Business:** answered 403 to automated clients on 30 Nov 2026.
- **Financial Express:** offers no market feed.

## Error Handling

Adapters must classify errors:

- authentication
- rate limit
- timeout
- malformed response
- provider unavailable
- stale data
- unsupported operation

Provider errors should not crash the domain path. The API should return degraded
provider state and continue to serve deterministic fixture workflows.

## Secrets

Secrets live in environment variables or hosted secret stores only. Frontend code
must never receive provider secrets.
