# Phase 0.25: penny shares and multibaggers (#320)

## Why
The owner, 8 Dec, asked to:
- find cheap shares that can go up 10 or 20 times, "something that happens very often";
- find which industry, which company and which share;
- recommend them in a way people understand;
- backtest on history and use the news.

## What the data says (`bin/multibagger`, NSE's files 2015–2026, delisted listings included)
- **It is rare.**
  - Shares bought under ₹10: 4.0% touched 10 times the price within 3 years, 1.7% ended there,
    and 37% lost 80% or more or stopped trading.
  - Over ₹100: 0.7% touched 10×.
  - Most 10× came in the 2020–23 small-cap boom: 5.6% of under-₹10 starts, against 2.2% in
    2016–19.
- **Picking the next multibagger failed.**
  - A score built from what the 2016–19 multibaggers looked like (cheapest, most fallen, least
    traded) was fixed before 2020.
  - In 2020–23 its top 20 a month touched 10× less often than every penny share (2.2% against
    3.8%) and were wiped out more (38.7% against 22.4%).
- **What held up out of sample: the safer list.** Fixed on 2016–19, the rule leaves out
  - the cheapest fifth (under ₹5.20);
  - swings of 62% a year or more;
  - shares 78% or more under their 2-year high.

  In 2020–23, wipe-outs fell from 22.4% to 13.8%, the median rose from 1.80× to 2.01×, and
  10× fell only from 3.8% to 3.4%.
- **When matters most: the small-cap window.** Penny baskets of 20 bought when NIFTY Smallcap
  100 was 30% or more under its 2-year high:

| Baskets of 20 safer penny shares, held 3 years | Median | 5th percentile | Lost money |
|---|---|---|---|
| 2016–19, after a small-cap fall | 1.80× | 1.27× | 0.1% |
| 2016–19, other times | 0.86× | 0.49× | 55% |
| 2020–23, after a small-cap fall | 4.14× | 2.18× | 0% |
| 2020–23, other times | 2.56× | 1.47× | 0% |

  This rests on few small-cap crashes (2018–19 and 2020), so it is a lean, not proof.
- **Industry and news.**
  - NSE's daily files carry no industry, so the study can't test sectors.
  - The 3-year news backfill covers the NIFTY 50, not penny shares, so news can't be backtested
    for them.
  - What the app can do with news: the pump warnings (thin-trade spikes, low delivery) keep a
    share off the safer list on the day they fire.

## What ships (one PR)
- `analysis/penny.rs`: the safer rule, the small-cap cycle and the window, as constants from the
  study.
- The exchange store keeps NIFTY 50 and NIFTY Smallcap 100 closes from NSE's daily index file
  (Yahoo has no history of the Smallcap 100).
- `/api/v1/universe?view=penny`:
  - every tradeable penny share (under ₹20, ₹10 lakh a day), the safer list first;
  - why each share is or isn't on the safer list, warnings included;
  - today's cycle;
  - the study's numbers.
- Explore → "Penny shares":
  - a card with the window today and what it meant;
  - how to hold them: a basket of 20, equal money, 3 years, only money you could see halve;
  - how often they went 10× or were wiped out;
  - the safer rule's record, and why "the next 10×" isn't offered.
- The ETF check knows Tata's fund names ("TATAAML-…").

## Not doing
- **A "next 10×" pick.** It failed out of sample.
- **Industry.** Not in NSE's daily files. It needs another source: Yahoo's sector for about
  400 names, cached, is a possible next step.
- **A call.** The window is a lean on few cycles. Principle 1 holds.
