# History and decisions

The chronological record of how the project got where it is and why. Read it before reversing a
decision. Newest entries are last.

## Before Nov 2026: v0.1.0-mv fixture console (PRs #27–#33)

- **Shipped:**
  - a deterministic event-scoring and decision engine (`/score`, `/decide`);
  - an operator console with Event Inbox, Decision Workbench, Knowledge and Integrations views;
  - Razorpay test-mode payments, Docker packaging, release automation, and the CI gate.
- **Limits:** everything ran on fixtures. `MockMarketDataProvider` held four RELIANCE bars, and
  there was no HTTP client.
- **Assessment (22 Nov 2026):** the maths primitives were sound, but `/decide` sums about 40
  uncalibrated hand-picked constants. The new analysis path doesn't build on it. It stays as the
  "Event lab (fixtures)", labelled experimental (#65 decides whether to calibrate or retire it).

## 22 Nov 2026: plan and direction

The owner decided:
- India first (later widened to global);
- free end-of-day data plus delayed quotes;
- Railway hosting;
- a private beta behind one shared token, with no accounts yet.

The plan set out phases 0.1–0.5, then Phase 1 (events and fundamentals) and Phase 2 (portfolio).
Its five principles are in `AGENTS.md`.

## 22–24 Nov: Phase 0.1, real data (PR #72)

- **Yahoo chart/search provider:** v8 chart and v1 search, with retries, an in-process TTL cache,
  split- and dividend-adjusted bars, and corporate actions. A still-forming session bar is dropped.
- **Adjusted closes:** indicators and GBM switched to `adj_close`; splits had been corrupting
  returns.
- **Data-quality report:** OHLC sanity, gaps against an exchange calendar, staleness, robust-z
  outliers.
- **Hosting:** the access gate (bearer or cookie form), a CORS allow-list, and `PORT` support.
  The first Railway deploy (22 Nov) was a local `railway up`.
- **Skipped on purpose:** a Postgres cache for bars. Yahoo restates adjusted closes after every
  dividend, so cached rows would go stale silently. The in-process cache is enough for one
  instance.
- **Real-time sources investigated (24 Nov):**
  - **TradingView** has no data API, so it is embedded as a display-only widget.
  - **Yahoo's unofficial WebSocket** streamer works: crypto and FX ticks arrive with 1–3 s lag.
    It is built as an SSE fan-out (`/api/v1/stream`).
  - **NSE ticks** couldn't be measured because 24 Nov was an NSE holiday (#44).
  - **Free broker APIs** (Upstox, Angel, Breeze, Dhan) need the owner's keys (#68).
  - **The NSE website JSON API** was rejected: its terms forbid automated access.
- **UI:** the Markets view became the home screen. The old console moved to the Event lab tab.
- **Local gate:** `scripts/check.sh` with a pre-push hook. CI lint was raised to oxlint with
  `--deny-warnings`.
- **Bugs the new tests caught:**
  - a rustls provider panic that would have killed the live stream in production;
  - two accessibility bugs (sidebar contrast, and a button hidden by `role="cell"`);
  - nine RUSTSEC advisories, fixed by `cargo update`. The chrono "unmaintained" advisory is
    ignored, tracked in #71.
- **GitHub:** 7 milestones, issues with acceptance criteria, and the project board (#3).
- **Deploys:** Railway was connected to GitHub `main` (#43). Since then, every merge deploys
  automatically.

## 24 Nov: Phase 0.2, global analysis engine (PR #73)

- **Scope widened:** the owner asked for any stock on any exchange, analysable without a fixed
  reference index.
  - Search was opened to all exchanges and instrument types (options excluded).
  - `markets.rs` maps the listing suffix to the home-market benchmark (34 exchanges). US listings
    use the S&P 500, and unknown exchanges use MSCI ACWI. Every benchmark symbol was verified
    against Yahoo.
  - Indices, FX, futures and crypto use no benchmark.
- **The engine** (`gm-domain::analysis`) covers:
  - distribution, with Jarque–Bera and the Hill tail index;
  - predictability: Ljung–Box, Lo–MacKinlay variance ratios and ADF;
  - volatility: EWMA and GARCH(1,1)-t by maximum likelihood, using a hand-written Nelder–Mead
    (no optimisation crate);
  - seeded Monte Carlo fans (GBM and GARCH-t);
  - risk: VaR/ES three ways, drawdown, and Sharpe with Lo's standard error;
  - exposure: beta and alpha against the benchmark;
  - plain-language findings.
- **Verification:** `scripts/gen_reference.py` (scipy, statsmodels, arch) on committed 5-year
  data for AAPL, ^GSPC and ^NSEI. Toyota's unusual GARCH fit (persistence 0.60) was checked
  against arch and matches to 7 digits: it is real, not an optimiser bug.
- **Bugs caught:**
  - statrs' t quantile hangs for huge ν (near-normal data). It now falls back to the normal above
    ν = 200.
  - Scrollable tables on mobile failed axe. They now wrap.
- **Decision:** the endpoint is `GET /api/v1/analyze`, one symbol per request. The plan's
  multi-symbol POST was deferred to 0.4's comparison view.

## 24 Nov: Phase 0.3, out-of-sample validation (PR #74)

- **Method:** walk-forward 1-day forecasts after a 500-day warm-up, for three models:
  - historical simulation (the baseline);
  - EWMA-normal;
  - GARCH-t, refit every 63 days and filtered daily.
- **Scores:**
  - pinball loss over 7 quantiles;
  - Diebold–Mariano with Newey–West variance;
  - Kupiec and Christoffersen VaR backtests at 99% and 95%;
  - 90% interval coverage;
  - direction, with an exact binomial test.
- **Verdict rule:** a model earns its place only if it beats the baseline **and** its VaR passes.
- **Real results (10 years of data):**
  - **AAPL:** GARCH-t earns its place.
  - **S&P 500 and BTC:** sharper, but the 95% VaR fails.
  - **Toyota and Reliance:** no better than the baseline.
- **Verification:** the backtest statistics match numpy/scipy, and the harness rates the true
  model correctly on simulated GARCH-t data.

## 24 Nov: documentation hand-off

`AGENTS.md` became the canonical operating guide, with `CLAUDE.md` importing it. This file was
added, `docs/ARCHITECTURE.md` was refreshed for the market and analysis path, and the clean-clone
run of the documented setup was verified (see `docs/STATUS.md`).

## 25 Nov: live NSE measurement (#44)

The first NSE session after the holiday was measured on Yahoo's streamer. NSE stocks and NIFTY
arrive about 2 s after the trade (about 1 tick/s, and the polled quote is within 1–5 s). BSE
symbols are exactly 15 minutes delayed.

The UI had shown BSE as "no live ticks; polling", which was wrong. It now labels the feed
"DELAYED 15 MIN" and keeps streaming the delayed ticks. Because NSE real time works for free, the
broker-feed issue (#68) stays at p1; it is needed only for licensed or BSE real-time data.

## 25 Nov: Phase 0.4, comparison, and the "How it works" guide

- **Engine:** `GET /api/v1/compare` and `gm-domain::analysis::multi` cover:
  - daily, rank and weekly correlation;
  - Ledoit–Wolf covariance (sklearn-exact);
  - PCA by Jacobi rotation (no nalgebra; the matrices are 10×10 at most);
  - Engle–Granger cointegration in both orderings, with MacKinnon critical values checked against
    statsmodels;
  - relative performance.
- **Errors caught while building it:**
  - My remembered 1% critical-value coefficient (−22.527) was wrong; statsmodels has −33.527.
  - statsmodels uses n − 1 as the sample size for those critical values.
  - Duplicate series names now return an error instead of hitting a debug assertion.
- **Multiple-testing caveat:** a live 6-instrument comparison flagged RELIANCE/BTC as
  "cointegrated". With 15 pairs, about 0.75 false positives are expected, so the findings now
  state how many hits chance would produce.
- **UI:** the Compare tab (chips, rebased chart, heatmap, PCA, pairs). Weekly correlation is the
  default when time zones differ.
- **"How it works" tab (#63):** where the data comes from and how live it is, what is stored (no
  market-data database, only a sign-in cookie; the Postgres schema belongs to the Event lab and
  isn't attached in production), how to read each panel, how models earn trust, limits, and a
  glossary.

## 25 Nov: production search incident (#78)

- **What happened:** after #77 deployed, the production smoke test failed. Production answered
  `search?q=reliance` with `{"results":[]}` and status 200, while Yahoo answered the same query
  normally from other networks.
- **Root defect:** the search parser defaulted a missing `quotes` field to an empty list, so any
  non-result body from Yahoo looked like "no matches".
- **Fix:** a missing `quotes` field is now a 503 that includes the upstream body, and quotes that
  all get filtered out are logged at warn level with the body.
- **Upstream cause:** unknown. After redeploying, the query worked and nothing was logged. If it
  recurs, the error message and the `search returned quotes but none were usable` log line will
  show what Yahoo sent.

## 25 Nov: everything on GitHub for collaborators and agents

The owner asked that plans and the full "done / next" picture live on GitHub, so other developers
and AI agents can collaborate.

- **Plans:** committed to `docs/plans/`. That covers the Phase 0 plan with a status header, the
  live-data plan, this collaboration plan, and new step-by-step Phase 1 and Phase 2 plans.
- **Roadmap:** `docs/ROADMAP.md` became the public, ordered queue, with done items linked to PRs
  and a dependency graph. The board stays the owner's private view.
- **Issues:** all open issues were rewritten as work packages (why, scope, approach, acceptance
  criteria, verification, dependencies, owner input). The broken `\n` bodies were fixed. 15
  issues were added (#80–#94) and linked as GitHub sub-issues under #17, #66, #69 and #70. Every
  open issue carries exactly one of `agent-ready`, `needs-owner-input` or `blocked`.
- **Milestones:** 0.2, 0.3, 0.4 and v0.1.0-mv were closed, and the descriptions now give status
  and order.
- **Contributor plumbing:** CONTRIBUTING has *how to pick up work*, a *Definition of Done* and
  *working with AI agents*. There is a new Work package issue template and a new PR template.
- **CODEOWNERS** moved to `@Chandrashekhar-Hegde` (`@llMr-Sweetll` was the old username).
  Discussions are enabled, and `main` is protected for everyone: PR plus green CI, no
  force-push.

## 27–28 Nov: Phases 0.9–0.11, actions that mean something (PRs #144–#156)

The owner said the app said "Hold" everywhere and predictions were often wrong. Tests showed why:
direction forecasts were no better than always guessing "up" (25,000+ forecasts on the NIFTY 50),
while ranges held about 90 times in 100. So the app now speaks in ranges and chances after costs,
never a bare Hold. Gemini reads the news in production (two free keys, a queue, honest error
text); a daily brief is worded by Gemini only when every number in it traces back to the facts.
A native GPUI desktop app became the main UI. Unrecorded stock splits (TECHM, TRENT) produced
false "trim" advice until a split detector removed them.

## 28 Nov: Phase 0.12, money in and money out (PRs #157–#162)

- **What the research found:** on NSE bhavcopy 2016–2026, open-to-close day trading loses about
  0.17% a trade after costs. The gap reversal is real but fades after costs and since 2022. News
  doesn't move the next day. Spreading ₹10,000 over 10 stocks for 3 days made a profit only 17
  times in 100, because of the per-stock charges. Merton jump-diffusion ties the simple method at
  3 months but is better calibrated, so it gives that range. Across the whole NSE, 12-1 month
  momentum beat the market by 0.67% a month after costs, but with a 63-in-100 chance of being
  real after allowing for the ideas tried: shown as a lean.
- **What shipped:** interactive charts and instant cached screens; P&L after costs at 1 day–3
  months; the "Is the maths real?" scoreboard; the probability mountain; every NSE stock and ETF
  and every mutual fund, screened; the time-bound planner.
- **Process:** a force-push of a rebased branch was refused by the agent's safety check; the old
  branch copy was merged in instead (same content, one extra merge commit).

## 29 Nov: Phase 0.13 planned, one GPUI app

The owner asked for one UI on desktop and web, built on Longbridge's GPUI Kit, with proper app
chrome, light/dark everywhere, and the futures chart back. GPUI Kit 0.11 compiles to WebAssembly,
but its guide calls web support "showcase only", so the plan starts with a proof run (#166) with
pass/fail criteria. The seed of 42 is explained (it keeps answers reproducible; the inputs make
them current) and will be replaced by a seed derived from the data (#172). Open checks from 0.12:
the planner replay (#163) and the NSE-hours checks (#164).

## 29 Nov: U1 passed, U2 app frame

The proof run passed: the same GPUI code runs in Chrome and Safari engines at `/app/` (7.8 MB
compressed, about 2.5 s to start after sign-in). U2 then gave the app its frame from
gpui-component: dock panels, a folding sidebar, a theme switch, a status bar, notifications and a
Settings page, all saved between runs. Two web-only snags: the icon loader needs an absolute URL
(the loader page now passes `location`'s full address), and the dock shows a panel's title only
when it is added through `panel_handle`, not as a bare entity.

## 29 Nov: U3, one theme everywhere

Chart, label and badge colours now come from the theme at every render, and every size is named
in `tokens.rs`, guarded by a test. A new contrast test caught a real problem the screenshots
hid: white text on the light theme's green and yellow labels (2.3:1), and the dark theme's own
"foreground" shades (a darker tone of the same hue). Labels now take whichever of the page's two
colours reads better. Removing the fixed 1080 px page widths showed that tables squeezed into a
narrow panel broke their text column letter by letter; tables now keep their columns and scroll
sideways.

## 29 Nov: U4, the futures chart, and a seed from the data

The Monte Carlo futures are back on the Instrument screen, with 1D to 5Y tabs and three
highlighted futures. Two honest corrections came out of building it:
- **The good future isn't exactly 1 in 10.** The path that hugs the 90th-percentile track day by
  day ended above only 16 in 100 futures (5 years), so each label states its own share.
- **Five years of a stock's own growth over-promised.** Replaying Reliance's own days put the
  typical 5-year future at ₹2,995 from ₹1,383. With NIFTY 50's growth, as the long-run answer
  already uses for single stocks, it is ₹2,606.

The fixed seed 42 is gone: the seed now comes from the symbol, last close and price. A planner
API test turned out to depend on luck: its stub history had only two day moves, so the typical
result was a coin flip that the old seed happened to win. It now uses a spread of moves.

## 29 Nov: search backups

On 29 Nov production search for "reliance" came back empty for several minutes while Yahoo
answered the same query from a laptop. Search now falls back to NSE's own listings and to
OpenFIGI (Bloomberg's free symbology service). Google Finance was considered and left out: it has
no API and its terms don't allow scraping.

## 29 Nov: one app, React retired

The owner asked to drop the React site, which had stood still while the desktop app grew, and to
make the web look exactly like the desktop. The GPUI app is now the website at `/`; old `/app/`
links redirect. Ported first, so nothing was lost:
- Compare;
- How it works, rewritten (the React guide still said the seed was fixed and nothing was
  stored);
- every number behind an answer;
- how much to put in;
- the latest price with its trade time;
- today's close range (moved to the server, which has a clock and the exchange's session times);
- data-quality notes;
- search results to pick from.

Dropped with reasons:
- the TradingView widget (a canvas app can't host a web page);
- the fixture "Event lab";
- the minute chart and watchlist.

The React test suites gave way to GPUI UI tests and a browser smoke that CI runs on the real
Docker image. Two test-only bugs turned up: the desktop tests shared one settings file while
running in parallel, and the Compare screen told the screenshot tool it was ready before its
data had arrived.

## 29 Nov: charts that zoom, pages that fill

The owner found that the wheel over a chart moved the whole page and that hiding the news desk
left an empty band. Three causes:
- the chart zoomed but let the wheel through to the page (a test now fails without the fix);
- the wheel direction was backwards on every platform: GPUI reports wheel-up as positive, so
  wheel-up zoomed out;
- every page stopped at 1,100 px.

The browser's own pinch zoom is now blocked inside the app, and the Compare and futures charts
zoom too.

## 29 Nov: a markets home

The Instrument screen used to open straight on NIFTY 50. It now opens on a home page:
- market cards for the indices, the rupee, gold, Bitcoin and the US;
- NSE's movers from the latest daily file, limited to listings fit to consider (otherwise
  circuit-limit penny stocks fill the gainers);
- the instruments opened last;
- the day's headlines.

## 29 Nov: profit goals

The owner pointed out that every screen asked only how much you could stand to lose. Now each one
also asks how much you want to make:
- **Instrument:** the odds of a profit goal per period, from the stock's own past stretches,
  including whether the goal or the loss limit came first.
- **Plan:** picks the choice most likely to reach the goal.

When the goal is out of reach within the limit, the plan says so and says what a bigger loss would
buy. For ₹300 in a month on ₹10,000 with a ₹500 limit, only the overnight fund stays within the
limit, and it makes ₹46. The momentum lean made ₹300 in 47 of 100 futures, but its worst 5 in 100
averaged a ₹2,690 loss.

## 29 Nov (night): the wheel belongs to the page

The owner found the page still wouldn't scroll with the pointer over a chart. That was our own
choice in #188: the wheel over a chart zoomed it and was stopped there, and with charts 320 px
tall a long page became a maze. Now a plain wheel always scrolls the page, and zooming takes
Ctrl/⌘ + wheel (also how browsers send a trackpad pinch) or a pinch on the desktop.

Two more things from the same review:
- The 1Y / 5Y / 10Y buttons sat in the search row and changed a chart far down the page, so they
  looked dead. They now sit in the chart's own header.
- The futures labels said "typical future: 41 in 100 end higher". That path was the one closest
  to the median day by day, and where it ended was luck. Highlighted futures are now picked by
  where they end first, so "half ended higher" is true of the middle one.

## 29 Nov (night): every exchange in Explore

Explore covered only NSE. The owner asked for BSE, Singapore, Hong Kong, China, Japan, Germany,
Europe and the US, and chose to screen each on its main index's members, with NSE kept whole.
- **Members:** about 1,360 companies, taken from Wikipedia by a script (`scripts/index_members.py`)
  so lists can be refreshed when the indices change.
- **Prices:** five years of Yahoo daily bars per member, fetched once a day at one symbol a second.
  This fetch skips the chart cache, which never evicts and would otherwise hold about 100 MB.
- **BSE:** its website serves a script shell to automated clients, so its terms couldn't be read.
  As agreed, Explore lists the BSE listings of NSE's shares instead.
- **Beijing:** left out; Yahoo doesn't carry it.
## 30 Nov: the forecasts explain themselves

The owner asked what the futures mean, for the real methodology and for a justification of every
choice so far and next. `docs/plans/phase-0.14.md` answers with the evidence in the repo, and
every futures chart now lists its own numbers.

The new point it makes plainly is that the simulation's error is the small part. The large part
is how many separate periods ten years hold:
- 117 months, so a monthly chance is good to about ±9 in 100;
- 9 years, so a yearly chance is good to about ±33;
- one five-year stretch.

## 30 Nov: warnings, and what they turned out to say

The owner asked for warnings because the Indian market is unforgiving: manipulation, smoke
before fire. They chose "flag now, call later".
- **Detectors:** six, from NSE's own files. Delivery comes from the full daily file, two years
  backfilled at the usual polite pace.
- **Study:** what followed each firing, judged on a year the detectors weren't tuned on.

The result: every sign really did come before big moves, about twice as often as an ordinary day.
But the direction was a coin flip, so the app says "expect turbulence", never "sell".

Two things caught on the way:
- A liquid PSU on a heavy day was labelled "manipulation risk" for low delivery. In a liquid
  share that is a day-trading frenzy, so it is now that label only in thin shares.
- Days without a delivery figure were stored as NaN. JSON writes NaN as null and can't read it
  back, so on the next restart the whole two-year store failed to load, silently, and was
  refetched over the top.
  - **Caught:** in the local real run, before it shipped.
  - **Now:** a missing figure is stored as empty, an unreadable store is logged and kept aside,
    and the boards for other exchanges skip a day rather than save NaN.

## 30 Nov (early): the page stops jumping, and the web app gets addresses

The owner found that changing the futures period made the whole page jump and snap back.
- **Cause:** while a period loaded, the futures view drew only its tab row. The 340 px chart, the
  legend and the "How this forecast is made" panel vanished, so the page got shorter and its
  scroll position was pulled up. A fresh price after the cached copy did the same, because it
  cleared the fans. Explore and Compare blanked their lists the same way.
- **Fix:** the last content stays on screen, dimmed, until the new one arrives, and status lines
  have fixed heights. A UI test reproduces the owner's jump against the old code and passes on
  the new.
- **Addresses:** the web app had none, so a reload always opened Today and Back left the app.
  Each screen now has one (`#/plan`, `#/instrument/RELIANCE.NS`), checked in Chromium and WebKit.

## 30 Nov (before the open): news as it breaks

The owner asked for news as it breaks ("even a second counts") with Gemini reading all of it.
- **Before:** the desk had 9 sources. Feeds were read again only after 10 minutes, the server
  recorded every 30 minutes, and the app fetched the desk once and never again.
- **Crowding:** 143 of the desk's 150 stories were Google News, because its overnight US stories
  were the newest.
- **Now:**
  - 18 sources: six new publisher feeds, plus NSE's own announcements, board meetings and
    corporate actions;
  - every source gets its turn before the 150-story cut;
  - every minute in NSE hours: the server reads the feeds, Gemini reads the new headlines, and
    the app refreshes the desk and the markets home;
  - each story shows how long ago it was published.
- **Company news:** a company's NSE filings appear in its own news list.
- **Kept on screen:** a failed refresh keeps what was showing.

## 30 Nov: event studies use a real market model (#64)

`abnormal_return` was the stock's move minus the index's, with a missing index counted as 0, so
the whole move counted as abnormal. Now the market model fits α and β on the year before the
event, gives CARs with t-statistics that include the estimation error, and treats a missing
market return as an error. It matches statsmodels to 1e-9.

## 30 Nov: percentages, formulas and the research behind them

The owner asked what "61 in 100" means, where the formulas and references are, and which recent
research we follow.
- **Wording:** every chance is now a percentage with what it counts. A test in the domain and one
  in the app reject "in 100"-style wording in any user-facing string.
- **Formulas:** How it works has a "The maths, with sources" section, and METHODOLOGY has them in
  LaTeX.
- **Research:** `docs/RESEARCH.md` reviews the post-2021 literature, read at abstract level
  unless marked. Topics:
  - regimes (jump models);
  - trend (weak asset by asset);
  - factors (they replicate);
  - complexity (questioned);
  - foundation models (negative R² on returns);
  - conformal bands;
  - filtered historical simulation;
  - LLM news reading (the distraction bias);
  - Indian surveillance and manipulation studies;
  - how to say chances.

  It also records what the app adopts or rejects from each. `docs/REFERENCES.md` numbers every
  source.

## 30 Nov: futures that see today's market

The owner: the Monte Carlo "always predicts the default baseline", ignoring a bull or bear
market, and always "selects the middlemost path".
- **Before:** the futures replayed ten years of days as they were, with ten-year growth, so today's
  volatility and trend changed nothing.
- **Volatility:** the fan can now follow today's volatility (filtered historical simulation).
  It is used at a period only where the instrument's own walk-forward showed its range held
  closer to 90%: on the S&P 500 at 1 day, 90.6% against 94.7%.
- **Regime:** every chart now names the regime, found by a statistical jump model with each
  day's label from that day's data only, and gives what past days in that regime did. The
  regime sets the growth only where knowing it beat ignoring it on periods it hadn't seen. On
  the five-year NIFTY, S&P 500 and Apple data it never did, as the research expects.
- **Words:**
  - the chart now leads with the chance of ending above today's price and where 90% of
    futures end;
  - it gives the most likely area (where endings bunch up), which the median path is not;
  - the three paths are "a good future", "the median future" and "a bad future", with "no
    single path is likely".

## 30 Nov: Yahoo checked against NSE, and NSE as the fallback (#45)

Yahoo was the only source of an NSE listing's closes. `/bars` now checks its last 20 closes
against NSE's own daily files, which were already in memory for Explore, and names any that
differ. When Yahoo fails, it serves up to 3 months from those files. Reachability from Railway
has been shown every day since 0.12: production's exchange store is filled from nsearchives.

## 30 Nov: the planner's track record (#163)

The planner was replayed at 92 past month-ends since March 2019 without looking ahead, with
the same choices, costs and futures as live.
- **The limit holds:** losses beyond the limit came 0–2% of the time.
- **Tight limits:** at a 2% limit it rightly keeps everything in cash.
- **With room for risk:** it does about as well as a third each in cash, NIFTY and gold, not
  better (a year at a 15% limit: +14.1% against +14.6%).

The Plan screen now quotes its own row of that table.

## 30 Nov: choices by period and amount (#175)

The planner offered the momentum stocks for any period. It now offers single stocks only from about six months, since no tested method picks them over days or weeks, and holds as many as the amount carries within 0.5% in selling charges. The Plan screen says why.

## 30 Nov: the risk of what you hold (#91)

Your mix has a "Your own holdings" box. Paste symbols and quantities to get the portfolio's
swing, its worst 5% of days, its worst fall, how much of it is one common factor, and each
holding's share of the risk next to its share of the money. Nothing is stored.

It matches numpy and scikit-learn to 1e-9. The app's client can now POST, so holdings never go
into a URL or the disk cache.

## 30 Nov (session): prices that move

The owner, during the session: prices were stuck, and the predictions didn't follow.
- **Cause:** `/quote` answered from Yahoo's 5-day chart, cached for a minute. The app asked
  every 10 seconds, and the futures stayed at the price they were loaded with.
- **Server:** keeps every symbol being watched on Yahoo's live stream and lays the latest tick
  over the cached chart. Checked live: Reliance's last trade was 2–3 seconds old within 4 seconds
  of the first request.
- **App:**
  - asks every 2 seconds;
  - the Markets home's price cards refresh every 5 seconds;
  - the futures (the fan, the chance of ending higher, the most likely area) start again from
    the live price once it has moved 0.1%, at most every 15 seconds;
  - today's close range follows every quote.

The ₹ profit-or-loss ranges are built from past stretches of each period, so they scale with
the amount, not the price, and don't change intraday.

## 30 Nov (session): short ranges, live charts and chart styles

The owner: no 1-day, 3-day, 1-week or 1-month chart; the charts didn't move during the
session; only candles were offered.
- **Ranges:** the Instrument price chart has 1D (1-minute bars), 3D and 1W (5-minute bars), 1M
  (30-minute bars), and 3M, 1Y, 5Y and 10Y (daily).
- **Live:** every live quote moves the last bar; on the daily ranges, today's session is a bar of
  its own. Intraday bars are fetched again every minute.
- **Styles:** candles, line, area, bars and Heikin-Ashi, remembered in Settings. Heikin-Ashi is
  labelled as smoothed prices, not trades. "Bars" are thin candles, not true OHLC ticks.

## 30 Nov (session): Explore goes live

The owner: Explore's prices didn't move, nothing refreshed, and there were no 1-day, 3-day,
1-week or 1-month figures.
- **Before:** Explore was the end-of-day screen, about 1,100 rows rendered at once and loaded
  once.
- **Pages and sorting:** it now shows 50 rows a page and sorts by Today, 3 days, 1 week, 1 month,
  1 year or swings.
- **Live prices:** the page's live prices and today's change (green or red) come every 2 s from
  the new `/api/v1/live`, which keeps those symbols on Yahoo's stream.
- **Refresh:** the list itself is fetched again every 5 minutes, quietly.
- **Checked live:** ten NSE stocks all had ticks 2–3 s old within 4 s of the first request.

## 30 Nov (session): Compare adds again

The owner: "The compare feature is broken."
- **What broke:** in the browser one Enter reached the add box twice. The first cleared the box
  and started the lookup; the second found it empty, cancelled that lookup and replaced the whole
  comparison with "Type a name or symbol." So adding by name never worked, and the chart vanished.
- **Also:** a failed reload (a bad symbol, a range Yahoo refused) wiped the comparison on screen.
- **Fix:** an empty Enter does nothing; the lookup runs in its own task; "Looking up …", a
  duplicate, or a failed lookup shows in the status line; a failed reload keeps the last
  comparison and says why.
- **Test:** `a_doubled_enter_still_adds_and_never_wipes_the_comparison` emits Enter twice and
  checks the symbol is added and the comparison stays.

## 30 Nov (evening): Moneycontrol back; Gemini paced by its keys

- **Moneycontrol:** its own feed blocks automated readers, so its stories now come through a
  Google News search, "Google News: Moneycontrol". Each Google topic gets its own turn in the
  desk's mix.
- **Gemini's pace** follows the number of keys in `GM_LLM_API_KEY`: 240 background batches a
  day per key, so 3 minutes apart with two keys and 2 minutes with the owner's third.

## 3 Dec (session): prices that keep moving; the Mac app in one command

- **Why prices froze.** The Instrument screen stopped asking for prices for good once a quote
  said the market was closed, so anything opened before 09:15 IST, or left open overnight, never
  moved again until another symbol was chosen; the chart and the futures froze with it. It now
  asks every 30 s while closed and every 2 s while open. Today loaded once and never refreshed:
  its rows now take live prices every 2 s (`/live`, as Explore does) and the list reloads every
  5 minutes, keeping the old rows on screen meanwhile. Production's Yahoo stream itself was
  healthy (two resets in three days, each retried in 1–2 s).
- **`make app`** runs the Mac app against production (token from `GM_ACCESS_TOKEN` or Railway,
  never printed; a plain message if neither is there); `make app-local` against a local API;
  `make app-bundle` builds it once. The README now opens with it.
- **Gemini:** a third key, from a third Google project (each project has its own daily quota).

## 3 Dec (session): is it really working?

- **Production checked against this computer.** `audit_live` takes production's own 10-year bars
  for RELIANCE.NS, ^NSEI, gold (GC=F), USD/INR and BTC-USD, reruns the analysis here with the
  same seed and compares every number production served: 12,616 numbers per instrument, none
  differ, and the same request twice gives the same answer.
- **The analysis was a session behind.** Yahoo sends the latest day's open, high and low with
  its close left empty until it settles the bar, so the parser skipped the day: on 2 Dec every
  history ended on 1 Dec while the quote showed 2 Dec's price. The last day now takes the quote's
  last price of that same day (never another day's).
- **The brief kept "the model was unavailable".** One Gemini timeout right after a restart left
  the template's brief in place until the market's facts changed, often hours. A brief the
  template wrote because the model failed is now rewritten at the next refresh.
- **Settings → "Is it working?"** shows when each source last delivered (live stream, Today
  analysis, brief, NSE files, news recorder, Gemini key in use), from `/api/v1/health/detail`,
  and how to start the Mac app.
- **3 Dec (session): the 5-Star Setup in numbers (#229).** The partner's book turned into rules
  (`analysis/setup.rs`) and tested on every NSE listing since 2016 (`bin/five_star.rs`). Of 2,888
  breakouts, 131 pass the checklist. Under the market filter, fixed targets beat the no-edge win
  rate, but random stocks bought on the same days do as well (best deflated Sharpe 20%). So the
  app shows the setup's checklist and its record, never a Buy call from it. Along the way:
  - NSE's Smallcap 100 had three names in the index files;
  - "tight" as first written (0.6 of the base's range) held for 10 breakouts in ten years, so it
    is now set by frequency, not returns.
- **3 Dec (session): the setup on screen, and the rules (#230–#232).**
  - Instrument has a "5-Star Setup, checked" card (`/api/v1/setup`): each checklist item with its
    number, the size the stop allows, the no-edge odds, the record, the chance of a 10% fall and
    the Kelly ceiling. It always says "No call".
  - Explore's "5-Star watch" lists today's matches from the NSE store.
  - `docs/CHART-TO-QUANT.md` takes each idea from chart words to maths, with its sources (R31–R44,
    DOIs checked) and the NSE result.
  - AGENTS.md gained principles 7–10: Rust only, words people can read, chart to quant, and
    verify for real.
  - Production's smoke test caught a missing adjusted close on the latest day (fixed in #235).
- **3 Dec (session): weekend sessions.** A store bug showed PRIVISCL's base high as 3,882.04
  where NSE's file says 3,785.30. Diwali's Muhurat session (Sunday 8 Nov) had been skipped, so the
  next day's previous close read as a split. The store and the study now fetch weekends too. Only a
  404 means no session: NSE answers 403 when a client fetches too fast, and an early version that
  took a weekend 403 as "no session" lost real sessions (2020-02-01, 2023-11-12, 2025-02-01). Rerun with all 12 weekend sessions, the 5-Star study
  finds 141 passing breakouts. The filtered 1:3 row makes +0.34R against random entries' +0.20R,
  and the best deflated Sharpe is 16%: still within chance, so still no call.
- **3 Dec (evening): plans you can act on, and a chart that follows the market (#254, #255).**
  - The owner found that Plan gave nothing to act on. Held to the end, every market choice broke
    an ordinary loss limit, so it always said "park it". It also took delisted picks (ZOMATO,
    TATAMOTORS) at old prices, and listed no orders.
  - Choices are now fitted with the widest stop-loss that keeps the worst 5% within the limit, and
    the pick ends in orders. ₹1 lakh for a month with a ₹5,000 limit now gives the NIFTY ETF with
    a 3.2% stop.
  - The price chart ignored live trades for up to a minute after opening an instrument, and kept
    the old instrument's 1-minute bars when another was opened on 1D. Both are fixed, and a US
    session past IST midnight is one bar again.
- **3 Dec (night): forex, gold, metals and energy begin (0.18, #257).**
  - The owner asked for forex, gold and metals. The app opened them but treated them as Indian
    shares: share costs, a "live" label on 10-minute-old CME prices, split adjustment of futures
    rolls, and company cards on GOLDBEES.
  - Each instrument now has a class, costs through its Indian route (from a broker's published
    schedule), and a line saying how a resident can hold it, following RBI's rules for forex.
  - WTI crude no longer fails to analyse on its −$37.63 day.
- **3 Dec (night): results in rupees (#258).** Gold futures' "₹10,000 → profit or loss" used
  to be a dollar return written in rupees. It now includes the dollar's move against the rupee,
  as do goals and pasted holdings.
- **4 Dec: currencies, metals and energy in Explore (#259).**
  - Explore has two curated markets. Currency pairs have no volume, so the share screen called
    every one "Avoid"; these are judged on history and swings, and each says how a resident can
    hold it.
  - Today, the home cards and Plan gain silver, the other rupee pairs, and gold, copper and Brent.
  - Found on the way: three-letter futures codes (ALI, MGC) were read as dollar pairs.
- **4 Dec: markets as a physical system begins (0.19, #263).**
  - The owner asked for seven physics topics, measured in the app and explained.
  - The first two, Brownian motion and diffusion, ship with an NSE-wide study. None of 1,185
    liquid shares is a random walk: big days bunch together and are far bigger than a bell
    curve. Yet their moves diffuse like one (H 0.50), while their size remembers (H 0.66).
- **4 Dec: fat tails (#264).** NSE obeys the inverse cubic law: a fall twice as big is about
  eight times rarer (median ζ 2.9 across 1,185 shares; pooled 3.19). Extreme value theory
  measures it well but its 1-in-100-day limit held no better than the past's own record (55%
  against 59% of shares passing), so it is shown, not used for limits. The `powerlaw` package's
  own x_min search was found to stall, so the independent check uses a fixed x_min.
- **4 Dec: random matrices (#265).** Of the 200 most traded NSE shares' correlation patterns,
  only 9 stand out from a random matrix's. Clipping the rest nearly halved a lowest-risk mix's
  realised risk (11% a year against 20% raw; Ledoit-Wolf 12%). A first run said 0%: shares stuck
  at their price limit looked riskless, so still shares are now left out.
- **4 Dec: mechanics (#266).** Orders now say how far they move their own price (the square-root
  law of impact): about 0.08% for ₹1 lakh of a typical liquid NSE share, 0.77% for ₹1 crore.
- **4 Dec: statistical mechanics (#267).** Each instrument shows the order and the shape of its
  moves as entropies. NSE's market "temperature" averages 2.44% a day, with 65% of shares moving
  with the market, but it doesn't help forecast the next month, so it isn't used.
- **4 Dec: aftershocks and the synthesis (#268).** After big falls NSE's moves stay larger for
  weeks, but Omori's power law and GARCH's fading fit equally well out of sample, so GARCH stays.
  This finishes 0.19: physics explains the shape of NSE's risk, not its direction.
- **4 Dec: the lean (#275).** The owner wants the app to say when to buy and when not to. Every
  instrument gets Buy now, Wait or Avoid with its record. On NSE the lean is small but steady
  (53% against 51% for any day), so it is shown as a lean, never as a proven call. Principle 1
  amended.

## 5–10 Dec: from leans to honest numbers (0.21–0.28)
Each phase has its plan in `docs/plans/` (why, what shipped, what was left and why). In short:
- **0.21–0.23 (5–6 Dec):** news moved the lean both ways; a bug hunt; the owner's 15 points.
- **0.24–0.25 (7 Dec):** day trades (only the market-wide gap-down held up), Sell now, chart tools;
  penny shares, where picking the next 10× failed out of sample.
- **0.26 (8 Dec):** a logic review: news now only holds a lean back, the 5-Star vote left the
  lean, Sell now became two tested rules; company facts, Buy today with reasons, today's close
  odds, charts vs maths.
- **0.27 (9–10 Dec):** instant search, the most likely result, **about 1,100 unadjusted splits and
  bonuses fixed** (every study rerun: the lean and momentum got stronger), the 3-year comparison
  with the index fund (it did better than a typical share), the business against its industry,
  and every market by what it is (the trend has no edge in FX, metals, energy or crypto).
- **0.28 (10 Dec):** a review of the whole project: Yahoo is a single point of failure, the
  proof rule had loosened four times, and about 6,000 lines of retired code still shipped.
  Housekeeping first: payments, Postgres, the old decision engine, the fixture routes and the
  SSE stream were removed; the proof rule was frozen (AGENTS.md principle 1).

## 11–16 Dec: day trading answered, and the advice made honest (0.29–0.33)
Plans: `docs/plans/phase-0.29.md`, `phase-0.30-0.32.md`, `phase-0.33.md`. In short:
- **0.29–0.30 (11–12 Dec):** the US as a primary market, with NYSE and NASDAQ boards; penny
  shares with potential; the traders' multi-timeframe structure method, written down and tested
  (none of 72 variants passed).
- **0.31 (12–13 Dec):** the owner asked about 1-minute to 5-hour trading. We built a Day trading
  screen, tested seven classic indicator rules on every bar size (none passed), and, with the
  owner's read-only Upstox token, five years of NSE minutes. The one near miss was the 09:15
  auction price: a minute later it lost.
- **0.32 (14 Dec):** the owner set a goal of +10% a day.
  - Simulated exactly as stated: the rules that reach +10% most often lose the most, and the
    account halves within a year. The large studies of day traders agree; the app will not aim
    for a daily target.
  - A live check in NSE hours found the Brief's headings shifted, Buy now quoting a share's own
    record that argued against it (that record doesn't predict), leans on US shares (no edge
    there), and news holding back 107 leans for no gain.
  - Fixed: news is context only, leans are on Indian listings only, and each lean quotes the
    pooled NSE test. The lean now has a live record.
- **0.33 (16 Dec):**
  - the Brief's figures must belong to what they describe;
  - the holder rule got a 30-point no-trade band, chosen by a rule written before the test
    (more protection, 1 trade a year instead of 21);
  - the S&P 500 reversal hint was retested on point-in-time members;
  - the last five screens were walked.

## 17 Dec: rules judged live, a lead without typed numbers, and the owner's penny rule tested (0.34)
Plan: `docs/plans/phase-0.34.md`.
- **Live intraday rules** are judged on their own record, by sessions, not trades: trades on one
  day move together. A rule is hidden after 10 sessions with t ≤ −2. Judged that way, the US
  rules' losses were still within chance after 4 sessions.
- **The Brief's lead:** the model writes tokens such as `{M1}`, and the app fills in the figures.
  Rejected leads are kept with their reasons.
- **The holder band** is retested only on days after its choice; it decides 20% or 30% around
  June 2027.
- **The owner's "stagnant penny share" rule** was written down (§25), tested and not applied. On
  NSE such shares did better; in the US they lost half more often. The owner decides on a
  US-only version.
- **CI:**
  - #366 merged with its macOS check cancelled: only `quality` is required, and the merge script
    stopped only on failures. It passed afterwards on `main`.
  - The merge script now needs every check to pass.
  - CI now runs only the checks a pull request can affect.

## 17–18 Dec: the Explore sort, CI by path, and a Brief lead that lasts (0.35–0.36)
- **The owner saw "Buy now first" over rows that said Wait.**
  - The server's order was right. The click changed the label at once, but the rows only when
    the server answered (1–2 s), and a failed answer left them unsorted.
  - Now the rows sort on screen at once (#371).
- **CI runs only what a pull request touches** (#370).
  - The macOS job was cancelled three times for lack of GitHub runners.
  - The merge script now needs every check to pass, and updates a PR that fell behind.
- **On 18 Dec production was checked end to end.** Every service was on time, every screen's
  data answered in under 2 s, and the audit matched.
- **The Brief:** a lead that passed is now refilled with each refresh's moves instead of going
  stale.
- **Stale `blocked` labels** on #82, #84, #92, #93 and #176 were cleared; their blockers had
  closed.

## 21 Dec: the plan changes course (0.37–0.41)
Plan: `docs/plans/phase-0.37.md`.
- **The owner moved the focus** to intraday and swing, with the browser as the product, and asked
  for:
  - the clutter and long-term content removed;
  - an intraday buy-with-stop planner, plus a tracker;
  - Safe, Medium and Aggressive levels in numbers;
  - a self-learning model that is validated before it's built;
  - every formula from first principles;
  - recent research;
  - failures learned from.
- **Checked before planning:**
  - Upstox's data API serves Indian markets and 10 global index levels, not US shares;
  - the inventory found duplicated maths, and formulas that no independent library checks;
  - recent replications of the best-known intraday strategy disagree.
- **Done the same day:**
  - `docs/FAILURES.md`, with a guard for each failure;
  - releases v0.30.0–v0.35.0;
  - milestones cleaned;
  - issues #374–#385 opened.


## 21–22 Dec 2026: refocused on intraday and swing (0.37–0.39, plan docs/plans/phase-0.37.md)

- **The owner decided (21 Dec):**
  - the focus moves from long-term holding to intraday (1 minute to 1 hour) and swing (days to a
    month);
  - the browser is the product;
  - long-term content and clutter go;
  - stops and risk come in numbers at Safe, Medium and Aggressive;
  - anything self-learning is validated before it is built.
- **0.37:**
  - every past failure is written down with a guard a test checks;
  - one implementation of each statistic, checked against independent libraries;
  - a formula book from first principles;
  - the Brief's lead keeps the markets it names.
- **0.38:**
  - one replay engine with leaks impossible by construction;
  - an evaluation kit, and a tries ledger whose bar rises with every idea (698 tries through
    §25, so |t| ≥ 3.98 now);
  - CHART-TO-QUANT §26, written before it ran.
- **What §26 found:**
  - the textbook reflection formula over-states how often a stop is hit;
  - a multiple calibrated on 2022–23 held in 2024, 2025 and 2026;
  - none of momentum, time of day, reversal, an online learner or the noise-area breakout earns
    its 0.126% cost on NSE's 100 most traded shares;
  - no alternative beat today's swing stop.
- **0.39:**
  - Your mix, Compare, Holdings, Markets, the seven world boards, the fund lists and the 3-year
    answers are deleted, not hidden;
  - My trades tracks trades against the stop, the square-off and the level's day limit.
- **Waiting on the owner:** the intraday planner (plan Phase F) comes back with §26's results
  before it is built.
