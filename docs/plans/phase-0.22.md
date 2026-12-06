# Phase 0.22: a bug hunt, one look, and a live desk

## Why
The owner's review on 6 Dec found several problems:
- Clicking around Explore lands on unexpected pages.
- Charts appear on some screens and not others.
- Explore's sparklines show only for NSE.
- Compare won't take new companies and does no analysis.
- Your mix and Plan are broken, and Plan ignores the news.
- The morning brief is written once and never changes.
- News reaches the app 8–20 minutes after it is published, and its times can go backwards.

## Steps (one PR each)
1. **Routing.**
   - Markets becomes its own screen (`#/markets`), no longer a hidden page inside Instrument.
   - Instrument gets "← Back" to the screen it was opened from.
   - Every screen opens an instrument through the shell.
   - The address never loops: `#/instrument` is the empty screen, and a typed name waits for its symbol.
   - Explore rows are keyed by symbol.
2. **Same charts everywhere.**
   - Every Explore view and market gets sparklines (boards keep the closes they already fetch).
   - The Markets cards get sparklines.
   - Every screen uses one card kit.
3. **Compare.**
   - Search with suggestions.
   - A symbol is added only after it loads, and a bad one is skipped and reported.
   - Per-company cards show the lean, news and a sparkline.
4. **Your mix.**
   - Search for any symbol, with suggestions taken from Buy-now leans.
   - Loading, empty and error are separate states.
   - The mix builds by itself, and each holding shows its lean and news.
5. **Plan.**
   - It runs on open.
   - It offers only Buy-now shares for momentum, marks Avoid picks with their reason, and shows each holding's lean and news.
6. **A live brief.**
   - The brief is rebuilt from the latest desk, leans and prices every few minutes, and stamped with its time.
   - It lists the actions: sell, buy, watch.
   - For each event it says what it changes, with a link.
7. **News without the wait.**
   - Feeds are read on the server around the clock.
   - Readings are cached by story, so Gemini reads each headline once, within its quota.
   - Times are the publisher's, never moved backwards.
   - The desk shows how fresh each source is.
8. **A walk-through of every screen**, with screenshots, and fixes for whatever it finds.

## Result (6 Dec)
All eight steps shipped (#292–#298) and were checked on production:
- **Smoke and audit.** The smoke test passes, and `audit_live` matches on all five instruments.
- **Walk-through.** Every screen was walked in both themes. An Explore row opens its instrument, "← Explore" returns to Explore, and the browser's Back and Forward follow. No page errors.
- **Measured news lag.**
  - Google News 7–8 minutes, CNBC-TV18 about 8, Mint 1, NSE 2 (publisher's time to first seen here).
  - The floor is the feeds' own; our pipeline now adds about a minute.
- **Found on the way and fixed:**
  - the built-in reader took "Australian Dollar" for the US dollar;
  - a jumpy share leaning Buy now was also listed under Sell.
- **Found and left for the next step (ROADMAP 22c).** Ties with a negative beta, such as IT against banks, turn bad bank news into Buy now for IT.

## Not doing
- **A desktop history (Back/Forward) bar.** The Back button covers the desktop app.
- **Changing Plan's odds from news.** News changes which shares are offered; how much its changes are worth waits for the `news_flips` score.
- **News faster than the feeds.** Paid wires (Reuters, Bloomberg) need the owner's decision on cost.
- **A shared daily Gemini budget.** There is headroom without one:
  - background reading is paced to 240 batches per key per day;
  - the brief's lead is at most 96 calls a day;
  - keys rotate at their limit.

  Add a budget if `/health/detail` shows keys running out.
