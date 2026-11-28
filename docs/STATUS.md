# Status

Last updated: 2026-11-26.
Planned work, in order, is in [ROADMAP.md](ROADMAP.md) and the
[milestones](https://github.com/Chandrashekhar-Hegde/market-intelligence-core/milestones).

## Works (real data, tested)

| Area | What you get | Verified by |
|---|---|---|
| Plain answers (0.11) | Every instrument gets one action, never a bare "Hold" (a tested call; "trim to N%" by the tested holder rule; or "index fund instead", "SIP", "buy and hold", "an FD has done as well"), three one-line answers, and "Where ₹10,000 could be" from its own past stretches with how often that range held. Same words in the web advice card, `/today` and the desktop app | Behavioural tests (range holds 90 ± 3 in 100 on i.i.d. data; calm never raises the size); API test; smoke test; desktop screenshots |
| Desktop app (0.11) | `apps/desktop`: native Rust (GPUI via gpui-kit 0.11), no browser. Today (act today / new money / everything), Instrument (search, action, answers, ranges, candles 1y/5y/10y, the maths on request), News desk (which reader read it). Reads the same API with `GM_ACCESS_TOKEN` | Built and run on macOS against the local and production API; screenshots via Metal `render_to_image` (`--features screenshot`) |
| Short-term profit or loss (0.12) | For 1 day, 3 days, 1 week, 1 month and 3 months: the 9-in-10 range in ₹ **after costs** (delivery round trip plus the ₹15.93 DP charge), the chance it ended in profit, the worst 1 in 20, how far it dipped on the way (1 in 20), and how often the range held when tested. Desktop and web, for any amount | Unit tests (costs, scaling with amount, five periods); smoke; desktop screenshot |
| Instant screens (0.12) | The Today list and the brief are kept on the data volume (`today.json`, `brief.json`) and served at once; requests use entries up to a day old while the warmer refreshes every 30 min; the brief is re-worded by Gemini only when its facts change. The desktop app keeps the last copy of each screen on disk and shows it with its time while it refreshes (and says so if the refresh fails) | API test: a saved brief is served after a restart in under 1 s without Yahoo; smoke timing check |
| Desktop chart (0.12) | Scroll or pinch to zoom around the mouse, drag to move through time, double-click for all ten years, hover for the day's prices; range tabs move the window without refetching. Answers show the verdict and one sentence, the full reasoning under "Show the maths". The web app dropped the TradingView widget and the boxed layout | Zoom/pan unit tests; desktop screenshots |
| Morning brief (0.11) | `GET /api/v1/brief`, on top of Today (desktop and web): do now, invest in (3+ years), flagged / going bad, get out or in now, and the 1-day / 3-day / day-trading picture. Facts from the Today scan and news desk; a template writes it, Gemini words it only if every number it uses is in the facts. Rebuilt with each Today refresh | Unit tests (facts, template, invented number caught); smoke test; desktop screenshot with Gemini wording |
| Two Gemini keys (0.11) | `GM_LLM_API_KEY` lists both; when one is refused for its daily limit the reader moves to the other. Headlines are read in shared batches of 25 | API tests: a spent key hands over; 30 headlines from 10 callers take 2–3 requests |
| Your mix (0.11, desktop) | Pick up to 10 of the 66 instruments and an amount: equal-risk weights with correlations (Ledoit–Wolf), bought in whole shares at today's price, cash left over, holdings the amount can't buy listed, the mix's swing against the holdings alone, and its 1-in-20 bad day in ₹ | ERC contributions equal within 1%; whole-share test at ₹10,000 vs ₹10 lakh; desktop screenshot against the local API |
| Search | Any listing on any exchange, **Indian listings first**, with **Market and Exchange filters** (India → NSE / BSE, USA → NASDAQ / NYSE, …). BSE twins of NSE stocks and typed tickers (`500325.BO`) are resolved, because Yahoo's search rarely returns BSE | Mapping on a recorded Yahoo search; API stub tests (filters, twin found, missing twin dropped, typed ticker); Vitest; Playwright; smoke test |
| Market data | **Any exchange** via Yahoo: stocks, ETFs, indices, funds, crypto, FX, futures. Split- and dividend-adjusted daily bars (up to `max`), splits/dividends, delayed last price | Rust tests on recorded responses; API tests on in-process stubs; `scripts/smoke_api.sh`; live check |
| Live prices | `GET /api/v1/stream` pushes ticks from Yahoo's streamer over Server-Sent Events. One shared upstream connection, reconnects, last tick replayed to new viewers | Stub WebSocket test with a forced reconnect; live test (BTC-USD tick, 2 s lag) |
| Intraday + watchlist | `GET /api/v1/intraday` (1-minute today, 5-minute for 5 days). The Markets view opens on **today's minute chart for NIFTY 50**, with ticks appended live, and a **live watchlist** (NIFTY, Sensex, Bank Nifty, Reliance, HDFC Bank, TCS, Infosys, Gold ETF, USD/INR, Bitcoin, S&P 500) on one shared stream | Parser on recorded 1-minute responses; API stub test; Vitest with a fake EventSource; Playwright; live run (BTC chart moved with ticks, 26 Nov 2026) |
| Market state | `market_open` from Yahoo's own trading period, so weekends **and exchange holidays** show CLOSED without a holiday calendar | Unit test; confirmed on the 24 Nov 2026 NSE holiday |
| Data quality | Vendor bad prints (a price that halves or doubles and comes straight back, e.g. GOLDBEES on 19–20 Dec 2019 at 1/100) are removed before anything is computed and listed in the report, and splits or bonus issues Yahoo left unadjusted (TECHM.NS, 19 Nov 2026; TRENT.NS, 1 Jan 2026) are adjusted. Every bar series is checked: impossible prices, gaps vs the home-market index's trading days (34 exchanges + US), stale data, extreme returns (robust z > 8) | Unit tests; shown in the UI |
| Analysis engine | `GET /api/v1/analyze` for any symbol over **10 years by default** (5 on request): return distribution (fat tails, Jarque–Bera, Hill), predictability (Ljung–Box, variance ratios, ADF), EWMA + GARCH(1,1)-t volatility and term structure, seeded Monte Carlo fans (the stock's own history replayed by stationary bootstrap, GBM, GARCH-t; seeds differ per symbol, sample paths and a typical path drawn; the model validation rates best leads; recomputed from the live price every 5 s during a session via `/api/v1/projection`), chances written as "N in 100" with a walk-forward check of whether the chance of a gain beat a coin flip, VaR/ES three ways, drawdown, Sharpe ± SE, beta/alpha vs an automatically chosen home-market benchmark, and plain-language findings. See [METHODOLOGY.md](METHODOLOGY.md) | Matches scipy/statsmodels/arch on 5y of AAPL, S&P 500, NIFTY (`scripts/gen_reference.py`); GARCH parameter recovery on simulated data; determinism per seed; API tests on stubs; live checks across 9 markets |
| Validated advice (API) | `/api/v1/analyze` returns `signals` and `advice`: six literature rules (trend, momentum, short-term reversal, RSI, unusual volume, OBV pressure), each backtested walk-forward on up to 10 years. Buy/Sell only when a rule earns its place (Holm-corrected, beats trading costs, stable, 30+ calls). Otherwise Hold, with the reason. On 26 Nov 2026, 1 of 37 instruments had a proven rule | Matches statsmodels on AAPL; planted trend found; 1.5% false rules on 200 random walks; API test on 10 years of RELIANCE |
| News reading | Every headline is read by a built-in reader (event type, good/bad, how much it usually matters, why), or by any OpenAI-compatible model if `GM_LLM_*` is set, falling back on error. Strong news **votes in the advice**: with no proven rule it makes a Buy/Sell labelled "based on today's news; no track record yet"; against a proven rule it turns the call to Hold. Weights are uncalibrated and documented | Reader tests on real-style headlines incl. negations; combination tests per case; API tests with recorded news and a model stub (incl. fallback); Vitest |
| News | `GET /api/v1/news` and a news panel. It gathers stories naming the company from **Google News, the Economic Times, Mint and GDELT** at once, de-duplicates them and shows which sources answered. For each story it shows the price move since publication beyond what the home index explains, and how unusual that is. GDELT rate-limits Railway's IP; the other sources were added so news works anyway. After a GDELT failure it is skipped for 10 minutes, and no source holds a request up for more than about 5 s (before this, a 10-year analysis took 13–23 s in production waiting on GDELT) | Parsers on recorded Google News, ET and Mint feeds; API stub tests (all sources, one failing, all failing → 503); Vitest; Playwright |
| Real actions | Every advice card answers three questions:
| Graded timing rules | NIFTY 50 stocks' rules are judged with the whole panel (empirical Bayes, corrected for the stocks moving together). Each rule shows its chance of beating trading costs, and a call needs 80 in 100 with 30+ past calls. Others keep the strict test. Result: 1 of 50 stocks qualifies (Power Grid's RSI, no signal today) | Shrinkage, correlation and grading tests; real run over the NIFTY 50 |
| Track record | Every analysis replays the app's holder rule ("hold less when it moves more than usual") on that instrument's history against simply holding, and the advice card shows the verdict and the three worst falls. NIFTY: worst fall −23% vs −38%, better Sharpe. Single stocks: mostly insurance | Domain test on a drawn-out crash; worst-falls test; Vitest; cross-checked against the Python study |
| Short horizons and day trading | Rules are tested at 1, 2, 3, 5, 10, 21 and 63 days (42 tests). The short-term answer states the panel evidence: nothing beats a random entry after costs. There is no day-trading call, and the recorder keeps each day's 1-minute NIFTY 50 bars to test intraday rules properly | Reference values regenerated (statsmodels); research scripts in `scripts/research/` |
| Today's close range | Fitted on the U-shaped intraday variance profile with a calibrated band; held 88.8% of closes out of sample (target 90). Labelled with how often it held | Vitest (interpolation, late-day width, fallback) |
- **Investing for 3+ years:** chance to beat an editable FD rate (default 7%), resampled with uncertain growth; single stocks use their market's growth. What actually happened is shown with how many separate periods it rests on.
- **If you already own it:** today's safe size, given volatility versus normal.
- **Trading in the next days or weeks:** "no timing edge" unless a rule passes.

The Today page leads with "Your best moves today": long-term places for money, index fund versus single stocks, sizes for unusually jumpy holdings, and the weak long-term cases | Domain tests (drift uncertainty, market growth for stocks, horizons, percentiles); Vitest (three answers, FD input, best moves); real-run check |
| Today | `GET /api/v1/today` and a **Today** tab (private beta, labelled "not SEBI-registered advice").
- Scans the NIFTY 50, gold, silver, the rupee, NIFTY, Indian-listed US ETFs, the S&P 500, eight AI companies and the watchlist (67 instruments).
- Calls first; when there are none it says "No Buy or Sell today".
- For every instrument: chance higher in 3 months, chance down over 10%, and whether such chances held up.
- Investing in the US from India: routes, LRS and TCS rules, returns in ₹.
- AI: listed chances, plus private-company news.
- A risk-balanced mix to consider.

Cached for 30 minutes and kept warm in the background | Vitest (quiet day, calls, US/AI cards, mix, errors); risk-mix maths; API stub test; axe |
| News desk | `GET /api/v1/desk` and a **News desk** tab (read by Gemini when configured, see the model reader below): ET, Mint, Business Standard, BusinessLine, CNBC, Bloomberg Markets and three Google News searches (India, global, AI). Headlines are grouped by theme (rates, currency, commodities, flows, AI, market reports), each read for its usual effect on gold, silver, the rupee, banks, IT exporters, oil marketers, crude, US shares and Nasdaq, with a lean per asset. The leans are uncalibrated and shown as pointers, never calls | Reader tests on real headlines from 27 Nov 2026; parser tests on recorded feeds; API stub test; Vitest; axe |
| Model reader | With `GM_LLM_*` set (production: Gemini `gemini-3.1-flash-lite`, free tier), company and market headlines are read by the model in the background, paced and cached. Requests never wait for it, and the built-in reader covers anything unread or failed. The desk says how many headlines the model has read | Parser tests (array errors, `{}` replies, clamping); API test with a stub model (background reading, fallback); real run: 150 desk headlines read in about 90 s, no errors |
| Calibration run | The live recorder (every 30 minutes) plus a three-year Google News backfill of the NIFTY 50 (`backfill_news`), on the Railway volume. The model reads the company headlines (`model_readings.jsonl`). `/api/v1/calibration` runs the event study on five years of prices and fits the news weights: a kind of company news votes only with 30+ events and a significant move the way it was read. A news-driven call needs the expected move to beat trading costs. The weights are refitted every pass, and the advice card says whether they are fitted or judgement | Fit and fitted-vote tests; recorder tests (dedupe, backfill and model files); API test with a temp directory |
| Comparison | The Compare tab opens on **Reliance, TCS and NIFTY** with a plain side-by-side (growth a year, how bumpy, worst fall, today's advice) and sentences on whether they move together and what an equal mix does to the swing; the statistics below are under "Show all the maths". `GET /api/v1/compare` for 2–10 instruments: daily, rank and weekly correlation (weekly first across time zones), rolling correlation, Ledoit–Wolf covariance, PCA market factor, Engle–Granger cointegration with half-life and a multiple-testing caveat, relative performance | Matches pandas/scikit-learn/numpy/statsmodels; a constructed cointegrated pair is found and an independent walk isn't; API tests on stubs |
| Plain-language guide | **How it works** tab: where the data comes from and how live it is, what is and isn't stored, how to read each panel, how models earn trust, limits, glossary | Vitest + axe |
| Web app (plain language) | Markets opens with **what to do** (Buy/Hold/Sell from proven rules, spelled out separately **for someone who owns it and someone who doesn't**, with a legend for "Leans buy/sell", "Has worked here" and "Not proven here"; what each rule sees today, a live note when a tick would flip a rule, and how much to put in for a chosen bad-day loss). Then **likely close today and tomorrow**, recomputed on every tick, and cards that put risk in rupees for any amount. All statistics sit behind "Show all the maths". Three tabs; a compact top bar on phones | Vitest (plain-language maths, every advice state, live flip), Playwright desktop and phone with axe and the overflow check, live spec, screenshots |
| Web app | **Markets** home for any exchange, built from panels you can hide, move, widen or narrow (two columns on wide screens) and resize, remembered per browser with Reset layout: live watchlist, search, today's minute chart, live/delayed/closed quote pill with measured lag, candles moved by ticks, quality badge, corporate actions, analysis panels (findings, forecast fan, VaR/ES, volatility, tests, benchmark exposure), opt-in TradingView live chart | Vitest, Playwright on desktop + mobile with mocked data, axe accessibility check, live spec on real data |
| Hosting | Railway behind a shared access token (bearer or cookie login form); CORS closed; same-origin bundle | Smoke script checks the gate returns 401 |
| Engineering | Pre-push gate running everything CI runs; a fresh clone set up exactly as `AGENTS.md` says passes it (verified 2026-11-24, 85 s) | `scripts/check.sh` |

## Retired from the UI

The **Event lab** fixture tab (5 hard-coded events, the `/decide` workbench, Razorpay test mode) was
removed from the app on 26 Nov 2026; validated advice replaces it. `POST /decide` now answers
410 Gone (#65). The payment test-mode and `/events` fixture routes remain in the API only.

## Doesn't work yet / limits to know

- **Live coverage depends on the exchange.** Measured in a live session on 25 Nov 2026 (#44):
  - NSE stocks and NIFTY stream in **real time, about 2 s behind**, at roughly 1 tick per second.
  - BSE (`.BO`, `^BSESN`) is **exactly 15 minutes delayed** on Yahoo, and the app labels it
    "DELAYED 15 MIN".
  - Crypto and FX lag 1–3 s.
  - Other exchanges follow Yahoo's own terms; many are delayed.
- **Yahoo is unofficial.** It can rate-limit, block cloud IPs or change format. The fallback
  plan is NSE bhavcopy for end-of-day (#45) and a free broker feed for exchange-licensed live
  ticks (#68; needs your Upstox/Angel/Breeze/Dhan account and keys).
- **TradingView**: no data API exists. We embed its free widget for viewing only; its data
  can't be used in our analysis.
- **Validation covers 1-day forecasts.** Every analysis with 600+ returns walks forward and
  scores the 1-day forecast distributions against historical simulation, with VaR backtests.
  The multi-day fans' quantiles are not yet scored separately; their chance of a gain is (`chance_of_gain`).
- **Comparison is descriptive.** Cointegrated pairs aren't backtested as a trading strategy yet,
  and correlations are full-period plus a rolling window, with no regime detection.
- **No accounts**: one shared beta token. No database on Railway (nothing needs one yet).
- Railway deploys from `main` automatically (#43 done).

## Planned

The ordered queue, with each item's state and blockers, is in [ROADMAP.md](ROADMAP.md). The design
is in [plans/](plans/README.md). In short:
- **Phase 1** adds real events and news, a correct event study, and fundamentals with a valuation
  given as a distribution.
- **Phase 2** adds portfolio risk (starting stateless, with nothing stored), then accounts, saved
  portfolios and read-only broker connections.
