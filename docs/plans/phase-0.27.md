# Phase 0.27: honest numbers for every horizon, the business behind each share, every market

## Why
The owner, 8 Dec, while 0.26 merged:
- **"Buy the index fund"** is still the 3-year answer. "Are you going to do that or make money
  out of it? Do the real numbers."
- **Research each company:** what it does, its market, EBITDA, how it compares, whether there is
  demand. Basic common sense, as a fifth angle.
- **The profit-or-loss chart:** give the range *and the most probable value*.
- **Search** must be instant.
- **Every market:** BSE, US, any market, forex and metals, with forex and metals by their own
  logic.
- **Find the logical flaws.**

## What shipped
| PR | What |
|---|---|
| #331 | Instant search: suggestions as you type from the lists the server keeps (about 1 ms), with Yahoo's matches added and cached |
| #332 | The most probable result (the peak of the spread) beside the typical one and the 90% range, for every period and on Plan |
| #333 | **A data flaw fixed:** about 1,100 split and bonus days in NSE's files had counted as 50–90% crashes; every study rerun |
| #334 | A few days, a month or 3 years: real rupee numbers for each, the 3-year one from a long-hold study against the index fund |
| #335 | The business against its industry: EBITDA margin, demand, return on equity, cash and valuation against the industry median, Why's fifth side |
| #336 | Every market by what it is: Why for any symbol; currencies, metals, energy and coins by their own tested logic |

## What the studies found
- **The corporate-action fix changed the evidence:**
  - the lean got stronger (Buy now +0.84% a month, t 2.9; Avoid −1.00%, t −5.6);
  - momentum (the maths) now passes charts vs maths (+0.71% a month, t 3.6);
  - two more chart warnings hold up.
- **Long holds:** over 3 years a typical NSE share turned ₹1 lakh into ₹1.30 lakh, against
  ₹1.46 lakh in the NIFTY 50 index fund. A share beat the fund 43% of the time, and no rule
  passed. "The index fund has done better" is now shown with those numbers.
- **Trend in currencies, metals, energy and coins:** no class or rule passed on Yahoo's last 10
  years. These get no Buy or Sell, only the trend, its record, the drivers and how to hold them.
- **A few days on a share:** after costs the most likely result is a small loss, and the app now
  says "not worth it" or "a coin toss".

## Logical flaws found and what was done
1. **The 3-year answer could never change.** It is now a test: the long-hold study.
2. **Buy today is shown as single picks, but the edge is for baskets.** The lean's +0.84% a
   month is an average over many shares. **Still to do:** say "split across several" with the
   single-pick odds.
3. **NSE's records were quoted outside NSE.** Fixed: Why, the lean and Sell now name the market,
   or say "not tested on this market".
4. **"Most likely ₹a–₹b" was the tallest of 25 bins.** Fixed: the peak of the spread, beside the
   median.
5. **Company figures had no yardstick.** Fixed: the industry median from the sweep.
6. **Market size and demand have no free source.** Demand is read from sales growth against the
   industry; no market-size figures are given.
7. **Overlapping history** made ranges look surer than they are. The rows now say how many
   separate periods they rest on.
8. **Unadjusted splits and bonuses** read as crashes in every study and in the store. Fixed by
   `quality::real_move`.

## Not done, and why
- **Gemini reading filing PDFs:** Gemini answered 503 on 8 and 10 Dec, and its daily budget
  already goes to the news reader.
- **The multibagger watch:** it needs a quarterly-profit study first.
- **A US Buy today list and US close odds:** the lean and the close odds are untested on US
  shares. A US lean study (S&P 500 members via Yahoo) comes first.
- **Carry for currencies:** it needs policy-rate history we don't fetch. The rate gap is named
  as a driver instead.
- **Testing the business reasons:** the book starts now. Once it holds a year of readings, test
  "margin above the industry and growing faster".
