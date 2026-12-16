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

### The holder band (16 Dec, `bin/holder_band`)
1,361 NSE shares (₹1 crore a day, 2016–26) and NIFTY 50:

| Band | Median worst fall saved | Median Sharpe | Median growth | Median trades a year | Median cost a year | NIFTY 50: saved, Sharpe, trades |
|---|---|---|---|---|---|---|
| 0% (today) | +2.7 points | 0.031 | +8.14% | 20.6 | 0.190% | +15.1, 0.325, 14.6 |
| 5% | +3.0 points | 0.033 | +8.19% | 12.0 | 0.166% | +15.2, 0.319, 8.5 |
| 10% | +3.6 points | 0.037 | +8.53% | 6.3 | 0.128% | +14.6, 0.335, 4.6 |
| 20% | +4.6 points | 0.042 | +8.44% | 2.2 | 0.072% | +13.9, 0.319, 1.1 |
| 30% | +3.6 points | 0.031 | +8.12% | 1.0 | 0.044% | +13.1, 0.329, 1.1 |

- **Every band protected better than trading every week.** The small weekly changes mostly
  whipsaw.
- **The rule written beforehand adopts 30%,** the largest band keeping 90% of band 0's saving at
  no worse Sharpe.
- **20% looked best on every measure,** but choosing it after seeing the results would be
  fitting; 30% stands, and the next review can test 20% against it on new data.
- **Applied:**
  - the holder's "sell some" now starts only when a share swings about 1.4× its usual amount
    (`KEEP_ABOVE` = 0.70);
  - the Instrument replay uses the band;
  - the lean's swings vote keeps its tested threshold (`lean::STORM_ABOVE` = 0.95), so the lean
    is unchanged.

### The US reversal (16 Dec, `bin/us_reversal`, CHART-TO-QUANT §24)
- **Result:** fails. On point-in-time S&P 500 members, 2000–25: +0.25% a month (t 0.9); 0.00% in
  2013–25.
- **The hint** (+0.87%, t 3.4) was survivorship, from testing today's members only.
- **Data:** the membership list is github.com/hanshof/sp500_constituents (checked against Tesla's
  and Super Micro's additions). About a quarter of a month's members have no Yahoo prices; the
  bound covers them.

### The five screens (16 Dec)
- **Walked on a local build:** Plan, Your mix, Holdings, Compare, Settings.
- **Fixed:** Plan said "today's leans and news decide which shares are offered", but news has
  been context only since 0.32.
- **Holdings:** its route answers (risk, each holding's share, the hedge). Typing into the screen
  couldn't be driven from the test browser (GPUI canvas input); the app's UI tests cover it
  opening and drawing.
- **Everything else drew without errors**, with no US leans and no news-driven lean wording.
