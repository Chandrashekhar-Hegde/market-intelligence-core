# Phase 0.14: how the forecasts are made, why, and what comes next

Written for the owner on 30 Nov 2026, in answer to: *"Give the actual scientific methodology, not
some simulation of some random thing… Justify whatever you have done till now and also justify
what you are going to do next."* Every claim below points to code, a test or a measured result
in this repo.

## 1. What a "possible future" is, exactly

The futures chart answers one question: *if the coming days behave like a reshuffle of this
instrument's own past days, where could the price be?*

1. **Data.** The instrument's daily closes for up to ten years (Yahoo, adjusted for splits and
   dividends; bad prints removed, `quality.rs`). For NIFTY 50 that is 2,467 daily returns.
2. **Replay, not invention.** Each future is built from *real* past daily returns of that
   instrument, in runs (a stationary bootstrap, Politis & Romano 1994). A run continues the
   same stretch of history day by day, then jumps to a random new day.
   - The mean run length is set from the data (Politis & White 2004, with the Patton, Politis &
     White 2009 correction) on squared returns. That keeps calm and stormy spells together as
     they happened.
   - It matches the `arch` library to 1e-9: 17 days for Apple, 27 for the S&P 500, 8 for NIFTY.
   - Nothing is drawn from a bell curve. Crashes that happened can happen again in the
     simulation, at the rate they happened.
3. **Growth.** For an index, fund, gold, currency or crypto: its own average daily move.
   For a single company: its **home index's** average, with its own swings kept.
   - Why: across the NIFTY 50 over 2016–2026, the spread of the companies' 10-year growth
     rates (8% a year) is *smaller* than sampling noise alone would make it (10% a year)
     (`long_run.rs`, method of moments, τ̂ = 0).
   - Ten years can't tell one company's true growth apart from its market's. Using its own past
     rate would present luck as a forecast.
4. **How many.** 2,000 futures per chart (10,000 in the planner). The simulation's own error on
   any "N in 100" is Z₉₅·√(0.25/n): ±2.2 at 2,000 and ±1.0 at 10,000. This was verified by
   re-running one forecast with 60 seeds (`the_stated_simulation_error_holds`).
5. **Seed.** Taken from the data (symbol, last date, price), so the same data gives the same
   picture and a new price or day gives a fresh one. Chance never changes a number between two
   reloads.
6. **The three highlighted futures (fixed in 0.14, #191).** They are three of the 2,000 paths:
   - the good case ends where only 1 in 10 futures end higher;
   - the middle case ends where half do;
   - the bad case ends where 9 in 10 do (each within 2.5 percentiles, the exact share shown).

   They are examples, not predictions; the shaded bands are the forecast.

   Before 0.14 a path was picked only for hugging its track, so where it ended was luck (the
   "typical 41 in 100" the owner found). Production now shows 9–10 / 50–52 / 89–92 across
   symbols and periods.

## 2. How much data stands behind each period

The simulation's error is the small part. The large part is **how many separate periods the
history holds**. Ten years contain thousands of separate days but only one separate five-year
period. The error of any chance estimated from *n* separate periods is about ±1.96·√(0.25/n):

| Period | Separate periods in 10 years | Error from the data | Error from the simulation (2,000) | Checked out of sample? |
|---|---|---|---|---|
| 1 day | 2,467 | ±2 in 100 | ±2 | yes |
| 1 week | 493 | ±4 | ±2 | yes |
| 1 month | 117 | ±9 | ±2 | yes |
| 3 months | 39 | ±16 | ±2 | yes |
| 1 year | 9 | ±33 | ±2 | no: too few periods |
| 5 years | 1 | can't be estimated | ±2 | no |

The app says this on every chart:
- Beyond 3 months the futures chart prints "Not tested: only N separate periods… a sketch, not a
  forecast".
- Since 0.14 (#193) every chart lists its own numbers under "How this forecast is made": days
  used and their dates, run length, growth source and rate, number of futures and their error,
  and how ranges built this way held on periods they hadn't seen.

## 3. Has it held up on data it never saw?

**Ranges.** Walk-forward on NSE's own daily files for the NIFTY 50 (2016–2026), refitting on
earlier data only. Shown is the share of outcomes inside the 9-in-10 band (aim 0.90):

| Model | 1 day | 3 days | 1 week | 1 month | 3 months |
|---|---|---|---|---|---|
| **Past stretches (what the futures replay)** | **0.900** | **0.899** | **0.897** | **0.889** | 0.850 |
| Brownian motion (GBM) | 0.942 | 0.941 | 0.941 | 0.937 | 0.910 |
| GARCH(1,1) | 0.932 | 0.933 | 0.936 | 0.937 | 0.919 |
| Merton jump-diffusion | 0.896 | 0.905 | 0.908 | 0.912 | **0.889** |

- Up to a month, nothing beats replaying the past. The textbook alternatives give bands that are
  too wide, losing on pinball loss by Diebold–Mariano t from +7 to +48.
- At 3 months, past stretches under-cover (85 against 90), so the app switches to the
  jump-diffusion there. Its loss matches the past stretches (t −0.8) and it is better calibrated
  (`validation::JUMP_DIFFUSION_FROM`).

**Per instrument.** Each instrument's own ranges are re-tested walk-forward and shown in "Is the
maths real?". A binomial test fails a range that is too narrow, since a narrow range understates
losses. On 28 Nov:
- Reliance's ranges held at every period;
- NIFTY's were too narrow at 1 day, 3 days and 1 month;
- GOLDBEES's were too narrow everywhere (gold now swings more than its past).

The app shows these failures; it does not hide them.

**Direction.** Replaying the past mostly repeats past average growth. Its chance of a gain
beats a coin flip only where the scoreboard says so. On the NIFTY 50 no timing rule passed:
momentum, low volatility, reversals, 52-week highs and the 200-day trend were all insignificant
after correction. That is why the app gives ranges and odds, not calls, unless a rule proves
itself.

## 4. What the forecasts cannot see, and why that matters in India

A replay of the past cannot see what the past didn't contain:
- **Manipulation.** Operator-driven pumps, circular trading and spoofed volume in thinly traded
  shares. SEBI's orders keep finding them in small caps.
- **A new kind of shock.** A fraud, a regulatory ban or a promoter pledge being sold.
- **News after today.** The 0.9 study found published headlines don't move prices *after* the
  day they come out; but they still move that day.
- **Liquidity.** In a thin share the price on screen may not be the price you can sell at.

What the app already does about these:
- Explore's screen keeps out shares that are costly to sell, too new to judge or too jumpy.
- The Today list sizes holdings to today's volatility.
- The futures say what they can't see.

What it does not yet do is **watch for the smoke before the fire**; that is the next step.

## 5. What comes next, and why in this order

1. **Warnings: "flag now, call later" (#174, owner's choice, 29 Nov).** These are cautions with
   their facts, from day one, never buy/sell.
   - **Detectors** (pure, each against the share's own last 60 days, robust z-scores on median and
     MAD so one wild day can't hide another):
     - volume many times normal;
     - a move far beyond its usual swing;
     - an overnight gap;
     - a very low delivery share on a spike (NSE's full daily file: traded but not taken home, the
       classic sign of operator churn);
     - a close at its price-band limit;
     - an illiquid share with a spike (pump risk);
     - a burst of headlines, or a big move with no news at all;
     - moving against its sector.
   - **Why flags first:** we don't yet know which of these predict anything here. A caution with
     its facts can't mislead; a "sell now" that hasn't been tested could.
   - **Then the test:** an event study over two years of the whole exchange. For each detector,
     what happened over the next 1–5 days against the base rate, and in which direction (do pumps
     reverse?).
     - It is fitted on year one, tested on year two, and Holm-corrected across detectors.
     - Only a detector that beats chance out of sample may ever say "sell now" or "avoid", and it
       will always show its hit rate.
   - **Result (30 Nov, METHODOLOGY "Warnings"):** every sign came before a big move within a
     week 1.4–2.2 times as often as an ordinary day, in both years. The direction was a coin
     flip (44–57% went the other way). So the app warns of turbulence with each sign's measured
     rate, and still never says buy or sell. News bursts wait for months of recorded headlines;
     sector divergence waits for a sector map.
2. **Planner replay (#163).** Re-run the planner on past dates without looking ahead, and score
   its picks against what happened. This is the same standard as everything above: no claim
   without an out-of-sample check.
3. **The live checks in NSE hours (#164)**, then the remaining P1 backlog, with a written reason
   for anything that waits on a decision.

## 6. What was done before this, in one line each, with its evidence

- **Distribution, predictability, GARCH-t, VaR/ES, beta (0.2):** every statistic matches
  scipy/statsmodels/arch on real fixtures (`reference.json`).
- **Validation harness (0.3):** pinball loss, Diebold–Mariano, Kupiec and Christoffersen. A model
  is used only if it beats historical simulation *and* passes both VaR backtests.
- **Advice only when proven (0.6):** six literature rules walk-forward, Holm-corrected; none
  passes on most instruments, so most answers are "keep / size / don't time it".
- **News (0.9):** 3 years of headlines; the reaction is same-day, nothing after, so news explains
  the day but doesn't vote.
- **Day trading (0.11):** the opening-gap reversal is real (t −15.6) but too small after costs
  (deflated Sharpe), so the app doesn't sell it.
- **Long run (0.10):** chance to beat a deposit with single stocks given their market's growth
  (τ̂ = 0); 3-year "88 in 100" from overlapping windows rests on 3 separate periods, resampled
  it is 65–70.
- **Goals (0.13.1):** odds of making ₹X counted over every past stretch after real costs, matched
  by hand to four decimals on Reliance.
- **0.14 so far:** charts scroll the page (zoom on Ctrl/⌘ or pinch); highlighted futures end
  where their labels say; every exchange in Explore on its main index's members.
