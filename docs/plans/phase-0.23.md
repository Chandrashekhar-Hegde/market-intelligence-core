# Phase 0.23: housekeeping, and the owner's 15 points

## Why
On 6 Dec the owner asked for four things:
- Close every open bug and P1, including #286 (production's Yahoo stream).
- Make each screen say plainly what it does:
  - News: which company a headline is about, good or bad, and how much it matters.
  - Explore: what "Fit to consider" and 5-Star mean.
  - Compare: what is being compared, with a chart that snaps to days.
  - Holdings: real portfolio risk.
  - Plan: how it chooses, and what the user can steer.
- Give users room for their own analysis: chart lines, their own index.
- Say when to sell, not just "Buy now · hold 1 month".

## Steps (one PR each)
1. **Server bugs.**
   - #286: the stream reconnects after 60 s of silence; health reports the last real tick.
   - #250: JSON 401 under `/api/`.
   - #252: the tick's day range and currency.
   - #240: Gemini batches that time out are split; health records the reader's successes.
   - #244: warnings name their day.
   - #245: ETFs are never pumps.
   - #246: below 3 separate periods, "too little history".
   - #241: answers for instruments off the list are dropped; a failed refresh keeps its dated answer.
2. **App bugs.**
   - #238: delayed feeds are labelled.
   - #247: period columns include today's live move.
   - #248: the news list never jumps.
   - #249: tab labels are never clipped.
3. **#242: the web app starts fast.** Compressed wasm and quiet logs.
4. **#239: speed in market hours.** Background work stays off the request path.
5. **Exits everywhere.** Every Buy now says when to sell (a date) and below what price (the stop); every owner gets keep, trim or sell.
6. **News.**
   - A full News screen. Each headline shows its company, good or bad, and importance, plus the company's lean.
   - The right dock becomes "Live headlines".
7. **Explore.**
   - "Passes safety checks" in plain words.
   - Avoid grouped by reason.
   - Rose most with its record.
   - 5-Star explained, with an "Almost there" list.
   - Fund sparklines.
8. **Compare.**
   - The hover snaps to days.
   - Says what is being compared.
   - "Do they still move together?"
   - Plain words (#243).
9. **Holdings.**
   - Its own screen with portfolio risk, beta and the hedge (#251).
   - Your mix takes your own weights and draws your own index.
10. **Chart tools.** 50- and 200-day averages, volume, log scale, "compare with".
11. **Plan.**
    - Choose what it picks from.
    - Adjust the weights.
    - A fan over time.
    - Intraday and 1–3 days with real costs.
    - "How this plan was chosen" on screen.
12. **Walk-through.** Screenshots of every screen, then fixes.

## Not doing
- **Hedge lot sizes and orders.** No live orders (principle 6); NSE's contract specifications are linked instead.
- **Indicators beyond averages and volume.** None has passed a test here.
- **A bigger Railway instance.** It's a paid resource, so it's the owner's call if #239 still fails after step 4.

## Result (6 Dec)
All twelve steps shipped: #301–#311, and this PR (12). Each was deployed and checked on
production: the API smoke, `audit_live` (0 numbers differ on all 5 instruments, same answer
twice), and health.
- **Bugs:** #240–#250 and #252 are closed. #286: the stream reconnects after 60 s of silence.
- **#239 stays open.** Warm analyze took 0.65–0.71 s on production on 6 Dec, outside market
  hours. It closes after a passing smoke between 09:15 and 15:30 IST.
- **#238, #247, #248:** fixed and tested with stubbed live ticks. Not yet seen in NSE hours.
- **News, Explore, Compare, Holdings (#251), chart tools:** as listed in STATUS.
- **Plan:**
  - pools, your own weights, a fan from the same futures as the result, "How this plan was
    chosen", and a day trade on 500 past sessions.
  - Found while checking it: an ETF's official open (the pre-open auction) runs high.
    NIFTYBEES fell from it to the close on a typical day of the last 500 (−0.26%; −0.41% a day
    over 2016–26), while RELIANCE was flat (−0.05%). ETFs therefore sit day trades out, and the
    day trade's default is the NSE shares leaning Buy now.
  - On every period tested, the 5%-limit plan parks short money in the overnight fund. Every
    market choice's typical result after costs was below the fund's.
- **Not verified:**
  - the NSE-hours behaviour above;
  - fund sparklines, which appear after the next fund refresh;
  - Holdings' hedge and correlation sections (below the screenshot fold; the wording is
    unit-tested).
