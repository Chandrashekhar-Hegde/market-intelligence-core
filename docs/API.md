# API Contract

The HTTP API is a thin runtime wrapper over the deterministic domain core. The
decision path accepts explicit input facts and does not fetch data on its own.

## Operational Endpoints

- `GET /health` returns a liveness response for the API process.
- `GET /ready` reports that the service is ready.
- `GET /version` returns the API version.
- `GET /openapi.json` returns the OpenAPI 3.1 contract.

## Market Data Endpoints

Live data for any exchange from Yahoo Finance (free end-of-day data and quotes delayed by about 15 minutes; unofficial
endpoints). Responses are cached in-process for 60 s (`5d`/`1mo`) or 15 min.

- `GET /api/v1/instruments/search?q=&country=&exchange=` returns
  `{results: [{symbol, name, exchange, country, quote_type}], markets: [{country, exchange, count}], sources}`.
  - **Backups (#181):** Yahoo sometimes answers a cloud server's search with an empty list. Then
    the server searches NSE's own listings from the daily files (by symbol, and by company name
    once the newer files have named them) and OpenFIGI, Bloomberg's free symbology service
    (shares and ETFs on the exchanges the app charts, mapped to Yahoo symbols). `sources` says
    which answered: `["Yahoo"]`, or e.g. `["NSE daily file", "OpenFIGI (Bloomberg)"]`. A Yahoo
    error is returned only if the backups find nothing too. Not used: Google Finance (no API,
    and its terms don't allow scraping), Bloomberg's paid feeds, and the NSE website's JSON API
    (its terms forbid automated access).
  - **Coverage:** every exchange, covering equities, ETFs, indices, funds, crypto, FX and futures;
    options are excluded. `q` is 1–64 characters.
  - **Filters:** `country` (India, USA, UK, Japan, Global for crypto/FX, …) and `exchange` (NSE,
    BSE, NASDAQ, NYSE, London, …) are case-insensitive; `all` or omitted means no filter. Indian
    listings come first. `markets` counts every match before filtering, for the UI's chips.
  - **Added beyond Yahoo's search:** Yahoo's search rarely returns BSE listings. For the first six
    NSE equities the server tries the `.BO` twin through the quote endpoint and adds those that
    exist. A typed exact ticker (`500325.BO`, `INR=X`) is resolved the same way.
- `GET /api/v1/bars?symbol=&range=` returns `{chart, quality}`. `range` is one of
  `5d 1mo 3mo 6mo 1y 2y 5y 10y max` (default `1y`). `chart.bars` are completed
  daily bars, oldest first: `close` is split-adjusted and `adj_close` is split- and
  dividend-adjusted. If the session is still open, the forming bar is dropped.
  `chart` also carries `corporate_actions`, `source` and `fetched_at`. `quality` is
  the data-quality report: OHLC consistency, non-positive prices, zero-volume days,
  missing days versus NIFTY's trading days (INR listings only), staleness, and
  return outliers above a robust z of 8.
- `GET /api/v1/quote?symbol=` returns `{quote, source, fetched_at, delayed: true, close_range}`.
  `close_range` is `[low, high]` while the session runs: where today's close is likely to land
  (90%), from the price now, a year of open-to-close moves and the share of the session gone
  (`analysis/close_range.rs`); `null` otherwise.
  `quote.market_open` is true only during the regular session; it uses Yahoo's trading
  period, so it is also false on exchange holidays.
  It also carries Yahoo's `change`, `change_pct` and `day_volume` for the latest session.
- `GET /api/v1/intraday?symbol=&range=1d|5d` returns `{chart: {meta, interval, previous_close,
  session_start, session_end, points: [{t, open, high, low, close, volume}], source, fetched_at}}`
  for the live chart: `1d` is 1-minute bars of the latest session, `5d` is 5-minute bars. `t` is
  Unix seconds. `previous_close` is the price today's change is measured from (last price minus
  Yahoo's day change). Cached for 30 s; display only, never used in the analysis.
- `GET /api/v1/news?symbol=` returns `{query, articles: [{article: {title, url, publisher, source,
  seen_at, summary}, impact}], sources: [{name, ok, count, error}], benchmark, beta, fetched_at}`.
  - **Sources**, all free and keyless, fetched at once:
    - Google News RSS (the company name, India edition, last 3 days);
    - the Economic Times and Mint markets feeds (items naming the company);
    - GDELT.
  - **Merging:** stories are de-duplicated by title and sorted newest first.
  - **Failures:** each source reports `ok`, `count` and any `error`. A failed source never empties
    the list; the response is `503` only when every source fails.
  - **`impact`:** the price move since the story from 5-minute bars, the part beyond β × the home
    index, and how often a move that size happens by chance. It is null outside the intraday
    window.
  - **`reading`** (per story): `{kind, direction, materiality, reason, reader}`.
  - **`vote`** is the news score. **`reader`** is `built-in` or the configured model
    (`GM_LLM_BASE_URL`, `GM_LLM_MODEL`, `GM_LLM_API_KEY`; any OpenAI-compatible endpoint).
- `annual` and `quarterly` are lists of `{end, values}`, oldest first.
  - `values` maps a line to its number. The lines are TotalRevenue, GrossProfit,
    OperatingIncome, EBIT, NetIncome, InterestExpense, DepreciationAndAmortization, TotalAssets,
    CurrentAssets, CurrentLiabilities, CashAndCashEquivalents, LongTermDebt, TotalDebt,
    StockholdersEquity, RetainedEarnings, OrdinarySharesNumber, OperatingCashFlow,
    CapitalExpenditure and FreeCashFlow.
  - A line Yahoo doesn't have for a period is absent, never 0.
- `currency`, `source` and `fetched_at` give the provenance.
- Yahoo serves about four years of annual figures and five quarters free.
- An index, fund or currency comes back with empty lists and a `note`. An answer Yahoo sends that
  can't be read is a 503 carrying the start of the body, never an empty list.
- Kept in memory for a day.

## Analysis Endpoint

`GET /api/v1/desk` is the market news desk: `{sources, stories, leans, reader, as_of}`.

How it is kept fresh (0.22):
- The server builds the desk every minute, around the clock, and every request reads that build.
  A request fetches the feeds itself only when there is no build from the last 3 minutes.
- `as_of` is the build's time, so it only moves forward. Before 0.22 it was the newest story's
  time, which jumped back when a feed dropped out.

Fields:
- `sources`: each feed and search with `ok`, `count`, `error` and `lag_minutes`.
  - A failing source keeps its last good stories (`kept: true`) instead of vanishing.
  - `lag_minutes` is the median, over the source's last 50 new stories, of the time from the
    publisher's timestamp to this server first seeing the story. A story counts only if it is
    newer than the source's newest one at the previous build, because a search that re-ranks an
    old story into its results isn't a slow feed. It is null until the source has new stories.
- `stories`: `{title, url, publisher, source, seen_at, theme, impacts: [{asset, direction, reason}]}`.
  A story carried by several sources keeps its earliest time.
- Each story (0.23) also carries `companies` and `importance`:
  - `companies` lists the NIFTY 50 companies its title names (whole-name matches), each as `{symbol, name, direction, materiality, kind, reason, reader, lean}`. The reading is the company reader's (Gemini when it has read the headline, the built-in reader until then). `lean` is the company's lean today from the Today list, `{action, proven, exit}`.
  - `importance` is `high` (a company reading of 3, or three or more markets moved), `medium` (a reading of 2, or any market moved) or `low`. It is uncalibrated, like the readings.
  - Each of `impacts` keeps its `reason`.
- `leans`: one per asset, `{asset, label, symbol, score, lean, drivers}`.

The leans are uncalibrated and never feed the advice.

`GET /api/v1/today?extra=SYM,...` is the daily list: `{as_of, notice, items}`. Each item is
`{symbol, name, group, currency, instrument_type, last_price, change_pct, last_date, return_1y,
vol_annual, lead_model, prob_gain_1m, prob_gain_3m, prob_loss_10pct_3m, range_3m,
chance_check_3m, advice, news_vote}`, or `{symbol, group, error}` when an instrument can't be
analysed. `extra` takes at most 20 watchlist symbols. Items are cached for 30 minutes.

`GET /api/v1/calibration?reader=best|built-in|model` reports the calibration run (live recording
plus the historical backfill).
- **Fields:** `{recording, reader, n_records, model_readings, first_seen, last_recorded,
  company_events, company_events_read_by_model, market_events, min_events, after_1_session,
  after_5_sessions, fitted_weights, note}`.
- **Studies:** each `after_*` holds `company` and `market` lists of
  `{group, direction, n, mean, se, hit_rate, enough}`.
- **Weights:** `fitted_weights` is `{per_kind, tested, n_events, first, last}`. These are the
  weights the news vote uses.
- **Off:** `recording` is false when `GM_DATA_DIR` is unset.

`POST /api/v1/calibration/import?file=backfill|model` appends JSONL (under 2 MB per request):
backfilled headlines in the recorder's format, or model readings `{title, reading}`. Records
already present are skipped. `scripts/upload_backfill.sh <data-dir>` sends a workstation backfill
in chunks. Like every route, it needs the beta token.

Bars carry `chart.splits_inferred`: splits or bonus issues Yahoo hadn't adjusted for, applied before anything is computed (`[date, ratio]`).

`/api/v1/analyze` adds `news_weights` (`{fitted, n_events, first, last, voting_kinds}`), so the
page can say how the news vote was weighed.

`GET /api/v1/projection?symbol=&price=&days=&seed=` returns the forecast fans recomputed from a
live `price`: `{symbol, price, last_close, last_date, computed_at, history_days, drift_from,
projections}`, with `projections` shaped as in `/analyze`. The 10-year daily fit is cached per
symbol until the next close. A price more than about 50% away from the last close is a 400.
- `days` (1–1250): one fan that many sessions long, for the futures chart; fans over 250 days
  keep every k-th day (each fan point's `day` says which). Without it: 5, 21 and 63 days.
- `drift_from`: for a single stock, the home index whose long-run growth replaces its own;
  otherwise `own history`.
- `seed`: a number, `random`, or omitted for a seed from the data (symbol, last close date,
  price). The same holds for `/analyze` (with the last close as the price).
- Each projection has `highlights` (`bad`, `typical`, `good`: `path` and `ends_above`, the share
  of futures ending higher) and `chance_error` (the simulation's 95% margin on any chance).

`GET /api/v1/goal?symbol=&amount=10000&goal=&max_loss=` (profit goals): `{symbol, amount, goal,
max_loss, model, rows}`, one row per period (1, 3, 5, 21, 63 sessions) with `n_stretches`,
`ends_at_goal`, `touches_goal`, `goal_first`, `limit_first`, `neither` (shares),
`median_days_to_goal`, and the realistic goals `realistic_touch_half`,
`realistic_touch_two_in_three`, `realistic_end_half` (₹ after costs). `goal` 0 or none answers with
the realistic goals; `max_loss` defaults to 5% of the amount. `/api/v1/plan` takes `goal=` too:
each option then carries `goal_chance` and the pick is the likeliest to reach it within the limit.

`GET /api/v1/market` was removed in 0.39 with the Markets screen (docs/plans/phase-0.37.md §6).

`GET /api/v1/universe?view=consider|avoid|all&kind=stock|etf|all&q=&limit=` (Phase 0.12): every NSE
EQ-series listing screened from NSE's daily files: `items[]` with `symbol`, `etf`, `n_days`,
`median_value` (₹ a day), `vol_annual`, `return_1y`, `worst_fall_1y`, `last_close`, `verdict`
(`consider` | `avoid`) and `reasons`. The store fills itself on start (about 10 minutes for two years)
and tops up after 18:45 IST.

`view=five_star` (0.16, #231, NSE and BSE only) is the partner's 5-Star watch. It lists liquid
stocks (verdict `consider`, not ETFs) whose 5-Star checklist holds at the latest close and that
are within 5% under the base's high, or above it. Breakouts come first. Each item's `reasons` gives
the setup's numbers.
- The bars are rebuilt from the store: closes adjusted backwards for splits, and open, high and low
  from the full daily file.
- `note` gives the tested record. It is a watch list, never a call.
- Since 0.23, rows one checklist item short follow the full matches. Their `reasons` begin "Almost there: lacks …", from `setup::Check::missing`. `q` narrows this view and `momentum` as it does the others.
- Every other view also answers `avoid_reasons` (0.23): `{thin, new, jumpy}`, how many avoided listings each reason covers.

Since 0.14 (#192) `market=` picks the exchange: `nse` (default), `bse` (the BSE listings of NSE's
screened shares: `suffix` is `.BO`; BSE's own file isn't fetched because its terms couldn't be
confirmed), `nyse` and `nasdaq` (every US common stock), `us` (S&P 500), `fx` and `cmd`. The UK,
German, European, Japanese, Hong Kong, Chinese and Singapore boards were removed in 0.39: untested and
not traded here (docs/plans/phase-0.37.md §6). The S&P 500's members come from
`crates/gm-api/src/index_members/*.txt` (written by `scripts/index_members.py`, each with its
Wikipedia source and date) and are screened on five years of Yahoo daily bars, refreshed once a day
at one symbol a second; `median_value` is in rupees at the day's rate, `last_close` in the market's
`currency`. Every answer also carries `markets` (each with its `as_of`), `suffix`, `names` and a
`note`; a market not yet fetched says so in `note` rather than looking empty.
`GET /api/v1/projection` also returns `first_date` (the first daily bar used) and `drift_annual`
(the average daily log return the futures use × 252: the home index's for a single stock, see
`drift_from`) since 0.14 (#193).

Since 0.14 `/projection` also returns:
- **`projections`:** includes a `"filtered"` fan (filtered historical simulation: past days rescaled to today's GARCH volatility). Each fan carries `likely_band` `[lo, hi]`, the narrowest price range holding 20% of the endings.
- **`chart_model`:** `"filtered"` or `"bootstrap"`, the fan the chart should show for the period asked (`days`). It is `"filtered"` only where that instrument's walk-forward showed its 90% range held closer to 90%.
- **`filtered`:** that walk-forward for the period: `n`, `held_filtered`, `held_past` and `better`. It is null beyond 3 months or without `days`.
- **`regime`:**
  - today's state: `state` (`uptrend`/`downtrend`), `days_in_state`, `trend` (log distance from the 200-day average), `return_3m` and `vol_ratio` (21-day against 250-day volatility);
  - `check` for the period: `ends_higher_in_state`, `ends_higher_all`, `n_test`, the two Brier scores, `p_value`, `p_holm`, `better_first_half` and `used`.
  - When `used` is true, `drift_from` reads "past uptrends like today's" (or downtrends) and `drift_annual` is that regime's growth.

`GET /api/v1/warnings?symbol=&limit=` (0.14, #174): today's cautions from NSE's latest daily
file. `listings[]` (most serious first) carry `symbol`, `name`, `risk` (`unusual` |
`manipulation`), `flags[]` (`detector`, `risk`, `fact`) and today's traded `value`; `symbol=`
(RELIANCE, RELIANCE.NS or RELIANCE.BO) returns just that listing. `study[]` has each detector's
firings, hit rates in both halves, the base rates, the share that reversed, the binomial and Holm
p-values and `proven`; also `as_of`, `days`, `days_with_delivery`, `split_date`, `n_flagged`,
`note`. Computed when new daily files arrive; never a buy or sell.

`GET /api/v1/funds` was removed in 0.39 with Explore's Park cash, Index funds and Active funds tabs (docs/plans/phase-0.37.md §6). AMFI's fund list is still read, only for the planner's cash choice, until the trade planner replaces Plan.

`GET /api/v1/plan?amount=10000&days=3&max_loss=500&picks=RELIANCE,ITC` (Phase 0.12): the
time-bound planner. `amount` ₹1,000 to ₹100 crore, `days` 1 to 750 trading days, `max_loss` ₹
(default 5% of the amount), `picks` up to 10 NSE symbols. Returns `plan.options[]` (each with
`bought` units, `cash_left`, `costs`, `median`, `low`/`high` (90%), `worst_5_avg`,
`profit_chance`, `percentiles`, `within_limit`), `plan.pick`, `plan.why`, `history_days` and
`method`. `leans` (0.22) gives each NSE holding's lean today with news applied: `action`,
`news_driven`, `driver` (`words`, `url`), `headline` and `spark`. Momentum stocks are offered only
when their lean is Buy now. 400 while the fund list or exchange store is still loading.

Since 0.29 the answer also has:
- `period`: what the chosen period means in rupees. Under 21 days, it compares the NIFTY 50
  ETF's trading costs and typical result with the pick.
- `best_outside`: the best choice beyond the loss limit (`name`, `median`, `profit_chance`,
  `worst_5_avg`, `words`).
- `cash_funds`: the typical overnight fund's yield and three named examples.

The cash choice is named "Park it in an overnight fund", not after one fund house.

Since 0.23 `/api/v1/plan` also takes:
- `pools`, comma-separated: `cash`, `etfs`, `momentum`, `five_star` (shares passing the 5-Star
  check today), `buy_now` (the most traded NSE shares leaning Buy now) and `picks`. Cash is
  always in. Without it: cash, ETFs, momentum (from 126 days) and picks. With it, shares are
  offered at any period.
- `weights` for your picks, e.g. `RELIANCE:40,ITC:60`, which adds "Your picks at your weights".
- `intraday=true`, a day trade: each choice is bought at the open and sold by the close, on
  every past session that NSE's full daily file covers for all its holdings (at most 500). The
  costs are `EQUITY_INTRADAY` (0.126%). A stop counts as hit when the day's low reached it.
  ETFs are left out and named in `skipped_picks`: their official open is the pre-open auction
  price, which runs high. The default pools for a day trade are `buy_now` and `picks`. When
  nothing is left to buy, the route answers 400 with the reason.
  `fan` is `null`, `evidence` carries `SHORT_TERM_EVIDENCE`, and `sell_by` is `null` (sell by
  the close).

It also returns:
- `fan`: the pick's results along the way, `[{day, p: [5th, 25th, 50th, 75th, 95th]}]`, at up to
  60 days. These are the same futures as the outcome, so the last median is `median`.
- `how`: five numbered steps with this plan's numbers.
- `pools`: the pools used.
- `intraday`.

`GET /api/v1/universe` for NSE and BSE (0.29) adds `market_today` (`nifty`, `today`,
`over_average`, `live`, `words`). Each `leans` entry has `live_at` when today's live price is in
its action and sparkline.

**Day trading (0.31):** `GET /api/v1/daytrading` gathers short-term trading in one answer:
- `warning`: SEBI's figures;
- `intraday` and `structure`, each with `live` (today's signals), `last_session` (per market, the
  latest recorded session's `date` and `rows` with results), `record` and `study`;
- `indicators.study`: the seven classic rules on 5-minute to 4-hour bars (CHART-TO-QUANT §22);
- `day_trade`: the 09:20 board, which falls back to the last session's picks.

**Structure (0.30):** `GET /api/v1/structure` returns:
- `markets` (`NSE`, `US`, `FX`, `Metals`): per instrument, `reads` for `daily→1h` and `1h→5m`,
  each with `trend`, live `zones` and today's `setup` (`side`, `entry`, `stop`, `target_2`,
  `target_3`, `so_far`, `stopped`) or null;
- `record`: scored 1h→5m setups by market;
- `study`: `bin/structure`'s 72-variant test.

**Intraday signals (0.29):** `GET /api/v1/intraday_signals` returns:
- `markets` (`NSE`, `US`, `FX`), each a list of today's signals: `symbol`, `name`, `rule`, `side`,
  `minute`, `entry`, `stop`, `now`, `so_far` (after costs), `stopped`, `done`, `exit_minute`,
  `date`;
- `record`: the live record by market, rule and side;
- `study`: `bin/intraday`'s 60-session test;
- `warning`: SEBI's figures.

**The opening-range breakout's forward record (§28):** `GET /api/v1/flow` returns:
- `status`: `waiting` (before 09:20, or before the warm-up), `watching` (the pick has not broken
  out), `in` (a trade is open at some level), `closed` (squared off, or no share in play), or
  `off` (`GM_FLOW_OFF=1`);
- `symbol`, `pick` (`long`, `level`, `multiple`), `candidates` (the top 5 in play), `note`;
- `levels`: Safe, Medium and Aggressive, each with `entry`, `stop`, `target`, `size`, `exit`
  (`[price, "Stop"|"Target"|"Close"]`) and `result` (marked at `last_price` while open);
- `fed`: how many streamed trades and Yahoo minutes moved the trades today;
- `board`: all 100 shares, in play first: `symbol`, `price`, `change_pct`, `at`, `source`
  (Upstox's live feed or Yahoo's stream), and once 09:20 has set them `multiple`, `range`
  (high, low), `long`, `level`, `stop`, `target`, `entry`, `exit`, `entered_at`, `exited_at`
  (Unix seconds), `same_minute_stop` and `result` (a Medium trade), and `levels`: per risk
  level `level`, `entry`, `stop`, `target`, `size`, `exit`, `result` (marked at `price` while
  open), the same shape as the pick's `levels`; `board_on_time`: set by 09:21, so the day goes
  to `/data/flow_breaks.jsonl`. A fill on the first price seen after 09:20:30 (the break came
  before the board was set) has no `entered_at`, so it is never measured. `fed.feed` counts
  Upstox trades;
- `record`: the last 30 recorded days (`/data/flow.jsonl`); `summary`: per level `trades`,
  `mean`, `wins`, `tens` (days at +10%) and `growth`;
- `rule` and `warning`: not a proven edge, never a call.

**The self-learner's shadow run (§27):** `GET /api/v1/learner` returns:
- `status`: `waiting`, `live`, `paused` (with `reason` and `paused_since`) or `off`
  (`GM_LEARNER_OFF=1`);
- `today`: the latest mark's predictions, one per share (`symbol`, `mark`, `until`, `pred`,
  `p_up`, `call`: up, down or no trade); empty unless `live`;
- `skipped`: shares left out at the latest mark and why (stale or gappy minutes);
- `warm`: what the model was warmed on; `resets`: blow-up resets today;
- `watch`: the drift alarm's CUSUM with its `k` and `h`;
- `live`: `sessions`, `predictions` and the scorecard over the recorded predictions, or null;
- `backtest`: `bin/s26 learner`'s scorecard (`all`, `by_year`), heat maps (`heat_mark_year`,
  `heat_strength_mark`, `heat_share_year`), drift constants, `edge` (false) and the `bar`;
- `warning`: it failed its test and is never a call.

A scorecard has `up`, `up_given_called_up`, `up_given_called_down`, `called_up_given_up` and `hit`
(each `{hits, n, rate, low, high}`, Wilson 95%), `majority`, `mcc`, `truth`, `brier`,
`brier_skill`, `log_loss`, `auc`, `reliability`, `ic`, `r2_oos`, `trades`, `traded_hit`,
`mean_after_cost`, `t_clustered` and `placebo_p`.

(`/api/v1/intraday` stays the chart's intraday bars.)

**Penny shares (0.29):** `view=penny` on `nse`, `bse`, `nyse` and `nasdaq` lists the tradeable
penny shares checked today, the ones passing the potential rule first, with `penny[symbol]` =
`{passes, why_not, business}`. `/api/v1/potential` adds `penny_study` (`bin/penny`'s test) and
`penny_live` (today's check by board). It also adds `multibaggers_live` (the 0.28 rule on today's
prices, by board) and `live` (`as_of`, `age_hours`, `stale` from 24 hours, `last_problem`). The
studies' `candidates_now` and `passing_now` are no longer served. `/api/v1/health/detail` has
rows for the penny and multibagger check, intraday signals and the NYSE and NASDAQ boards.

**The US boards (0.29):** `market=nyse` and `market=nasdaq` list every common stock on that
exchange (NYSE American with the NYSE) from Nasdaq Trader's daily directory. `market=us` is now
named "US (S&P 500)".
- **Leans:** outside NSE, `leans[*].action` is null and `lean_tested` is false. The lean was
  tested on NSE and showed no edge in the US. Each row's first reason states its lights as
  facts.
- **`view=momentum`** works on every share board: the top 30 by 12-1 momentum among those
  passing the safety checks, with the US test in `note`.

`GET /api/v1/potential` (0.28, Experimental) returns `bin/potential`'s study as checked in:
- `rule`, `start`, `to`;
- `markets[]`, each with `market` (NSE, US), `all` and `rule` (`n`, `median` multiple,
  `doubled`, `five`, `ten`, `lost_half`), `picked_then` (`symbol`, `multiple`) and
  `candidates_now` (`symbol`, `name`, `cap`, `price`, `currency`).

`GET /api/v1/why` (0.27) answers every symbol.
- **New fields:** `title` and `verdict`.
- **NSE and BSE shares:** five sides.
- **Other markets' shares:** Maths (rung `untested-here`; US listings `tested-none`, from `bin/lean_study --market us`), Market, Company and Business.
- **Currencies, metals, energy and coins:** Trend (rung `tested-none`, with `bin/trend_study`'s
  record), Drivers and How to hold it.

`GET /api/v1/company` (0.27) adds `business`:
- `numbers`: EBITDA margin, sales growth, return on equity, EV/EBITDA, profit margin, free cash
  flow;
- `peers`: the industry medians and `n`, the number of companies;
- `view`: reasons against the industry;
- `industry`.

`/api/v1/why` gains a fifth side, `Business`.

`quote.session` (0.28) is set for US shares and ETFs, which trade 23/5 since 6 Dec 2026: one of
`pre-market` (04:00–09:30 ET), `regular` (09:30–16:00), `after-hours` (16:00–20:00), `overnight`
(21:00–04:00, limit orders only) or `closed`. `market_open` is true in any of the four sessions. The
close range is shown in the regular session only.

`GET /api/v1/analyze` (0.28) adds two fields:
- `price_check`: `{verified, compared, mismatches, note}`. For NSE and BSE listings, Yahoo's last 20
  closes are set against NSE's own daily file; "Prices unverified: …" when they differ by more
  than a tick and 0.1%.
- `fallback_note`: set when Yahoo failed and NSE's own files were used. Those hold about two
  years, split- and bonus-adjusted, with no dividends.

`/bars` now falls back to NSE's files for any range, about two years at most; before 0.28 the
limit was three months.

`GET /api/v1/instruments/search?q=&quick=true` (0.27): typing suggestions from the lists the server
keeps (NSE listings by traded value, the world boards' members, currencies and metals), with no call
out; `sources` is `["kept here"]`. Without `quick`, Yahoo answers as before; its answers are now
cached for 10 minutes by query and region.

`GET /api/v1/why?symbol=` (0.26) answers for NSE shares.
- **On NSE's files:** `available`, `symbol`, `name`, `action` (the lean with today's news),
  `red_flag`, `verdict` (what to do, in a sentence), `sides[]` and `how`. Each side is
  `{side: Maths|News|Market|Company, direction, rung: lean|untested|context, text, url?}`.
- **Otherwise:** `available: false`.

`GET /api/v1/chart_signals?symbol=` (0.26) returns:
- `signals[]`: the share's chart signals of the last 5 sessions, each once at its latest, with
  `id`, `side` (1 buy, −1 sell), `age`, a plain `line` and its NSE `record` from
  `bin/chart_vs_maths`;
- `none` when there are none;
- `rise_12_1` and `maths`;
- `which`: which has been more accurate;
- `study`: the period, the t bar and the number of tests.

`GET /api/v1/suggest` (0.26) is "Buy today", rebuilt every 2 minutes. It returns:
- `buy[]`, at most 10, each with `symbol`, `name`, `price`, `momentum`, `exit` (`stop`,
  `sell_by`) and `sides[]`. Each side is `{side: Maths|News|Market|Company, direction, rung, text}`.
- `held_back[]`: candidates left out for a company red flag, in the same shape.
- `market`, `how` and `built_at`.

`GET /api/v1/company?symbol=` (0.26) is what the company says. It returns:
- `profile`: from Yahoo's quoteSummary;
  - `sector`, `industry`, `summary`, `officers`;
  - `total_debt`, `total_cash`, `debt_to_equity` (a share, not a percent);
  - `revenue`, `revenue_growth`, `earnings_growth`, `profit_margin`;
  - `insiders_held`, `institutions_held`;
  - `insider_trades`: Yahoo gives no buy or sell side for India.
- `facts`: what the view reads, including `debt_change` from the annual statements.
- `events`: the share's NSE announcements, newest first, kept since the server started reading
  them. Each has `symbol`, `company`, `subject`, `text`, `url`, `at`, `kind` and `direction`.
- `view`: `direction`, `reasons[]` and `red_flags[]`, each `{direction, text, url}`.

`GET /api/v1/daytrade` (0.24) is "Day trade today". It returns:
- `status`: `open`, `closed`, `before` (no scan yet today; the last kept session is shown) or
  `no_session` (NSE closed).
- `date`, `scanned` (shares read at 09:21) and `picks[]`. Each pick has `symbol`, `name`,
  `order` and `progress`:
  - `order`: `prev_close`, `first_trade`, `gap`, `entry` (09:20), `stop`, `shares`, `amount`,
    `loss_at_stop`;
  - `progress`: `price`, `low_since`, `result` (after costs, as a share of the buy) and
    `state` (`open`, `stopped` or `closed`).
- `rule`: `gap`, `stop`, `universe`, `entry`, `exit`, `capital`, `risk`, `cost`.
- `study.at_0920`: the rule at 09:20 on Yahoo's 5-minute bars (trades, days, win, mean, t).
- `record`: `since`, `picks`, `won`, `mean`, read from `day_trades.jsonl` on the volume.

`GET /api/v1/brief` is the live brief (0.22; it replaced 0.11's morning brief). The server
rebuilds it every 2 minutes, around the clock, starting once the Today list is warm, so nobody
waits for it. Fields:
- Since 0.24 the first section is "Sell now (if you own it)", from `facts.sell_now`: shares whose
  latest streamed price is at or under their lean's stop, or that today's news turned to Avoid.
  Each is listed there only.
- `sections`, each with a `title` and `bullets`, written by rule from the facts: "Sell or trim (if
  you own it)", "Buy now", "Watch", "What's moving now" and "1 day · 3 days · day
  trading" (the 3-year "Invest in" section went in 0.40, #382).
- `facts.sell`, `facts.buy` and `facts.watch`: the lines behind the first three sections. Each has
  `name`, `symbol`, `line`, `news` (today's news decided it) and `url` (the story).
  - The Today list's leans are refreshed with the latest news overlay every time.
  - A proven call is left alone.
  - Each share appears in one list only: a jumpy share leaning Buy now goes under Buy, marked
    "buy less".
- `events`: the desk's market-moving stories, each with `title`, `url`, `publisher`, `seen_at` and
  `moves`.
- `facts.news_turned`: how many NSE shares today's news turned to Buy now, Avoid or Wait.
- `lead`: two or three sentences on top. A model writes it only when the facts changed (headlines
  included), at most every 15 minutes (`lead_at`, `lead_tried_at`), and only if every number in it
  is in the facts. Otherwise the app's own sentence is used, and `writer` is `template`.
- `as_of`: when the brief was built.

A brief saved on the data volume answers at once after a restart (one saved before 0.22 is rebuilt
instead).

`GM_LLM_API_KEY` may list several keys separated by commas: when one is refused for its daily
limit, the reader moves to the next.

`GET /api/v1/analyze?symbol=&range=10y&benchmark=auto&seed=&paths=2000` analyses any symbol (default `10y` since 27 Nov 2026; the app offers 5 or 10 years):
an identical request within 60 s is answered from memory, since the prices under it are cached for about a minute anyway; `seed=random` never is (#239).

- `plain` (Phase 0.11) is the analysis in plain words, from `gm_domain::analysis::plain` and shared
  with the desktop app: `action` (`buy`, `sell`, `trim`, `keep`, `watch`), `headline` (one line;
  never a bare "Hold"), `answers` (if you own it; trading in the next days; the 3-year answer and
  its `fd` parameter were removed in 0.39), `ranges` (1 week, 1 month and
  3 months: 5/25/50/75/95th percentiles of the instrument's own past stretches, with `held`, how
  often that range held on past dates), `direction`, `how` and `track_record`.
  `/api/v1/today` items carry the same `action`, `headline` and `answers`.
- `scoreboard` (0.12): `[{claim, result, verdict: real | not_real | too_little_data}]`, "Is the maths real?".
- `lean` (0.20, #276): Buy now, Wait or Avoid, from `gm_domain::analysis::lean`. Null under about
  a year of history.
  - `{action: buy_now | wait | avoid, headline, votes[{name, state: for | against | neutral, words}], record{days, rose, low, high, any_day, any_days, matched}, flip_level, proven, todo}`.
  - `matched` says which past days count: "trend, momentum, swings and big fall" when that mix
    happened on at least ten months' worth of days, otherwise "trend and momentum".
  - `todo` is set for every lean: `{buy_near, stop, capital, shares, amount, loss_at_stop, impact, record}`, sized for ₹10 lakh at 0.6% risk.
  - `exit` (0.23) says when to sell: `{stop, sell_by}`. Sell at a close below `stop` (the same as `todo.stop`), otherwise on `sell_by`, 21 weekdays after the last close (the month the lean was measured over). Every lean carries one: on `/analyze`, `/today`, `/compare`, the `leans` of `/universe` and the holdings of `/plan`.
    `record` (null without history) replays the trade on the matching past days:
    `{matched, trades, hold, with_stop, stop_share}`, where `hold` and `with_stop` are
    `{profit_share, low, high, avg_win, avg_loss, expected, best, worst, any_expected, any_profit_share}`
    as shares of the price paid, after costs.
  - A proven call replaces the lean (`proven: true`, the call's headline).
  - Otherwise the headline ends "Not a proven edge".
  - `/api/v1/today` items carry the same `lean`.
  - Since 5 Dec 2026 (0.21): `news_driven` (today's news decided the action, no track record
    yet) and `driver` `{words, url}` (the story or move behind it, with its link).
- `news_move` (0.21; also on `/api/v1/today` items): `{stance: -1 | 0 | 1, driver, parts[{source:
  company news | market news | market moves, stance, words, url}], ties[{asset, label, beta,
  next_day}]}`. `ties` are the news assets the instrument moves with beyond its market (|t| ≥ 2
  over two years); `next_day` marks assets that trade while India is closed.
- `spark` (0.20): the last 30 adjusted closes, for a sparkline. Also on `/api/v1/today` items.
- `plain.ranges[]` (0.12) cover 1, 3, 5, 21 and 63 sessions, each with `percentiles` and `dip_percentiles` (0–100) and `model` (`past stretches`, or `jump-diffusion` at 63); `plain.drag` states Itô's volatility drag.
- `report.validation.chance_of_gain[]` gains `range_held`, `direction_right`, `range_now` and
  `n_stretches`.

- `report` holds `distribution`, `predictability`, `volatility` (EWMA and GARCH-t),
  `projections` (Monte Carlo fans for `gbm`, `garch_t` and `bootstrap`, each with 30
  `sample_paths` and a highlighted `typical_path`), `lead_model` and `lead_reason` (the
  projection validation rates best, shown first), `long_run` (1, 3 and 5-year total log return
  percentiles 0–100, resampled with uncertain growth and from actual windows, with
  `n_independent`, `drift_annual`, `drift_se_annual` and `drift_from`: a single stock uses its
  home index's growth), `risk` (VaR/ES, drawdown, Sharpe),
  `benchmark` (beta/alpha), `validation` (walk-forward scores, plus `chance_of_gain`: whether the
  history-based chance of a gain beat a coin flip at 5, 21 and 63 sessions) and `findings`
  (plain-language conclusions).
- `data` carries provenance: source, fetch time, currency, exchange, TradingView symbol and the
  data-quality report.
- `benchmark` records which index was used (`selection`: `auto` or `requested`), whether it
  loaded, and a currency note when currencies differ.
- `signals` holds six literature trading rules, each tested walk-forward on up to 10 years of this
  instrument at 5, 21 and 63 sessions (effect, Hansen–Hodrick t, Holm-adjusted p, hit rate with a
  Wilson interval, `earns_place`, and a plain `verdict`). `advice` holds `stance` (`buy` / `sell` /
  `hold`), `basis` (`proven`, `conflict`, `proven_but_quiet`, `no_evidence`), `headline`,
  `horizon_days`, `review_date`, `confidence`, `flip_level` and one `reasons` line per rule. Both
  are null when the history is too short, and `signals_note` then says why. See METHODOLOGY.md.
  - **News in the advice:** `basis` can also be `news_driven` (no proven rule active, strong news,
    labelled "no track record yet") or `news_conflict` (a proven rule contradicted by strong news →
    Hold).
  - `advice.news_headlines` lists the stories behind such a call.
  - `news_vote` is today's news score. It is null when no news source answered, and for anything
    that isn't a single company stock (news votes only for `EQUITY`).
- **`benchmark=auto`** picks the home-market index from the listing suffix: the S&P 500 for US
  listings, MSCI ACWI for unknown exchanges, and none for indices, FX, futures and crypto.
  `none` skips the exposure section; any other value is used as a symbol.
- **Errors.** `paths` outside 100–20,000, a bad `range`/`symbol`, or too little history (under
  60 returns) gives `400`. An unknown symbol or an unknown requested benchmark gives `404`.
- **Determinism.** The same inputs and `seed` give byte-identical projections.

Formulas, sources and verification: [METHODOLOGY.md](METHODOLOGY.md).

## Access Gate

When `GM_ACCESS_TOKEN` is set, every route except `GET /health` and `POST /access`
requires the token. Send it as
`Authorization: Bearer <token>` or as the `gm_access` cookie. Browsers without the
token get a `401` login form, which posts to `/access`. Calls under `/api/` get a `401` with
JSON instead, `{"error": "An access token is required."}` or `"That access token was refused."`,
so programs can read it (#250). A correct token sets an
`HttpOnly; Secure; SameSite=Lax` cookie that lasts 30 days.

CORS is off unless `GM_CORS_ORIGINS` lists origins; the Dockerfile sets it to `none`
because the deployed app is same-origin. The server listens on `PORT` when it is set (Railway), otherwise on
`GM_PORT`.

## Local Contract Check

```bash
make run-api
make smoke-api
```

The smoke script checks `/health`, `/ready`, `/version`, `/openapi.json` (and that the routes
retired in 0.28 are gone), search, bars, intraday bars, analysis, news (a GDELT 503 is tolerated)
and live prices.

## The web app

`GET /` serves the GPUI app compiled to WebAssembly (`WEB_ASSETS_DIR`), behind the same access
gate. Old `/app` and `/app/...` links answer 308 to `/`. CORS is off by default
(`GM_CORS_ORIGINS=none`): the web app is same-origin and the desktop app is not a browser.

`GET /api/v1/bars` (since 0.14, #45):
- **`nse_cross_check`:** for NSE listings, `compared`, `skipped` and `mismatches[]` (each with
  `date`, `vendor` and `exchange`); see METHODOLOGY.
- **Fallback:** when Yahoo fails for an NSE listing with `range` up to `3mo`, the answer comes
  from NSE's daily files with `source: "nse_bhavcopy"` and a `note`.

`GET /api/v1/plan` also returns `track_record` (0.14, #163): the past-date replay row nearest
the request, with `days`, `limit`, `n`, `mean`, `mean_third`, `mean_nifty`, `mean_cash`,
`beat_cash`, `beat_nifty`, `beat_third`, `breach`, `picks`, and a plain `line`.

`GET /api/v1/analyze` also returns `asset` (0.18, #257):
- `class`: share | etf | index | currency | metal | energy | future | crypto;
- `route`: how a resident of India can hold it, in one sentence, or `null` for shares, ETFs and
  indices;
- `costs`: `{rate, fixed}`, the round trip through that route, used by every rupee result. The
  goal route and the rule test use the same costs.

`/api/v1/universe` for NSE and BSE also returns `leans` (0.20, #276): per listed symbol
`{action, headline, spark, impact_10l}`, on every view including `five_star` and `momentum`
(0.22). The index and curated boards (`market=us`, `fx`, `cmd`) return `leans` as
`{action, spark}`, the spark coming from the bars each board was screened on. `impact_10l` is how far a ₹10 lakh order moves the
price (square-root law). The lean is null under a year of the store's days. Each NSE/BSE item
also carries `lean` (the action alone), worked out once a day when the store is screened, and
`view=buy_now` lists the shares fit to consider whose lean is Buy now, ranked by the past
year's rise skipping the last month (the ranking the momentum study backs) unless `sort` is
given. Since 5 Dec 2026:
- (0.21) each `leans` entry adds `news_driven` and `driver` when today's news changed its action,
  and `view=buy_now` counts that changed action.
- `sort=` orders the whole list before `limit` (every market; 0.33):
  - **Keys:** `lean` (Buy now, Wait, Avoid, then rows with no lean), `name` (A–Z by company
    name), `price`, `value` (traded a day), `from_high` (furthest under its 2-year high first),
    `momentum` (the 12-1 rise), `1d`, `3d`, `1w`, `1m`, `1y`, `vol`.
  - **Order:** each in its natural order; `dir=asc|desc` reverses it.
  - **Missing values** stay last; ties go by amount traded.
  - **Boards without leans** (US, other markets) leave every row without a lean, so `lean` keeps
    them in amount-traded order.
- `q` matches a company name as well as a symbol on NSE and BSE.
- The other markets (exchanges' index members, `fx`, `cmd`) return `leans` too, as
  `{action}` only, from each row's five years of Yahoo closes; a saved board without them is
  rebuilt at start.

`GET /api/v1/universe?market=fx|cmd` (0.18, #259): two curated markets beside the exchanges.
- `fx`, "Currencies": the 7 pairs a resident may trade on Indian exchanges, then AUD/USD,
  USD/CHF, USD/CAD and the dollar index.
- `cmd`, "Metals & energy": gold, silver, platinum, palladium, copper, aluminium, WTI and Brent
  crude, and natural gas futures, in US dollars.
- The rows keep the list's order. They are screened on history and swings only
  (`screen::screen_market`: currency pairs have no volume). Each row's last reason is how a
  resident of India can hold it. `median_value` is 0.

`GET /api/v1/analyze` returns `rupees` (0.18, #258) for an instrument priced in another
currency (not a currency pair):
- `pair` (`USDINR=X`, etc.), `rate_from` and `rate_to` (`{date, rate}`), and a plain `note`;
- `plain.ranges` (behind every ₹ figure) are then built from the price in rupees.

`/api/v1/goal` uses the same rupee prices.

`GET /api/v1/quote` returns `behind_secs` (0.18): seconds since the last trade while the market
is open, `null` when it is closed. `delayed` is now true only when that is over 60 s (a delayed
feed such as BSE or CME, or no trades). Before, it meant "not from the stream".

`GET /api/v1/plan` also returns, since 3 Dec 2026:
- `skipped_picks`: each pick left out, with why (no longer trades on NSE, or not listed).
- `prices_as_of`: the close the prices come from.
- `sell_by`: that many weekdays after the next session; exchange holidays aren't known.
- `stop` and `stopped_chance` on every option: the stop-loss as a fall from the buy price that
  keeps the worst 5% within the limit, or `null` when holding to the end already does; and the
  share of futures in which it sold early.

`GET /api/v1/plan` also returns `choices_why` (0.14, #175). Single stocks (the momentum lean) are offered only from 126 trading days. Their number is set by the amount, so selling charges stay within 0.5% of it (₹10k: 3 stocks, ₹1 lakh: 10).

`GET /api/v1/compare` and `POST /api/v1/portfolio/analyze` were removed in 0.39 with the Compare, Your mix and Holdings screens (the app's new focus is intraday and swing, docs/plans/phase-0.37.md §6).

`GET /api/v1/quote` (since 0.14): a symbol asked for is kept on Yahoo's live stream for 2
minutes after its last request.
- **Price:** while the market is open, a newer streamed tick replaces the cached chart's price,
  change, volume and last-trade time. The answer then has `source: "yahoo stream"` and
  `delayed: false`.
- **Close range:** computed from that live price.

`GET /api/v1/intraday` accepts `range=1mo` (30-minute bars) as well as `1d` (1-minute) and `5d` (5-minute), since 0.15.

`GET /api/v1/live?symbols=A,B,…` (0.15, up to 50) returns the latest streamed trade per symbol:
`{"ticks": {"RELIANCE.NS": {"price", "change", "change_pct", "at"}, …}}`.
- **Unticked symbols:** a symbol without a tick yet (just subscribed, or its market is closed) is
  `null`.
- **Subscription:** each symbol stays on Yahoo's stream for 2 minutes after it was last asked for.
- **No per-symbol fetch:** nothing is fetched per symbol, so Explore asks for its visible page every 2 s.

`GET /api/v1/health/detail` (0.16, behind the gate) says when each source last worked, for the
app's Settings → "Is it working?": `{"checked_at", "sources": [{"name", "last_ok", "detail"}]}`.
- **Sources:** Yahoo's live stream (newest tick), the Today analysis (newest and oldest entry),
  the brief (rebuilt every 2 minutes; who wrote its lead, and why the template did if it did), NSE's daily files (last
  day read), the news recorder (last write), and Gemini (model, which key of how many is in use,
  its last problem).
- `last_ok` is an RFC 3339 time or `null`; `detail` is a plain sentence.

`GET /api/v1/setup?symbol=…&capital=…[&risk=0.006][&target=3][&stop=…]` (0.16, #230): the
partner's 5-Star Setup on one instrument today. It never makes a call.
- `check`: each checklist item with its number (`gm_domain::analysis::setup::Check`), or
  `null` when there is no base (the high of the last 170 sessions is under 80 sessions old).
- `market`: the home index against its 10-day EMA. The book also reads the Smallcap 100; the
  study found adding it changed little, so the live check reads the home index only.
- `stop`, with `stop_from`: yours, the right side's low, or the book's widest (4% under).
- `risk` and `risk_from`: yours, or the book's rule (0.6%, or 0.25% under the 10-day EMA).
- `position`: whole shares, the money, and the loss at the stop with costs.
- `no_edge_win` = 1/(1+R); `breakeven_win` after costs.
- `record`: the study's row for this market filter and the nearest fixed target
  (`five_star.json`), plus `record_book_exit` and `record_summary`.
- `kelly` on that record, and `chance_of_10pct_fall` over the next 50 trades at this risk.
- `verdict`: the study's finding in one sentence.

`POST /api/v1/explain` (0.16, behind the gate) puts one part of a screen in plain words:
`{"section": "...", "facts": {...}}` → `{"text", "writer", "note"?}`.
- The model gets `docs/WRITING.md` and only the facts. Every number in its reply must appear in
  the facts, and the reply must be short; otherwise `text` is `null`, `writer` is `"template"` and
  `note` says why, and the app keeps its own wording.
- Replies are kept per section and facts (memory), and at most 60 model requests an hour go to
  explanations so the news reader keeps its share of the daily quota.
- Facts over 8,000 bytes get 400. Instrument sends the answer, the profit-or-loss rows on ₹10,000
  and the direction line, exactly as the screen words them.

Explore's listings also carry `return_1d`, `return_3d`, `return_1w` and `return_1m` (the last 1, 3,
5 and 21 sessions).
