# Accuracy audit, 2026-11-30 07:01 UTC

`scripts/audit.py` against gm-api-production-911a7e90: each method's own claim checked on that day's data. The reference-library checks (scipy, statsmodels, arch, numpy, scikit-learn, to 1e-9) are the `cargo test` half; see TESTING.md.

**93 pass, 0 fail, 3 for information.**

| Method | Claim | Result | Numbers |
|---|---|---|---|
| Futures highlights | ^NSEI: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.091 / 0.495 / 0.895 |
| Futures fan | ^NSEI: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | ^NSEI: lies inside the 90% range | PASS | 25879.38–26438.02 in 24091.19–28098.79 |
| Simulation error | ^NSEI: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | ^NSEI: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.892, past 0.860 on 93 periods → filtered |
| Regime | ^NSEI: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 19 days; p(Holm) 1.00, used False |
| Futures highlights | RELIANCE.NS: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.112 / 0.485 / 0.898 |
| Futures fan | RELIANCE.NS: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | RELIANCE.NS: lies inside the 90% range | PASS | 1348.72–1393.03 in 1261.32–1578.51 |
| Simulation error | RELIANCE.NS: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | RELIANCE.NS: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.882, past 0.882 on 93 periods → bootstrap |
| Regime | RELIANCE.NS: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 13 days; p(Holm) 1.00, used False |
| NSE cross-check | RELIANCE.NS: Yahoo's last closes equal NSE's own (a tick or 0.1%) | PASS | 20 compared, 0 near actions, 0 off |
| Futures highlights | HDFCBANK.NS: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.117 / 0.501 / 0.879 |
| Futures fan | HDFCBANK.NS: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | HDFCBANK.NS: lies inside the 90% range | PASS | 872.66–893.83 in 795.56–965.15 |
| Simulation error | HDFCBANK.NS: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | HDFCBANK.NS: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.849, past 0.882 on 93 periods → bootstrap |
| Regime | HDFCBANK.NS: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 16 days; p(Holm) 1.00, used False |
| NSE cross-check | HDFCBANK.NS: Yahoo's last closes equal NSE's own (a tick or 0.1%) | PASS | 20 compared, 0 near actions, 0 off |
| Futures highlights | NIFTYBEES.NS: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.102 / 0.521 / 0.916 |
| Futures fan | NIFTYBEES.NS: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | NIFTYBEES.NS: lies inside the 90% range | PASS | 295.83–301.92 in 274.66–321.04 |
| Simulation error | NIFTYBEES.NS: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | NIFTYBEES.NS: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.828, past 0.817 on 93 periods → filtered |
| Regime | NIFTYBEES.NS: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 17 days; p(Holm) 1.00, used False |
| NSE cross-check | NIFTYBEES.NS: Yahoo's last closes equal NSE's own (a tick or 0.1%) | PASS | 20 compared, 0 near actions, 0 off |
| Futures highlights | GOLDBEES.NS: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.102 / 0.521 / 0.889 |
| Futures fan | GOLDBEES.NS: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | GOLDBEES.NS: lies inside the 90% range | PASS | 102.73–106.56 in 91.92–119.73 |
| Simulation error | GOLDBEES.NS: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | GOLDBEES.NS: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.860, past 0.806 on 93 periods → filtered |
| Regime | GOLDBEES.NS: named, and tilts the forecast only if it beat ignoring it | PASS | downtrend 55 days; p(Holm) 1.00, used False |
| NSE cross-check | GOLDBEES.NS: Yahoo's last closes equal NSE's own (a tick or 0.1%) | PASS | 20 compared, 0 near actions, 0 off |
| Futures highlights | AAPL: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.082 / 0.488 / 0.912 |
| Futures fan | AAPL: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | AAPL: lies inside the 90% range | PASS | 364.71–375.91 in 323.79–402.20 |
| Simulation error | AAPL: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | AAPL: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.884, past 0.926 on 95 periods → filtered |
| Regime | AAPL: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 347 days; p(Holm) 1.00, used False |
| Futures highlights | ^GSPC: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.103 / 0.493 / 0.923 |
| Futures fan | ^GSPC: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | ^GSPC: lies inside the 90% range | PASS | 7406.58–7514.22 in 6777.37–7818.54 |
| Simulation error | ^GSPC: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | ^GSPC: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.905, past 0.895 on 95 periods → bootstrap |
| Regime | ^GSPC: named, and tilts the forecast only if it beat ignoring it | PASS | downtrend 1 days; p(Holm) 1.00, used False |
| Futures highlights | 7203.T: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.112 / 0.518 / 0.902 |
| Futures fan | 7203.T: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | 7203.T: lies inside the 90% range | PASS | 3453.32–3641.19 in 2861.02–4181.90 |
| Simulation error | 7203.T: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | 7203.T: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.892, past 0.839 on 93 periods → filtered |
| Regime | 7203.T: named, and tilts the forecast only if it beat ignoring it | PASS | uptrend 25 days; p(Holm) 1.00, used False |
| Futures highlights | 0700.HK: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.093 / 0.489 / 0.897 |
| Futures fan | 0700.HK: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | 0700.HK: lies inside the 90% range | PASS | 344.37–361.72 in 301.88–426.12 |
| Simulation error | 0700.HK: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | 0700.HK: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.871, past 0.860 on 93 periods → filtered |
| Regime | 0700.HK: named, and tilts the forecast only if it beat ignoring it | PASS | downtrend 196 days; p(Holm) 1.00, used False |
| Futures highlights | BTC-USD: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.112 / 0.516 / 0.905 |
| Futures fan | BTC-USD: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | BTC-USD: lies inside the 90% range | PASS | 59401.08–62416.80 in 49112.82–77394.78 |
| Simulation error | BTC-USD: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | BTC-USD: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.860, past 0.953 on 150 periods → filtered |
| Regime | BTC-USD: named, and tilts the forecast only if it beat ignoring it | PASS | downtrend 18 days; p(Holm) 1.00, used False |
| Futures highlights | USDINR=X: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.103 / 0.486 / 0.884 |
| Futures fan | USDINR=X: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | USDINR=X: lies inside the 90% range | PASS | 92.04–92.55 in 90.74–95.47 |
| Simulation error | USDINR=X: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| Filtered replay | USDINR=X: the chart uses the fan whose 90% range held closer to 90% (1 month) | PASS | filtered 0.939, past 0.949 on 99 periods → filtered |
| Regime | USDINR=X: named, and tilts the forecast only if it beat ignoring it | PASS | downtrend 33 days; p(Holm) 0.87, used False |
| Futures highlights | MAFATIND.NS: good/median/bad end where 10%/50%/90% of futures end higher (±3) | PASS | 0.108 / 0.509 / 0.893 |
| Futures fan | MAFATIND.NS: the 5/25/50/75/95% quantiles are ordered every day | PASS | 21 days |
| Most likely area | MAFATIND.NS: lies inside the 90% range | PASS | 120.89–127.22 in 107.80–152.13 |
| Simulation error | MAFATIND.NS: ±1.96·√(0.25/n) for n = 2000 | PASS | 2.19 points |
| NSE cross-check | MAFATIND.NS: Yahoo's last closes equal NSE's own (a tick or 0.1%) | PASS | 8 compared, 12 near actions, 0 off |
| Profit-or-loss ranges | ^NSEI 1 day: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | INFO | held 88% of 1964, z -3.3 |
| Profit-or-loss ranges | ^NSEI 3 days: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 89% of 654, z -0.5 |
| Profit-or-loss ranges | ^NSEI 1 week: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 88% of 392, z -1.1 |
| Profit-or-loss ranges | ^NSEI 1 month: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 86% of 93, z -1.3 |
| Profit-or-loss ranges | ^NSEI 3 months: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 81% of 31, z -1.7 |
| Profit-or-loss ranges | RELIANCE.NS 1 day: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 91% of 1969, z +1.5 |
| Profit-or-loss ranges | RELIANCE.NS 3 days: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 91% of 656, z +1.1 |
| Profit-or-loss ranges | RELIANCE.NS 1 week: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 93% of 393, z +1.7 |
| Profit-or-loss ranges | RELIANCE.NS 1 month: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 88% of 93, z -0.6 |
| Profit-or-loss ranges | RELIANCE.NS 3 months: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 90% of 31, z +0.1 |
| Profit-or-loss ranges | AAPL 1 day: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | INFO | held 88% of 2013, z -2.4 |
| Profit-or-loss ranges | AAPL 3 days: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 88% of 671, z -1.7 |
| Profit-or-loss ranges | AAPL 1 week: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 88% of 402, z -1.1 |
| Profit-or-loss ranges | AAPL 1 month: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 93% of 95, z +0.9 |
| Profit-or-loss ranges | AAPL 3 months: held near 90% on unseen periods (z > −2.33, or shown as too narrow) | PASS | held 97% of 31, z +1.3 |
| Planner | the pick's average loss in the worst 5% of futures is within the limit (or it is cash) | PASS | NIFTY and gold ETFs, equal risk: worst-5% average ₹-9280 |
| Planner track record | the replayed record is quoted | PASS | Track record: replayed at 92 past month-ends since 2019-03-28 without looking ahead, for 63 trading days with  |
| Portfolio risk | Euler risk shares add up to 100% | PASS | 1.000000000000 |
| Warnings | every flag states its fact | PASS | 129 flagged as of 2026-11-27, delivery on 512 of 512 days |
| Warnings study | signs called proven beat the base rate in both halves | INFO | volume_spike 25% vs 13%, jump 27% vs 13%, gap 18% vs 13%, low_delivery 27% vs 13%, band_hit 21% vs 13%, thin_spike 28% vs 13% |
| News desk | fresh, from many sources, read by the model | PASS | 150 stories from 15 sources; newest 0 min before the desk; reader built-in (gemini-3.1-flash-lite over its free daily limit; it resets at 13:30 IST) |

## What the audit and the live session found, and what was done

- **Profit-or-loss ranges too narrow at 1 day** for NIFTY (88% held over 1,964 days) and Apple
  (88% over 2,013). The app already marks these as "too narrow (risk understated)" in "Is the
  maths real?". Filtered replay (today's volatility) now leads the futures chart where it holds
  better, but the ₹ profit-or-loss ranges still come from past stretches. Next: give those ranges
  the same filtered fan, or a conformal correction [R12].
- **Gemini miscounted its batch replies** every minute of the session (logs, 30 Nov), so new
  company headlines fell back to the built-in reader. Fixed in #212: a batch is split until it
  fits, and each headline is kept on one line.
- **Gemini's free daily quota ran out by 12:09 IST** with the desk read every minute. Fixed in
  #212: background batches go out at most every 3 minutes (at most 480 a day, within two keys'
  ~500 each). Headlines still show at once with the built-in reading.
- **Filtered replay's choice rule** kept plain replay when both ranges were too narrow, even
  where filtered was closer to 90% (GOLDBEES, 1 week: 85.8% against 81.7%). Fixed in this PR:
  the closer one leads (`filtered::prefer_filtered`).
- **The bull/bear regime** was named on every chart checked and used on none: knowing it never
  beat ignoring it on unseen periods (Holm p = 1). This is what Huang et al. (2020) [R5] predict
  asset by asset. The chart says so.
- **Yahoo against NSE:** the last 20 closes of Reliance, HDFC Bank and TCS equal NSE's own. Those
  near a corporate action are left out, as designed.
- **The warnings study:** every sign came before big moves at 1.4–2.2× the base rate in both
  halves (shown above). Delivery-based signs fill in as the full-file backfill runs; it began on
  30 Nov.
