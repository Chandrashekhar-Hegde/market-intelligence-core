# Phase 0.29: the Plan per period; the US as a primary market; penny shares and intraday, tested

The owner, 11 Dec 2026, during NSE hours:
1. The Plan always gives the same advice and names a fund the app can't open.
2. Penny shares that could go 10× or 20× still aren't done.
3. Walk the UI: is everything there?
4. The US must be a primary market like NSE: the same filters, with NYSE and NASDAQ separate.
5. Explore says Buy now in green while NIFTY falls.
6. There are no intraday signals for shares or currencies ("people make 10–30% in an hour").

## Checked against the record before building
- **Intraday "10–30% in an hour":** SEBI found 71% of individual intraday traders lost money in
  FY23, and 93% of individual F&O traders over FY22–24 [R77, R78]. Our 60-session test of the
  classic rules found nothing that pays after costs.
- **A falling market and Buy now:** Buy now months under NIFTY's 200-day average still averaged
  +2.69% after costs (t 1.3), so the leans aren't held back by the market. They do now see
  today's price.
- **The lean in the US:** no edge (0.28). The US momentum list: +0.82% a month over the average
  S&P 500 share, within chance (t 1.7).

## What shipped
| PR | What |
|---|---|
| #343 | Explore's leans and lines include today's live price; NIFTY's state in the header. The Plan names "an overnight fund" (examples beside it), says what each period means in rupees, shows the best choice beyond the limit; the default limit is 10% |
| #344 | US (NYSE) and US (NASDAQ) boards, every listed common stock from Nasdaq Trader's directory, with safety checks, avoid and the momentum list. Rows outside India state facts, not Buy now / Avoid |
| #345 | Penny shares with potential on NSE, NYSE and NASDAQ (a rule written first; Explore tab and Experimental list); intraday signals for NSE, US and currencies with a live record; walk fixes (no ETF in Sell now, a US share's Why states facts) |

## Results
- **Penny rule:** not proven. On NSE its picks did worse than penny shares in general (median
  0.56× against 0.61× from July 2024); the typical NSE penny share lost about 40% since
  mid-2024. In the US the picks did slightly better, on 1–5 shares.
- **Intraday:** none of 18 rule/side/market pairs passed. Currencies lost reliably after costs.

## Left, with reasons
- **A visual walk of production:** the web app needs the access token typed in, which is the
  owner's to do. Native screenshots get no frames on this Mac while its display sleeps. The
  walk was done at the API level (every screen's data checked), and the gate's screen tests
  open every screen.
- **The keys from 0.28:** broker live ticks, Stooq and FRED still wait for the owner's keys.
- **The US penny list's traded value** uses the year's median (the boards keep only that), not
  20 sessions.
