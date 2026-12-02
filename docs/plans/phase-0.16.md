# Phase 0.16: live prices fixed, plain wording, and "The 5-Star Setup in numbers"

Date: 2026-12-03 · Status: Approved by the owner · Issues: see the ROADMAP rows for 0.16

## Context
The owner's asks, 3 Dec 2026:
1. Add a third Gemini key, from a third Google project, so it adds another 500 requests a day.
2. Live prices still don't update on the website or the desktop app.
3. Turn the partner's call notes and their book's summary into the next phase. The book is
   *The Power of One Setup* (R. Magajikondi). It is chart-based. The owner wants us to test it
   with maths and to explain it to chart traders in terms of probability and stochastic processes.
4. **Wording:** across the app, the chances, probabilities and explanations don't make sense to a normal
   person. Today they are hard-coded and full of jargon. Examples: "±2 points from the simulation itself",
   "Brier skill against a coin", "VaR", "GARCH-t". Some "in 100" phrasings remain, which break the owner's
   0.14 rule. Use Gemini where it helps, and rely less on hard-coded text.
5. **Verify the analysis really runs**, explain how, and check that the Mac app is connected properly.
   Forex and gold come later, so nothing here may assume NSE only.

**Order:** 0 key → 1 live fix → 1b verify and the ops panel → 1c wording → 2 study → 3 setup check →
4 5-Star watch → 5 chart-to-quant documentation → 5b AGENTS.md and CLAUDE.md rules → 6 fundamentals.
Docs are updated in the same PR as each step. Step 5 completes them once the study's numbers exist.
Everything new is written in Rust.

## Part A: what the data already says
- **Live prices: root cause found.**
  - `apps/desktop/src/instrument.rs:183-191` `wants_quote()` stops polling for good once a quote says
    `market_open == false`. Nothing restarts it.
  - So an instrument opened before 09:15 IST, or left open overnight, freezes. Its price, chart and
    futures all stop until another symbol is chosen.
  - `today.rs:39-68` loads once and never refreshes.
  - Production's Yahoo stream is healthy: two resets in three days, each retried in 1–2 s.
- **The book's market filter (NIFTY below its 10 EMA means caution), 5 years of NIFTY:**
  - Below the 10 EMA, daily volatility is **35% higher** (sd 1.01% vs 0.75%). The book says the same
    ("volatility increases").
  - Forward returns are **not** lower (1, 5, 10 and 21 days; p = 0.26–0.86).
  - So the filter works as **volatility sizing**, which the literature supports (Moreira & Muir 2017;
    our own study: NIFTY's worst fall was −23% instead of −38%). It does not work as a
    direction call. Whether breakouts fail more below the EMA is tested in step 3.
- **Already known:**
  - On the NIFTY 50, no timing rule beat random entries after costs (METHODOLOGY:467).
  - NSE momentum, the book's "relative strength", is a lean: +0.67%/month, 63% likely real.
  - Nothing from the book has been tested yet: bases, tightness, inside bars, volume dry-up,
    or the exits.

## The bridge for chart traders: each chart idea as a number we can measure

| Book's idea | What it is in maths | What we show |
|---|---|---|
| Tight right side, smaller candles | Volatility contraction: today's GARCH or 10-day ATR against the base's own level | Volatility percentile; the expected size of the next move, which says how big a move is likely but not which way |
| Relative strength, "buy high" | Cross-sectional momentum (Jegadeesh–Titman 1993) and closeness to the 52-week high (George–Hwang 2004) | Rank among NSE stocks; our tested momentum evidence |
| Low selling volume in the base | Up-day volume divided by down-day volume (accumulation) | The ratio and its percentile |
| Base depth and length (4–8 months, shallow) | Maximum drawdown and duration inside the base | Depth as a %; length in weeks |
| R:R 1:2 / 1:3 | Barrier hitting for Brownian motion: with no edge, P(hit +R before −1) = **1/(1+R)** (25% at 1:3). A drift raises it. | "With no edge, this trade wins 25% of the time. Your setup's record on NSE is X%." |
| Risk 0.25–1% per trade | Kelly bound f* = p − (1−p)/R; Monte Carlo of trade streaks | The Kelly cap against your risk; the chance of a 10% drawdown in the next 50 trades |
| Trail on the 10/20 EMA | An optional stopping rule; its expected holding time and capture ratio | The record of each exit rule on NSE |

The key lesson for the partner: R:R alone creates no edge. The setup has to lift the win rate
above 1/(1+R) after costs. Step 3 measures whether it does.

## Part B: the work, in order

### 0. Third Gemini key: done 3 Dec
Appended to `GM_LLM_API_KEY` on Railway (three keys from three Google projects, each with its own
daily quota); the deploy succeeded and the news reader reports Gemini.

### 1. Fix live prices (branch `0.16-live`)
- **`instrument.rs`:** `wants_quote()` always returns the shown symbol. The loop sleeps 2 s while the
  market is open and `CLOSED_POLL` = 30 s while it is closed (listed in CONSTANTS). `live_chart` and
  `reanchor` keep their `market_open` guards and resume on the next open quote.
- **`today.rs`:**
  - Poll `/api/v1/live` for the visible rows every 2 s (the pattern in `explore.rs:85-110`) and overlay
    price and change.
  - Re-fetch `/today` every 5 minutes. Old rows stay while it loads, so the page never jumps.
- **Tests:**
  - A unit test that `wants_quote` returns `Some` while the market is closed.
  - A GPUI test that a Today row updates from a stubbed `/live` with the layout height unchanged.
- **Docs:** STATUS (the stale "10 s") and HISTORY.

### 1a. Run the Mac app with one command (ships with step 1)
- **`make app`** (Makefile, next to `run-api`) runs the app against production:
  `cd apps/desktop && GM_ACCESS_TOKEN=$${GM_ACCESS_TOKEN:-$$(railway variable list --service gm-api --json | jq -r .GM_ACCESS_TOKEN)} cargo run --release`.
  - It uses `GM_ACCESS_TOKEN` from the environment if set; otherwise it reads it from Railway.
  - If neither is available, it stops with one plain line: "Set GM_ACCESS_TOKEN or run `railway login`."
  - The token is never printed.
- **`make app-local`** runs the API (`run-api`) in the background and the app against it
  (`GM_API_URL=http://127.0.0.1:8000`), stopping the API on exit. No token is needed.
- **`make app-bundle`** (optional) builds a release binary into `target/release/` so later runs start at
  once (`apps/desktop/target/release/<bin>`). A full `.app` bundle with an icon is left until it is
  asked for.
- **Documented in:**
  - README "Quick Start", as the first lines: "Run the Mac app: `make app`".
  - The AGENTS.md Commands table.
  - The app's Guide ("Use it on your Mac"), and the Settings "About" line, which shows the command
    and the API it is connected to.
  - First-run prerequisites, in the README: Rust via rustup, `railway login`, `jq`.

### 1b. Verify that everything really runs, and show it in the app
- **Independent recompute:**
  - Instruments: RELIANCE.NS, ^NSEI, gold `GC=F`, `USDINR=X` and `BTC-USD`.
  - A Rust binary, `crates/gm-api/src/bin/audit_live.rs`, takes production's `/bars` and
    recomputes the headline numbers locally with `gm-domain`.
  - The headline numbers: volatility, GARCH, the 90% range, the chance of a gain, and the rule tests.
  - It compares them with production's `/analyze` and `/today`, and checks that same seed gives the
    same bytes.
  - An independent check against other implementations already exists: `reference.json`, generated
    once from scipy, statsmodels and arch, which the Rust tests compare against.
- **Mac app against production:**
  - Run `GM_DESKTOP_SCREEN=…` screenshots of every screen.
  - Check the token, that the status bar shows connected, that no error toasts appear, and that
    prices move in NSE hours.
- **Ops panel (#9, pulled forward)**, in Settings, with a dot in the status bar. It shows when each of
  these last worked:
  - the API; Yahoo chart, search and stream; NSE files; the news recorder; Gemini (calls used today
    per key, and which key is active);
  - the age of each cache.
  This lets the owner see that the analysis is happening without asking. It adds one API route,
  `/api/v1/health/detail`, behind the gate.
- **Write-up:** a short "How the app works" audit page, published privately, with what was checked
  and any mismatches.

### 1c. Wording people can read, written by Gemini with templates as the fallback
- **Style rule** (in `docs/WRITING.md`, used by both the prompt and the templates). Every number on
  screen answers four questions in plain words:
  - What happened, or what could happen, in rupees or %.
  - Out of what. "In 1,160 of 2,000 possible futures" becomes "58% of 2,000 simulated futures".
  - How sure we are, said as a word plus the range ("fairly sure: 53–63%"). Never "±N points".
  - What to do about it.
  Technical names (VaR, GARCH, Brier, quantile, σ) appear only inside "How this is worked out"
  (`numbers.rs`), never in the main text.
- **Gemini explainer:** generalise `crates/gm-api/src/brief.rs` (`facts` → `PROMPT` → `complete` →
  `numbers_traceable` guard → `template` fallback, cached by `facts_key`) into `explain.rs`.
  - It takes a section's facts as JSON (the instrument answer, futures, risk, the setup check, Today
    rows, Plan) and returns 2–4 plain sentences.
  - It is cached on the volume per symbol per day, and by a hash of the facts.
  - It is paced across the 3 keys (`pace_for`). An invented number makes it fall back to the template.
  - The app shows the Gemini text when it exists, otherwise the template. Both follow the style rule.
- **One-off rewrite of the templates:**
  - Pull every user-facing string out of `apps/desktop/src/*.rs`, `crates/gm-api/src` and
    `gm-domain/src/analysis/plain.rs`.
  - Send them in batches to Gemini, from a small Rust binary (`bin/wording_review.rs`) that reuses
    `llm.rs`, with the style rule, asking: "would a normal person understand
    this? Rewrite it."
  - Review the suggestions, then apply them by hand: fix any maths a rewrite breaks, and remove
    every "in 100".
- **Guard test (`wording::tests`, like `tokens::tests`):**
  - Main-text strings may not contain the banned jargon or "in 100".
  - Each chance string must carry its "out of what".
  - A readability check: sentences under ~25 words.

### 2. Study: a Rust binary, `crates/gm-api/src/bin/five_star.rs` (numbers before any call)
- It is written in Rust, like `replay_plan.rs`. It reuses the domain code that step 3 ships, so the
  study and the app run the same code.
- **Data:** NSE bhavcopy 2016–26 through the existing Rust `gm_integrations::bhavcopy::fetch_full`,
  all equities, so there is no survivorship bias, with OHLCV. Also NIFTY 50 and NIFTY Smallcap 100
  bars through `yahoo.rs`.
- It writes a results JSON and a markdown table into the target directory.
- **The setup, defined mechanically from the book.** The thresholds are fixed before the run and
  written in the script header.
  - **Trend:** close above the 50 EMA and the 200 EMA.
  - **Base:** 80–170 sessions, about 4–8 months; depth ≤ the 25th percentile of the stock's own base
    depths; the close within 5% of the base high.
  - **Right side:** 10-day ATR / base ATR ≤ 0.6. Either an inside bar after a big green mother
    candle (body ≥ 1.5× its average), or ≥ 2 touches of resistance.
  - **Volume:** base up-volume / down-volume > 1.
  - **Entry:** the next open after a close above the base high (or the mother's high).
  - **Stop:** the lower of the mother's low and the base's right-side low, capped at 4% (the book).
- **Exit variants:**
  - (i) the book's: sell half at 1:3 R, move the stop to breakeven at +3–4%, trail the rest on a close
    below the 10 EMA, then on the 20 EMA;
  - (ii) the call notes': book at +10% within 2 days, otherwise trail the 10 MA;
  - (iii) a fixed 1:2 and a fixed 1:3.
- **Filters:** none; NIFTY > 10 EMA; NIFTY and Smallcap both > 10 EMA (the book's rule).
- **Benchmark:** random entries on the same stocks and dates with the same stops and exits,
  after 0.25% delivery cost. This is the method of the old `short_horizons.py`, now in Rust.
- **Reports:**
  - trades per year, hit rate against the 1/(1+R) no-edge line, mean R, the R distribution,
    expectancy after costs, the capture ratio and holding days;
  - both halves of the sample, and the deflated Sharpe over all variants;
  - the breakout failure rate above and below the 10 EMA, which tests the book's claim directly;
  - the answer to the minimum R:R question: the R at which the measured win rate breaks even.
- **Write-up:** results go in METHODOLOGY.md and RESEARCH.md, with references from 2021 on and the
  classics.

### 3. "Setup check" on Instrument (the bridge, live for any stock)
- **`gm-domain`:**
  - `analysis/setup.rs` computes the scan above for one bar series and returns each checklist item
    with its measured number (depth %, base weeks, ATR ratio, volume ratio, distance to resistance,
    RS rank, inside bar yes/no).
  - `analysis/sizing.rs` provides:
    - `position(capital, risk_pct, entry, stop, cost)`: whole shares, costs included; it rejects
      stop ≥ entry and caps the notional at capital;
    - `barrier_odds(entry, stop, target, sigma, mu, days)`: the closed form for Brownian motion with
      drift, plus the chance that neither level is hit within `days`;
    - `kelly_cap(p, r)`;
    - `streaks(p, r, risk, n, seed)`: seeded Monte Carlo of drawdowns.
  - Add an `indicators::ema_series` helper beside the existing `ema`.
  - Pure functions, checked against closed forms and simulations: a barrier test against a seeded
    simulation, and `kelly_cap` against hand-worked values.
- **`gm-api`:** a new `GET /api/v1/setup?symbol&capital&stop[&target][&risk_pct]`.
  - It returns the checklist, the market filter (NIFTY and Smallcap against their 10 EMA), the
    suggested risk and the size.
  - It also returns the no-edge odds, the setup's NSE record from step 2 (once it exists), the Kelly
    cap and the streak risk.
  - Default risk follows the **book's written rules**: 0.6% normally, 0.3% after consecutive losses,
    0.25% when the market is below its 10 EMA; the user can change it. Decision: the book is written
    and more conservative than the 2–4% from the call.
  - Docs: API.md and `/openapi.json`. Every threshold goes in CONSTANTS.md as "partner's rule"
    or "calibrated".
- **App:** a "Setup check" card on Instrument.
  - It shows the checklist ticks, each with its number, and the size line. For example: "Buy 142 shares;
    if the stop hits you lose ₹6,000 = 0.6%".
  - It also shows the odds line: "With no edge, 1:3 wins 25%. This setup on NSE: X% (n trades)."
  - Capital and risk % are saved in `settings.rs`. Percentages follow the owner's 0.14 wording rule.
- **Tests:** `gm-domain` unit tests, an API test on `yahoo_stub`, and a GPUI test that the card draws
  without jumping.

### 4. Explore: "5-Star watch"
- A daily scan of NSE stocks through the existing screen pipeline (`analysis/screen.rs`), listing the
  stocks that meet the checklist.
- If step 2 passes, the tab shows the setup's evidence and its rows can carry a Buy call (the 80%
  bar).
- If it fails, the tab is still useful as the partner's radar. It is labelled "matches the checklist;
  tested record: no edge after costs (numbers)" and carries no Buy call (principle 1).

### 5. Documentation pass: "From chart to quant", the owner's required format
- **New `docs/CHART-TO-QUANT.md`**, one entry per idea from the book and the call. Each entry has
  six headings:
  1. **Original idea.** The book's own words, with the page. For example, the 10 EMA filter (p. 60),
     risk 0.25–1% (p. 61), the 1:3 partial exit and the breakeven stop (pp. 63–66), the rules (p. 70).
  2. **What we did.** The code path, the test, the commit or PR, and the binary that measured it.
  3. **The maths.** The formula, and the stochastic or mechanical model behind it:
     - barrier hitting for Brownian motion with drift (optional stopping, the gambler's-ruin form);
     - GARCH volatility clustering;
     - cross-sectional momentum;
     - Kelly growth;
     - the trailing stop as a stopping time;
     - bootstrap and Monte Carlo for streaks.
  4. **Who it comes from.** The mathematicians and economists: Bachelier, Wiener, Itô (the
     calculus); Doob (optional stopping); Feller (ruin); Kelly, Thorp; Engle, Bollerslev (GARCH);
     Jegadeesh & Titman; George & Hwang; Moreira & Muir; Bailey & López de Prado (deflated Sharpe);
     Barone-Adesi (FHS); Lo, Mamaysky & Wang (2000, chart patterns tested by computer).
  5. **References.** Peer-reviewed, with DOIs, added to `docs/REFERENCES.md` with [R#] numbers.
     Each entry is tagged **verified** (we read the paper) or **to obtain**. 2021-onward work comes
     first where it exists, as the owner asked. Gemini's role is limited to proposing candidate papers;
     a reference is listed only after its DOI or source has been checked.
  6. **Result on NSE, and what it means in plain words.** The study's numbers, written to the style
     rule, and how much evidence stands behind them.
- **For the partner:**
  - A shortened version in plain language in the app's Guide (`guide.rs`), section "Your setup in
    numbers".
  - The same page published privately, for the owner to share once step 2's numbers exist.
- **Kept in step:**
  - METHODOLOGY.md (each new statistic), RESEARCH.md (findings) and CONSTANTS.md (every threshold
    with its source: "book p. N" or "calibrated").
  - API.md and openapi, STATUS, ROADMAP, HISTORY, and `docs/plans/phase-0.16.md`.

### 5b. Rules files: AGENTS.md and CLAUDE.md
Add to AGENTS.md (Principles and Workflow); CLAUDE.md keeps pointing at it.
- **Rust only, forever.** All app, API, domain, study and audit code is Rust.
  - The existing `scripts/research/*.py` are kept as a frozen historical record (their results are
    quoted) and are ported to Rust bins when next re-run.
  - **One exception, with its reason:** `scripts/gen_reference.py` stays. A maths check is only
    independent if it comes from a different implementation (scipy, statsmodels, arch). It produces
    test data, never shipped code.
  - Shell scripts for the gate stay.
- **The writing rule:** link to `docs/WRITING.md`. Chances must say what they count, how sure we are,
  and what to do; jargon only under "How this is worked out"; Gemini words them, with templates as
  the fallback.
- **The chart-to-quant rule:** any trading idea from a person or a book gets a `CHART-TO-QUANT.md`
  entry with all six headings before it can drive a call.
- **The verify rule:** after any analysis change, run `audit_live` and check the ops panel.
- **Updates elsewhere:** the repo map gains `bin/five_star.rs`, `bin/audit_live.rs`, `explain.rs`,
  `setup.rs` and `sizing.rs`, and the Commands table gains their run lines. Gemini now has three keys.

### 6. Then the queue as it stands
- #86 → #87 → #176. These add fundamentals ("improving earnings and sales" is in the book's
  checklist) and Piotroski.
- First update #86's out-of-date body: Yahoo, JSON on the volume, no Postgres.
- Then #92 extends the Kelly part.

### Admin
- Commit `docs/plans/phase-0.16.md` (this plan) and the ROADMAP rows first.
- Open issues for steps 1–5 and keep the board in step.
- Follow the AGENTS workflow for each PR: gate, CI, merge, Railway SUCCESS, production smoke.

### Ready for forex and gold (a later phase)
- The setup check and the market filter use each instrument's home benchmark (`markets.rs`). FX, gold
  and crypto use their own 10 EMA.
- Checklist items that need volume are marked "not available" when Yahoo has no volume. They are not
  failed.
- The audit in 1b already covers `GC=F` and `USDINR=X`.

### Not doing, with reasons
- **The IPO Base and "Big B" setups:** the summary has their titles only (images, no text). They can
  be added once the partner sends the rules in words.
- **A trade journal and morning stop-loss reminders:** useful, but they need per-user storage
  (decision: no accounts or database). Revisit with #93.
- **Automatic trading:** principle 6. SEBI's retail-algo framework also requires
  exchange-registered algos through a broker.
- **Subscriptions:** the PolyForm Noncommercial licence, and paid calls need SEBI RA registration.
  These are owner and legal decisions.
- **Scraping the partner's screeners:** wait for their names, then check each one's terms and API.

## Verification
- **Mac app:**
  - From a fresh terminal, `make app` opens the app connected to production, and
    `make app-local` works with no token.
  - With no token and no Railway login, `make app` prints the plain error.
- **Audit:** `cargo run --release -p gm-api --bin audit_live` prints a match or mismatch for each number on the five
  instruments, and the Mac screenshots show every screen with data. The ops panel shows recent
  successes for each source.
- **Wording:**
  - `wording::tests` passes.
  - Spot-read Instrument, Futures, Today and Plan in the web app (screenshots). Each chance says what
    it counts and how sure we are, in plain words.
  - Gemini text appears where the keys allow; with the LLM turned off, the templates read well on
    their own.
- Run `cd apps/desktop && cargo test`, `cargo test -p gm-domain setup sizing`,
  `cargo test -p gm-api setup`, and `scripts/check.sh` ("All checks passed.").
- **Key:** the Railway deployment reaches SUCCESS, the news desk loads in production, and the
  logs show no LLM 401/403 errors.
- **Live (NSE hours, 09:15–15:30 IST):**
  - Open the web app on RELIANCE.NS before 09:15 and leave it open.
  - After the open, the price, chart and futures move within 30 s. Two screenshots about 30 s apart
    show different prices.
  - Today's rows move.
  - The same on the desktop with `--features screenshot`.
- **Setup:** `curl /api/v1/setup?symbol=RELIANCE.NS&capital=1000000&stop=…` with the token. Check
  the size and the 1/(1+R) line by hand.
- **Study:** the script's table, quoted with its date in METHODOLOGY. Run the production smoke
  after each deploy.
