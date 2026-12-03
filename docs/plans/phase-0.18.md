# Plan: forex, gold, metals and energy as first-class markets (0.18)

## Context
The owner asked (3 Dec 2026): "let's add forex, gold, metals etc." Today the app *opens* any Yahoo
symbol, but it treats everything as an Indian share.
- **No asset class.** Currencies, futures and crypto are told apart only by the symbol's shape
  (`markets.rs::is_market_instrument`, `contains('=')` in the app).
- **Wrong costs.** Every instrument pays NSE equity-delivery costs (`ROUND_TRIP_COST` 0.25% and
  `DP_CHARGE` ₹15.93, in `plain::pnl`, `mountain`, `goal_odds` and the planner). That is wrong
  for currencies, futures and crypto.
- **No rupee view.** For dollar-priced gold or crude (GC=F, CL=F) and BTC-USD, the "₹10,000 →
  profit or loss" rows ignore the dollar-rupee move. They show a dollar return as if it were
  rupees.
- **Explore has no currency or commodity list.** A board of them would come out all "Avoid",
  because Explore's screen needs ₹1 crore a day of traded value and currencies show zero volume.
- **Futures data hazards.**
  - A continuous futures series jumps at each contract roll, and the split detector may read the
    jump as a split.
  - CME futures are about 10 minutes behind, yet are labelled "live" (#238).
- **Wrong cards.** GOLDBEES and SILVERBEES get the company and 5-Star cards, which are meant for
  operating companies.

Measured on Yahoo, 3 Dec 2026. Ten years of daily bars for:
- USDINR, EURINR, GBPINR, JPYINR, EURUSD, GBPUSD, USDJPY, AUDUSD, USDCHF, USDCAD and the dollar
  index (`=X` pairs, volume always 0);
- GC, SI, PL, PA, HG, ALI, CL, BZ and NG futures (`=F`, in dollars, with volume);
- GOLDBEES and SILVERBEES.

**Decisions** (owner: "decide, don't ask"; any can be changed):
1. **Forex.** The currency list has the 7 pairs a resident Indian may legally trade on NSE or BSE
   currency derivatives:
   - USD-INR, EUR-INR, GBP-INR, JPY-INR;
   - the crosses EUR-USD, GBP-USD, USD-JPY.

   These are marked *tradable in India*. AUD-USD, USD-CHF, USD-CAD and the dollar index are
   *watch only*: RBI permits residents forex trading only on recognised Indian exchanges in these
   pairs, and offshore forex platforms are on its alert list. The exact wording is checked against
   RBI's page before it ships.
2. **Gold and metals.** Gold, silver, platinum, palladium, copper and aluminium.
   **Energy:** WTI crude, Brent crude and natural gas. Global futures are for watching and for
   the rupee view. The actionable route shown is the Indian one: gold and silver ETFs on NSE
   (GOLDBEES, SILVERBEES and others in the store). For metals with no Indian ETF it says so.
   MCX futures are left out: there is no free data source (it needs the broker feed, #68).
3. **Real costs by asset class, each cited in CONSTANTS.md.**
   - NSE shares and ETFs keep 0.25% plus DP.
   - Currency futures: no STT, exchange and SEBI fees, stamp duty, GST and brokerage per order,
     from NSE's and a discount broker's published schedules.
   - Global futures shown for watching: priced as if held through the Indian route.
   - Crypto: Indian exchange fee plus the 1% TDS cash drag.
   - Each figure is verified from the source during the work. None is a guess.

## Work, in three PRs (one issue each, in milestone 0.18; ROADMAP and board kept in step)

### PR 1: asset classes, real costs, safe data, the right cards
- **`gm-domain/src/asset.rs` (new, pure):**
  - `enum AssetClass { Share, Etf, Index, Currency, Metal, Energy, Crypto }`, from `classify(symbol,
    instrument_type, name)`. It reuses the rules in `markets::is_market_instrument` and
    `lib.rs::is_single_stock`, plus a table of known `=F` codes, metal or energy.
  - `Costs { round_trip: f64, fixed: f64 }` with `costs(AssetClass)`, plus `tradable_in_india()`
    and `indian_route()` (for example GC=F gives GOLDBEES.NS).
  - Moved from `plain.rs::Kind`; `Kind` maps from it.
- **Costs follow the class.** `plain::pnl`, `plain::mountain`, `goal::goal_odds`, the planner's
  per-holding costs and the signal verdict threshold (`signals.rs`) take `Costs` instead of the
  global constants. Cash funds and NSE ETFs are unchanged.
- **Data.** `quality::unrecorded_splits` is off for currencies, futures and indices (they have no
  splits). Futures roll jumps are kept and reported in the data-quality list ("contract roll on
  …"), not adjusted.
- **Delayed feeds (#238 folded in).** The quote gets `behind_secs` (now minus the last trade) and
  `feed_lag` (the market's normal lag: NSE about 2 s, BSE 15 min, CME 10 min, from
  `markets.rs`). Instrument, Explore and Today then label "10 min behind" instead of "live".
- **App cards by class.** Company and 5-Star cards for shares only (fixes GOLDBEES getting them,
  and BAJAJ-AUTO being wrongly excluded by `contains('-')`). Currencies and commodities get a
  "How to hold this in India" line: tradable pair or watch only; ETF route; for INR pairs, "up =
  weaker rupee".

### PR 2: results in rupees for foreign-currency instruments
- **`gm-api`.** For an instrument whose currency isn't INR (GC=F, CL=F, BTC-USD, AAPL, EURUSD), it
  also fetches `{CUR}INR=X` (10 years). It builds the rupee series as price × rate, on dates both
  have; a missing rate day uses the last known. Reuses `boards::inr_rate` and the GBp handling.
- **What uses the rupee series.** The profit-or-loss rows, the mountain, goals and the futures fan
  in ₹ use it, so a ₹10,000 result includes the currency move. Statistics stay in the
  instrument's own currency, labelled "in USD".
  - For an INR pair the series *is* the rupee view, so there's no conversion.
  - The response says "In rupees: includes the dollar's move against the rupee (+x% over the
    period)".
- **Pure maths in `gm-domain` (`fx::to_rupees(bars, rate_bars)`).** It gets a hand-checked test
  and a check that a USD asset flat in dollars shows exactly the rupee's move.
- **Pasted holdings (`portfolio.rs`).** They use the same rupee series, so currency risk is no
  longer "left out". That note is removed.

### PR 3: Explore lists, Today, home and Plan
- **Two new markets:** "Currencies" (the 11 pairs above) and "Metals & energy" (the 9 futures,
  plus NSE gold and silver ETFs).
  - Curated member files, `index_members/fx.txt` and `index_members/commodities.txt`, each with a
    `# Source:` line citing Yahoo, RBI or NSE.
  - The member-file test is relaxed for curated boards: no Wikipedia source, 7 or more members.
- **Screen for these classes (`screen::screen_market`).** No traded-value rule, because
  currencies have no volume and index-like futures don't need one. History of 2 years or more,
  swings of 60% or less. Reasons in plain words, including the tradable or watch-only route.
- **Board currency per item, not per board** (mixed USD and INR rows). Explore's "Traded a day"
  shows "–" for these markets, and the Beijing hint shows only on the China board.
- **Today:** a "Currencies" group (EURINR, GBPINR, JPYINR) and a "Metals & energy" group (GC=F,
  SI=F, HG=F, BZ=F), next to the existing gold, silver and rupee group.
- **Home cards:** adds Silver (BeES) and Brent crude.
- **Plan:** adds "All in the silver ETF" and an equal-risk NIFTY, gold and silver choice, from
  SILVERBEES in the NSE store.
- **Tests:** `lib.rs` asserts `markets.len() == 10`, which becomes 12. The Explore tab test gains
  the new markets.

## Files (main ones)
- `gm-domain`:
  - `src/asset.rs` (new) and `src/fx.rs` (new);
  - `analysis/plain.rs` (`Kind`, `pnl`, `mountain`), `analysis/goal.rs`, `analysis/planner.rs`,
    `analysis/signals.rs`;
  - `quality.rs`, `analysis/screen.rs`.
- `gm-integrations`: `markets.rs` (feed lag, class helpers) and `universe.rs` (Today groups).
- `gm-api`:
  - `lib.rs` (analyze, quote, goal, OpenAPI), `boards.rs`, `exchange.rs`, `today.rs`,
    `portfolio.rs`, `plan.rs`;
  - `index_members/fx.txt` and `index_members/commodities.txt` (new).
- `apps/desktop`: `instrument.rs`, `explore.rs`, `home.rs`, `today.rs`.
- Docs:
  - CONSTANTS (costs with sources), METHODOLOGY ("Asset classes, costs and the rupee view"),
    API, STATUS, HISTORY;
  - AGENTS (repo map, and a gotcha on futures rolls and FX with no volume);
  - CHART-TO-QUANT is not needed: no trading idea drives a call.

## Verification
- **Tests:**
  - `cargo test -p gm-domain`: asset classes; costs per class; rupee conversion by hand; splits
    off for `=F`;
  - `cargo test -p gm-api`: boards, the rupee series in analyze on the stub, the markets count,
    the plan's silver choice;
  - `cd apps/desktop && cargo test`: cards by class, the "behind" label, Explore's new markets;
  - `scripts/check.sh`.
- **Real run against a local server, then production after each deploy:**
  - GC=F in rupees: the profit-or-loss row equals the dollar result times the dollar's move,
    worked by hand for one period.
  - USDINR shows "up = weaker rupee" and "tradable in India".
  - AUDUSD shows "watch only".
  - CL=F shows "10 min behind" in market hours.
  - GOLDBEES has no company or 5-Star card.
  - Explore "Currencies" and "Metals & energy" fill, with no "Avoid: ₹0 traded".
  - Web screenshots of each.
- `audit_live` still matches on GC=F and USDINR=X (the audit compares native-currency numbers);
  then the production smoke test.
