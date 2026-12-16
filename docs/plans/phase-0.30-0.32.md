# 0.30–0.32: structure, day trading on every timeframe, and the owner's daily target

The decisions of 12–14 Dec 2026, with their reasons. The details are in CHART-TO-QUANT §21–§23,
STATUS and the PRs.

## Decisions
- **No daily return target** (owner's goal +10% a day, 14 Dec).
  - Simulated exactly as stated (§23) on five years of NSE minutes: the rules that reach +10%
    most often average −1.1% a day at 5× and halve the account within a year in every draw.
  - Stopping when ahead cannot change a negative average (optional stopping).
  - Barber et al. 2014, Chague et al. 2019 and SEBI's studies agree.
  - The Day trading screen opens with this answer.
- **News is context only** (owner, 14 Dec).
  - Recorded news hold-backs averaged −0.03% after a day, with 42% beating costs.
  - On 14 Dec, 107 leans were held back, some by headlines about other businesses.
  - Would-be hold-backs are still recorded and scored.
- **Leans on Indian listings only:** on the S&P 500 every lean group was flat (0.32 lean study).
- **The lean quotes its pooled NSE test,** not the share's own "days like today": that record
  didn't predict (where it disagreed, Buy now did better).
- **Upstox** (owner, 13 Dec):
  - a read-only Analytics Token, a year long, in Railway as `GM_UPSTOX_TOKEN`;
  - used for NSE 1-minute history since 2022;
  - nothing in production calls it yet, because no intraday rule passed.
- **Day-trading signals** read "Signal (not proven)". Rules whose own test lost reliably are
  recorded but not shown.

## Left, with the reason
- **Live 1-minute signals:** no rule passed; showing failed rules live would break the proof rule.
- **OANDA multi-year FX and metals minutes:** needs the owner's practice token; the structure
  hints there were within chance.
