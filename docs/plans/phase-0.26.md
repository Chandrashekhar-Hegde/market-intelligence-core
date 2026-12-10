# Phase 0.26: reasoned suggestions (8 Dec 2026)

## Why
The owner, in market hours on 8 Dec:
- **Nothing gets suggested.** The app is "not suggesting anything", the home screen needs work,
  and the penny card does not say whether to buy.
- **Every suggestion needs a why.** It should say what the maths, the news, the market and the
  company itself say: debt, profits, shareholders, leadership, acquisitions. This applies to
  every share.
- **Daily predictions are missing:** likely close, buy today, sell today.
- **Chart tools** should all be there and comparable with the maths.
- **The logic needs a review** end to end: "see where and how it is flawed".

## What shipped
| PR | What |
|---|---|
| #322 | Live check in market hours; chart fixes; #239 and #318 closed |
| #323 | Logic fixes:<br>- news only lowers a lean;<br>- ties count only with the same sign;<br>- the 5-Star vote left out of the lean;<br>- Sell now tiers (urgent, trailing), each tested;<br>- the lean re-tested point in time (Buy now +0.55% a month, t 2.2) |
| #324 | Company facts:<br>- NSE announcements kept and classified;<br>- Yahoo quoteSummary (debt, growth, margins, insiders);<br>- reasons and red flags |
| #325 | Buy today: every liquid NSE share leaning Buy now, company red flags held back, four sides per pick, on Today |
| #326 | Today's likely close and chance of closing up, calibrated on 5-minute bars (said 70–80%: 74% closed up) |
| #327 | Penny shares: "Buy now? Wait." with your chances in % and rupees; the study behind a click |
| #328 | Charts vs maths: 29 chart signals scored on NSE 2015–2026 against the maths |
| #329 | Why, from four sides, for every NSE share, with a verdict |

## What the studies found
- **Charts vs maths** (CHART-TO-QUANT §16):
  - **Held up:** one chart signal, a down day on 3× volume, as a warning.
  - **Worked the other way:** three popular buy signals.
  - **The maths:** momentum beat every chart buy signal (+0.48% a month, t 2.4), but stays a
    lean.
- **Today's close odds:** a random walk from the price now was right in direction but too
  modest. One spread factor (0.61) fitted on the first half made the second half calibrated.
- **The lean:**
  - **Buy now:** +0.55% a month over the average share (t 2.2).
  - **Avoid:** −0.71% (t −4.7).
  - **Urgent sell:** −2.10% over 21 days (t −4.5).
  - **Trailing 10% off the high:** −0.64% (t −4.0).

## Not done, and why
- **Gemini reading filing PDFs.** Gemini answered 503 ("high demand") from 08:38 IST on 8 Dec,
  and its ~1,500 requests a day already go to the news reader. Company reasons come from the
  announcement subjects and Yahoo's figures until there is capacity.
- **The multibagger watch** (accelerating profit, new highs, promoter buying). It needs a
  study on quarterly profit history first. Yahoo's quarterly series for ~2,000 shares has not
  been collected, and the plan's rule is that a watch ships only with its result.
- **BSE announcements.** NSE's feed already covers the same companies' filings; BSE would be a
  second source, not new facts.
- **A "Do now" panel merging Sell now, day trades and Buy today.** Today already shows the three
  as separate cards, in that order.
