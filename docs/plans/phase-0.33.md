# 0.33: the four loose ends from 0.32, and housekeeping

The owner, 16 Dec 2026: "plan these out; do an in-depth research, do house-keeping, update the
repo". The four loose ends left after 0.32:
1. The Brief's lead mixed up figures.
2. Small "Sell 5% of it" trims.
3. A US hint to test properly.
4. Five screens not walked.

## 1. The Brief's figures (done first, #361)
- **The check:** each figure in the model's lead must appear in a fact line that also names what
  its clause names.
- **Stale leads:** the standing lead is rechecked every refresh.

## 2. A no-trade band for the holder rule (written down 16 Dec, before the run)
- **Why:**
  - Today's holder rule moves exposure all the way to min(1, usual vol / forecast vol) every week
    (Moreira & Muir 2017; `track_record.rs`). On 14 Dec, 29 of 72 Today instruments said "Sell
    some", several by 5%.
  - With proportional costs the best policy trades only outside a no-trade region (Davis &
    Norman 1990).
  - After costs, volatility management mostly helps the market portfolio (Barroso & Detzel 2021).
- **The test (`bin/holder_band`):**
  - The holder rule as `track_record` replays it (weekly, 0.125% a change, cash at the FD rate).
  - A band b ∈ {0, 0.05, 0.10, 0.20, 0.30} of exposure: trade only when |target − now| ≥ b, then
    all the way to the target.
  - **Data:** every NSE share that traded ₹1 crore on a typical day, 2016–26 (NSE daily files, as
    `bin/lean_study`), and NIFTY 50.
  - **Reported per band:**
    - the median worst fall saved against holding;
    - the median Sharpe;
    - median growth;
    - trades a year;
    - costs paid a year.
- **The decision rule, fixed now:** adopt the largest band whose median worst-fall saving is at
  least 90% of band 0's, and whose median Sharpe is no more than 0.01 lower than band 0's.
- **Then:**
  - "Sell X%" is shown only when the change is at least the band; otherwise "Keep it all";
  - the replay on Instrument uses the band;
  - `KEEP_ABOVE` becomes 1 − band.
- **If no band passes:** today's rule stays.

## 3. The US reversal hint: CHART-TO-QUANT §24 (written down 16 Dec, before the run)

## 4. The five screens
Plan, Your mix, Holdings, Compare and Settings, walked on a local build; fixes in the same PR.

## Housekeeping
- **Docs:** ROADMAP rows for 0.30–0.32; HISTORY for 11–16 Dec; the 0.30–0.32 decisions in
  `phase-0.30-0.32.md`.
- **Branches:** merged branches deleted, local and remote.
- **Disk:** debug builds cleaned; the study caches kept.

## Results
To be filled in as found.
