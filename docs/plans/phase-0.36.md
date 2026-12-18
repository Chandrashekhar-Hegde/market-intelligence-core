# Phase 0.36: where the app stands (18 Dec 2026), and the next batch

Approved by the owner on 18 Dec 2026.

## Context
The owner asked: "What's next? Is everything working? What's not working? Is this usable?" 0.34
and the Explore sorting fix (#366–#371) are merged and deployed. This plan answers from
production as it was on 18 Dec, about 19:00 IST (all checks read-only), and proposes the next
batch of work.

## Is everything working? Yes, with the limits below.
- **Every background service reported in on schedule (Settings → "Is it working?"):**
  - live prices, the Today list, the Brief, the news recorder and the Gemini news reader
    (key 2 of 3);
  - penny shares, multi-timeframe structure, intraday signals, the lean's live record, and the
    NYSE and NASDAQ boards.
  - The NSE daily file for 18 Dec wasn't in yet at about 19:00; NSE publishes it in the evening.
- **Every screen's data answers in 0.4–1.9 s:** Brief, Today, Instrument (analysis and lean),
  Explore (NSE, US penny), Day trading, News, Search, Potential, Plan.
- **The figures are verified:**
  - the smoke test passes;
  - `audit_live` matches exactly on 4 of 5 instruments (12,658 numbers each);
  - BTC-USD differs in one number at the 8th digit (the known Linux-vs-Mac floating-point gap).
- **The Brief's lead:** 36 of today's 50 model leads passed the figure checks (most failed
  before 0.34).
- **The Explore sort** is fixed, and production serves the new app.

## Is it usable? Yes, as what it is: an internal tool for deciding and researching.
- **What it can honestly say:**
  - the NSE lean (Buy now beat the average share by 0.84% a month, t 2.9) and the tested Sell
    now rules;
  - ranges and risk for any instrument, with the evidence shown.
- **What it doesn't do, by design and by evidence:**
  - no daily-profit target (§23: it loses);
  - no proven day-trading edge (every intraday rule is within chance or losing);
  - news is context only;
  - no lean outside India.

## What's not working, or not yet
1. **The Brief's lead goes stale.** A lead that passed is dropped once prices move (it is
   rechecked against the new figures), so the template shows again until the model is next
   asked.
2. **The records need more days before they mean anything:**
   - **intraday rules:** 5 US sessions so far, judged at 10 (about 31 Dec); none is hidden yet,
     because t over sessions is −0.2 to −1.4, within chance;
   - **the lean's live record:** first scores about 14 Jan;
   - **the holder band retest:** June 2027.
3. **CI:**
   - **GitHub's macOS runners are short:** the job was cancelled 3 times in 2 days, while
     still queued.
   - **Only `quality` is required on `main`:** making `desktop` required is the owner's call.
4. **Known limits** (STATUS "Doesn't work yet"):
   - Yahoo is unofficial; licensed live ticks need a broker key (#68);
   - BSE and some markets are delayed;
   - one shared token, no accounts;
   - multi-day fans aren't scored separately;
   - no screen-reader support (the app is drawn on a canvas).
5. **Tracking has drifted:** ROADMAP says `agent-ready` where the issues say `blocked` (#92,
   #176, #93, #84, #82). #92 is partly done by the 0.33 band.

## Proposed next batch (0.36), in order
1. **Keep a passed Brief lead up all day** (`crates/gm-api/src/brief.rs`):
   - store the model's token reply alongside the filled lead;
   - on each refresh, refill its tokens from the same markets' current moves (match each token
     to its market label, not its position);
   - drop the lead only when a market it names is no longer in the facts;
   - tests: a refill uses the new figures, and a market that vanishes drops the lead.
2. **Housekeeping:**
   - bring the ROADMAP rows and issue labels into step (close #92 or narrow it to what's left);
   - add a 0.35 row and a HISTORY line for the sorting fix;
   - add CI behaviour (path filtering, macOS capacity) to STATUS limits.
3. **#71: replace chrono** (RUSTSEC-2026-0543, unmaintained). It's security hygiene, and the
   audit runs on every Rust PR.
4. **#87 → #88: company quality and value as a distribution:**
   - ROE, ROIC, owner earnings, leverage, then a Monte Carlo DCF;
   - fundamentals come from Yahoo (already decided);
   - shown as context with its evidence, never as a call (principle 1).

**Waiting on the owner (not part of this batch):**
- make `desktop` a required check;
- a US-only stagnant-penny rule (a new test);
- a broker key for licensed live ticks (#68).

## Verification
- Each item: tests at every layer touched, the full gate, the strict merge chain (every check
  passed), the production smoke test and `audit_live`.
- **Item 1 on production:** over an NSE session, the lead stays model-worded between asks
  (`writer` stays the model's while the figures change) and the day's tally keeps rising.
- **Item 3:** `cargo audit --deny warnings` passes without the chrono advisory.
