# What failed, why, and what now stops it happening again

The owner, 21 Dec 2026: "We learn from our mistakes and we improve."
- Every failure that reached a pull request, production or the owner gets an entry:
  - what happened;
  - the root cause: why, not what;
  - how it was found;
  - the fix;
  - **the guard:** the test, check or rule that now catches it.
- A guard is named in backticks: a test function, a script, or a file that must exist. The test
  `every_failure_names_a_guard_that_exists` (`crates/gm-api/src/failures_register.rs`) fails if a
  named guard is missing.
- Trading ideas that failed their tests are not listed here. They are in
  [CHART-TO-QUANT.md](CHART-TO-QUANT.md) (§1–§25, each with its result), and later studies must
  check that list first.

Add an entry in the same PR as the fix.

---

## 1. Checks that passed when they shouldn't have

### 1a. A PR merged with a check cancelled (17 Dec 2026, #366)
- **What happened:** #366 merged with the macOS `desktop` check CANCELLED.
- **Root cause:**
  - Branch protection requires only `quality`.
  - The merge script stopped only on FAILURE, so CANCELLED and missing checks passed.
- **Found by:** the owner ("PRs are getting merged without a CI pass").
- **Fix:** the merge script now needs every check to be SUCCESS, SKIPPED or NEUTRAL. A
  runner-capacity cancellation is rerun up to twice. It lives in the repo, not in a scratch
  folder, where it was once lost.
- **Guard:** `scripts/merge_chain.sh`, whose self-test runs in the gate (`merge_chain.sh --self-test`).

### 1b. The merge script stopped on checks that had passed (21 Dec 2026, #368)
- **What happened:** the script stopped #368 although every check had passed.
- **Root cause:** check names were split on spaces ("The app's NSE records, re-run on fresh
  files"), so the words read as failed checks.
- **Found by:** the script stopping #368 while all its checks showed green.
- **Fix:** read the conclusions with jq, one per check.
- **Guard:** `scripts/merge_chain.sh` self-test case "a check name with spaces".

### 1c. A PR fell behind main just before merging (18 Dec 2026, #369)
- **What happened:** #369 fell behind `main` just before its merge.
- **Root cause:** strict protection needs each PR up to date, and the script looked only before
  the checks ran.
- **Found by:** GitHub's "Update your branch" on the PR.
- **Fix:** check again for "behind" just before merging; update and wait.
- **Guard:** `scripts/merge_chain.sh` (the recheck just before merging).

### 1d. The local gate passed, the Docker build didn't (22 Dec 2026, #393)
- **What happened:** the tries ledger (`docs/tries.json`) is compiled into the server. CI's Docker
  build failed with "couldn't read docs/tries.json" after the full local gate had passed.
- **Root cause:** the Dockerfile copies `crates/` and one named doc; the local gate doesn't build
  the image.
- **Found by:** CI's `quality` job, before merging; the strict merge stopped.
- **Fix:** the Dockerfile copies `docs/tries.json`.
- **Guard:** `every_doc_the_server_embeds_is_copied_into_the_docker_build`.

### 1e. The production smoke still expected the removed 3-year answer (22 Dec 2026, #395)
- **What happened:** after #395 deployed, `scripts/smoke_api.sh` against production failed: it
  still expected 3 plain answers, but #395 had removed the 3-year answer, leaving 2.
- **Root cause:** the smoke's market-data checks run only against a live server (production, or
  by hand), never in the gate or in a PR's CI, so a change to a response passes every pre-merge
  check while the smoke goes stale.
- **Found by:** the production smoke run after the deploy (AGENTS.md step 6).
- **Fix:** the smoke expects 2 answers; rerun against production, it passes.
- **Guard:** `AGENTS.md` (workflow step 3: a changed route or response field updates
  `scripts/smoke_api.sh` in the same change).

### 1f. The brief kept an empty 3-year section (22 Dec 2026, #382)
- **What happened:** the production smoke failed: the brief's "Invest in (3+ years)" section had
  no lines.
- **Root cause:** #395 removed the 3-year answers that section was built from, but left the
  section, so it went quiet instead of failing a test.
- **Found by:** the production smoke during the live check on 22 Dec.
- **Fix:** the section, its facts (`invest_in`, `index_instead_count`) and the smoke's title are
  gone.
- **Guard:** `the_brief_says_what_to_sell_buy_and_watch_with_todays_news_first` (the exact
  titles, and no section without a line).

## 2. The screen looked right but wasn't

### 2a. Explore's sort changed the label, not the rows (17 Dec 2026, #371)
- **What happened:** "Buy now first" showed over rows that said Wait.
- **Root cause:** the label changed on the click, but the rows waited for the server (1–2 s).
- **Found by:** the owner.
- **Fix:** every sort orders the visible rows at once.
- **Guard:** `a_sort_click_reorders_the_rows_at_once`.

### 2b. The momentum words contradicted the year column (16 Dec 2026, #365)
- **What happened:** the momentum light's words contradicted the Past year column.
- **Root cause:** it measures a year ago to a month ago, but the words said "the past year".
- **Found by:** the owner, reading a sorted list.
- **Fix:** say what it measures.
- **Guard:** `momentum_says_what_it_measures`.

### 2c. The company card said ₹ for dollar figures (18 Dec 2026, #372)
- **What happened:** Infosys's and US companies' figures showed in ₹.
- **Root cause:** three rows and the lead hard-coded ₹.
- **Found by:** checking Infosys against its annual report.
- **Fix:** the company's own currency, named when it isn't rupees.
- **Guard:** `the_company_card_reads_in_crores_and_plain_words`.

### 2d. A browser check passed on the old app (17 Dec 2026)
- **What happened:** after a rebuild, a browser check ran the *old* app.
- **Root cause:** a same-address hash navigation doesn't reload the page.
- **Found by:** a "Reverse" button missing from the new build's screenshot.
- **Fix:** reload with the cache bypassed, and confirm the served build contains a new string.
- **Guard:** `docs/TESTING.md` ("Checking the browser app by hand").

### 2e. "A bad day costs about −3%" (22 Dec 2026, #387)
- **What happened:** after #387 the screen quoted recent listings' "bad day" as −3% (PRISMOYO)
  or 2% at 423% swings a year (ATOMBERG).
- **Root cause:** the new empirical 5th percentile was taken from a few days of history. A share
  mostly up since listing has a *positive* 5th-percentile day. The tests used long histories
  only.
- **Found by:** reading the live screen right after the deploy.
- **Fix:** quote a bad day only from 100 or more returns, and only when it's a loss; otherwise
  say there are too few days.
- **Guard:** `illiquid_new_or_wild_listings_are_avoided_with_their_reason` (now with a recent-listing case).

### 2f. "Loading…" for ever, and day trades nobody could open (24 Dec 2026, 0.44)
- **What happened:**
  - Live, Day trading and Experimental (three cards) said "Loading…" indefinitely whenever a
    request failed.
  - Day trading listed every rule's trades as plain sentences: no click, no chart, no stop
    drawn. The owner: "it does not take us to stocks… the charts are not live."
- **Root cause:**
  - the screens dropped the error (`api::…().await.ok()`), so a failure looked like a request
    that never finished;
  - the trades were written as text when the live chart with its lines already existed on
    Live.
- **Found by:** the owner using the app; the screen audit of 23 Dec.
- **Fix:**
  - Live keeps the error: the last board stays, dimmed, under a fixed-height "Couldn't refresh:
    …; trying again" line;
  - the rules' paper trades are on Live, clickable, drawn on the live chart, and Day trading
    points there.
  - Day trading and Experimental still drop their errors; they move with the 0.44 fold after
    the session.
- **Guard:** `a_failed_refresh_keeps_the_last_board`, `paper_trades_read_as_rows_with_marks_lines_and_rupees`.

## 3. A model's words weren't checked against the facts

### 3a. Gemini put figures against the wrong market (14 Dec 2026, #361 and #367)
- **What happened:** "NIFTY 50 down 0.27%" when 0.27% was the rupee's move.
- **Root cause:** the model typed numbers itself.
- **Found by:** the owner's live check.
- **Fix:** the model writes tokens (`{M1}`) and the app fills them; each figure must sit next to
  the name it belongs to.
- **Guard:** `the_lead_s_figures_come_from_tokens_the_app_fills`.

### 3b. A passed lead dropped after two minutes (18 Dec 2026)
- **What happened:** a lead that had passed dropped after two minutes, and it read "up today up
  0.27%".
- **Root cause:**
  - its market left the facts when that market's headline lean went flat;
  - the model wrote a direction word next to a token that already says "up".
- **Found by:** watching production.
- **Fix (#378):**
  - the markets a standing lead names stay in today's moves; their symbols are stored with the
    lead;
  - a direction word next to a token gives the size only, and a contradicting one rejects the
    lead;
  - the note says when a market has gone.
- **Guard:** `a_lead_remembers_the_symbols_of_the_markets_it_names`,
  `a_direction_word_next_to_a_token_is_not_doubled` and
  `a_passed_lead_is_refilled_by_market_not_position`. For the share of model leads passing, see
  the alarm in `crates/gm-api/src/lib.rs` (the Brief row warns below half).

## 4. Two numbers for the same thing

### 4a. Same names, different constants (18 Dec 2026, #373)
- **What happened:** `MIN_DAYS` (500 here, 1,000 there), `TOP` (30, 100 and 300) and `YEARS` all
  passed the register.
- **Root cause:** the register matched names, not files.
- **Found by:** building the gm-api register.
- **Fix:** a row must name both the constant and its file.
- **Guard:** `every_numeric_constant_is_registered_with_its_file`.

### 4b. Duplicated and inconsistent formulas (21 Dec 2026)
- **What happened:**
  - four EWMA seeds;
  - σ divided by n in places, n−1 in others;
  - a normal 1.645 beside Student-t;
  - 252 against 250 trading days;
  - two ATRs; three RSIs;
  - typed costs.
- **Root cause:** each study and screen wrote its own maths.
- **Found by:** the 0.37 inventory.
- **Fix:** one implementation each (#375).
- **Guard:** `typed_statistics_and_calendar_numbers_live_only_in_constants`: a typed z value, 252
  or 250 outside a named constant fails the build's tests. It was proven by planting a 252, which
  it caught. One EWMA step (`volatility::ewma_step`), one σ (`numeric::variance`), one RSI, costs
  only from `asset.rs`.

## 5. Data that wasn't what it seemed

### 5a. Yahoo's "max" range returned monthly bars (16 Dec 2026)
- **What happened:** a study asked for the longest history and got one bar a month.
- **Root cause:** Yahoo's `range=max` silently switches to monthly bars.
- **Found by:** a study's bar count.
- **Fix:** ask with `period1` and `interval=1d`.
- **Guard:** `crates/gm-api/src/bin/us_reversal.rs` (the fetch).

### 5b. Yahoo answers some symbols under an alias (13 Dec 2026)
- **What happened:** USDINR=X came back as INR=X.
- **Root cause:** Yahoo reports its own name for the symbol, and the app's seed and name used it.
- **Found by:** `audit_live`.
- **Fix:** key everything on the symbol asked for.
- **Guard:** `crates/gm-api/src/bin/audit_live.rs`.

### 5c. Upstox rejects US shares (21 Dec 2026)
- **What happened:** Upstox's data API rejects `US_EQ|AAPL`.
- **Root cause:** the US instrument file exists, but its data API serves Indian markets only.
- **Found by:** a read-only test before planning.
- **Fix:** US intraday uses Upstox's S&P 500 and Nasdaq 100 index minutes, acted on in SPY/QQQ.
- **Guard:** `docs/plans/phase-0.37.md` (§2, data).

### 5d. A float difference between Linux and Mac (17 Dec 2026)
- **What happened:** BTC-USD differed at the 8th digit in `audit_live`.
- **Root cause:** Linux and macOS maths libraries round differently.
- **Found by:** `audit_live`.
- **Fix:** none needed. It is noise, and the tolerance was not loosened.
- **Guard:** `crates/gm-api/src/bin/audit_live.rs` (its tolerance and note).

## 6. Plans built on wrong assumptions

### 6a. Plans built on unchecked assumptions (18–21 Dec 2026)
- **What happened:**
  - #87 was planned as new work, though it had shipped in 0.17;
  - #71 was sized without measuring it;
  - Upstox was assumed to cover US shares;
  - issue bodies still described React and Postgres.
- **Root cause:** planning from issue text instead of the code and live endpoints.
- **Found by:** reading the code while planning.
- **Fix:** "Verify before planning" in AGENTS: grep the code, call the endpoint, read the issue's
  last comment.
- **Guard:** `AGENTS.md` ("Verify before planning").

### 6b. ROADMAP and the issue labels disagreed (18 Dec 2026)
- **What happened:** five issues said `blocked` while ROADMAP said `agent-ready`.
- **Root cause:** their blockers had closed and nobody updated the labels.
- **Found by:** the 18 Dec status check.
- **Fix:** labels cleared.
- **Guard:** `.github/workflows/validate.yml` (the weekly "ROADMAP and the issues agree" step).

## 7. Ideas retried, or luck taken for an edge

### 7a. Many ideas tried; the bar didn't rise (11–16 Dec 2026)
- **What happened:** 72+ intraday variants failed, and the multiple-testing bars were set by hand
  for each study.
- **Root cause:** nothing counted the total number of tries.
- **Found by:** the 0.37 plan.
- **Fix:** a tries ledger that every study appends to and every bar reads (#380).
- **Guard:** `docs/CHART-TO-QUANT.md` (every new entry checks the earlier results first).

## 8. The workstation broke

### 8a. The disk filled (10 Dec 2026)
- **What happened:** "No space left on device".
- **Root cause:** debug builds reached 175 GB.
- **Found by:** a failed build.
- **Fix:** clean the dev profile only.
- **Guard:** `scripts/check.sh` warns when `target/debug` passes 60 GB.

### 8b. Every PR conflicted on STATUS.md (17–18 Dec 2026)
- **What happened:** every PR conflicted on STATUS.md.
- **Root cause:** every PR inserts its row at the same line.
- **Found by:** five conflicts in two days.
- **Fix:** git's union merge keeps both sides for these files.
- **Guard:** `.gitattributes`.

### 8c. A UI test read real cached data (16 Dec 2026)
- **What happened:** a UI test read real data from the disk cache.
- **Root cause:** a click reloads from the on-disk copy.
- **Found by:** a test that passed on one machine only.
- **Fix:** tests put their own data back after each click.
- **Guard:** `pages_of_fifty_sort_by_a_column_and_ask_live_prices_for_the_page`.

### 8d. Edits made in the checkout while its gate was running (22 Dec 2026, #387)
- **What happened:** #376's test edits were made in the same checkout as #375's running
  pre-push gate. The gate compiled them in (`reference.json` is included at build time), so it
  tested more than was being pushed.
- **Root cause:** the gate tests the working tree, not the commit, and the checkout was treated
  as free while the gate ran.
- **Found by:** `git status` before moving on: uncommitted files on #375's branch.
- **Fix:** the edits moved to their own branch. The run was valid this time only because the
  extra tests passed.
- **Guard:** `AGENTS.md` ("While the gate runs, the checkout is the gate's": parallel work goes in
  a `git worktree`).

## 9. Flaky checks

### 9a. GitHub had no macOS runner (17–18 Dec 2026)
- **What happened:** the macOS `desktop` job was cancelled after 15 minutes with no steps (3
  times).
- **Root cause:** GitHub's arm64 capacity.
- **Found by:** the job's annotation.
- **Fix:**
  - the job runs only for app paths (#370);
  - the merge script reruns it;
  - the browser is the product (owner, 21 Dec).
- **Guard:** `scripts/merge_chain.sh` (the rerun of cancelled checks).

### 9b. WebKit's wheel check failed once (18 Dec 2026, #373)
- **What happened:** "a plain wheel did not scroll the page" on a PR with no app changes.
- **Root cause:** one screenshot 800 ms after the wheel, on a slow runner.
- **Found by:** CI.
- **Fix:** wait, then retry the wheel once before failing.
- **Guard:** `tests/browser/smoke.mjs` (the retried wheel).

## 10. A live model goes wrong (runbook)

### 10a. A self-learning model can go rogue while nobody watches (22 Dec 2026, §27)
- **What happened:** nothing yet. The owner asked for a remedy before the self-learner's shadow
  run started on 23 Dec. It failed its test (§27), so it can only be shown in Experimental, but a
  live learner can still break in ways the backtest didn't.
- **Root cause (the ways it can break):**
  - bad input: a stale or gappy minute feed teaches it a move that didn't happen;
  - wind-up: with no new information, P grows as λ⁻ⁿ until one update throws the weights far off;
  - drift: the market changes and its forecasts become worse than knowing nothing.
- **Found by:** the owner's request; the plan for 0.40.
- **Fix: what the app does on its own:**
  - stale (latest minute over 5 minutes old) or gappy (under 90% of the session's minutes) →
    that share is skipped at that mark, with why, in `/api/v1/learner`'s `skipped`;
  - ‖w‖ or trace(P) past 1e6, or anything non-finite → that model resets to its prior and is
    counted (`resets`). The live model is rebuilt from the warm-up and today's minutes at every
    mark, so a reset lasts one mark at most;
  - Page's CUSUM of log loss against the base rate passes h (1.10, fixed from the backtest), or
    after 20 sessions its hit rate's upper bound falls below always guessing → **Paused**. It
    keeps learning and being scored, its predictions are hidden, and the screen says why. It
    resumes 10 sessions after the CUSUM clears.
- **What a person does:**
  - Settings → "Is it working?" has its row: when it last ran, predictions recorded, skipped
    shares, paused or not;
  - to turn it off at once: set `GM_LEARNER_OFF=1` on Railway (it redeploys);
  - its record is `/data/learner.jsonl`, one line per scored prediction; the live scorecard is
    rebuilt from it, so deleting a bad line and reloading corrects it.
- **Guard:** `a_mark_predicts_from_a_good_feed_and_skips_a_stale_or_gappy_one`,
  `the_guard_resets_a_blown_up_model_and_leaves_a_healthy_one` and
  `the_drift_alarm_pauses_a_bad_model_and_resumes_only_after_it_recovers`.

### 10b. The live stream never sends some NSE shares (23 Dec 2026, §28)
- **What happened:** polling `/api/v1/live` every second for the three shares in play, OLAELEC and
  GRSE had no streamed trade for minutes, while their chart quotes were 4 seconds old and
  RELIANCE and NETWEB streamed normally.
- **Root cause:** Yahoo's stream doesn't carry every NSE share. A record that waits only on the
  stream would silently miss its breakout, stop or target.
- **Found by:** the tick poller written to settle §28's breakout-minute question.
- **Fix:** the forward record moves its trades on Yahoo's 1-minute bars (on the bar's path)
  whenever the stream has been quiet for 2 minutes, and reports how many trades and minutes it
  used (`fed`). It feeds only minutes after the last streamed trade's minute, never one twice.
  - Since 0.42, Upstox's live feed streams all 100 shares' trades into the same store
    (`upstox_feed.rs`). On 23 Dec it carried OLAELEC and GRSE, and Yahoo stays the fallback.
- **Guard:** `minutes_take_over_after_the_last_trade_and_never_twice`,
  `an_offered_trade_is_kept_only_when_newer`.

### 10c. The opening multiple mixed two sources, and the 09:20 scan was slow (23 Dec 2026, §28)
- **What happened:** before the first full live session, the 09:20 scan was checked against
  real answers:
  - it took **50 s** fetching the 100 shares one at a time;
  - it divided **Yahoo's** 09:16–09:19 volume by a 14-session average from **Upstox's** minutes;
  - on 23 Dec, Yahoo's opening volume differed from Upstox's by up to **+32%** (INDUSTOWER),
    +12% (TRENT) and −8% (APOLLOHOSP).
- **Root cause:**
  - §28's test used Upstox minutes throughout, but the live scan read Yahoo for today, so a
    share's "opening multiple" could rank it in or out of play on a data difference.
  - Separately, a share already past its level when the board was set filled at its first
    seen price and was timed as if it had broken then.
- **Found by:** `live_flow_board_scan`, run before the session.
- **Fix:**
  - today's minutes come from Upstox's intraday candles (Yahoo when Upstox lacks a share's first
    five minutes), four at a time (5.9 s for both sources);
  - the scan starts at 09:20:30, after Yahoo's 30 s cache;
  - a fill on the first price seen is left untimed, so it is never measured.
- **Guard:** `a_board_row_times_the_fill_and_tells_a_same_minute_stop` (the untimed first-price
  fill), and `live_flow_board_scan` run before a session (it prints both sources' opening
  volumes).

