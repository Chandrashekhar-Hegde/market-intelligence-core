# Methodology

Every number in `GET /api/v1/analyze` and the Markets analysis panels comes from
`crates/gm-domain/src/analysis/`. This page explains how each one is computed and gives its source.
The engine is pure: prices go in, a report comes out. It never touches the network or the clock,
and its randomness is seeded.

**Verification.** `scripts/gen_reference.py` recomputes every statistic with scipy, statsmodels
and arch on 5 years of real daily data: AAPL, the S&P 500 and NIFTY 50
(`crates/gm-domain/tests/fixtures/`). The Rust tests compare against those outputs. Most values
match to 1e-9 relative error. The GARCH log-likelihood matches to 1e-6, and the GARCH parameters
to within 1–3%, because the two optimizers stop at slightly different points on a flat surface.

## Data

- **Prices.** Daily adjusted closes from Yahoo Finance. "Adjusted" means split- and
  dividend-adjusted, so returns across ex-dates are total returns. A session that is still
  trading is excluded from the history.
- **Returns.** Log returns, rₜ = ln(Pₜ / Pₜ₋₁).
- **Annualisation.** Uses the series' own frequency: periods per year = number of returns ÷
  years spanned. That comes out at about 245–255 for exchanges and 365 for crypto, so no market
  is forced onto a 252-day calendar.
- **Minimum length.** 60 returns. GARCH needs at least 250.

- **Bad prints are removed before anything is computed** (`quality::bad_prints`). A bad print
  is a run of up to 5 bars where the price jumps by at least a halving or doubling and comes back,
  the round trip netting to under a quarter of the jump. That is beyond any exchange's daily
  price band (NSE: 20%), so it's a vendor error, not a market move.
  - **Found in Yahoo:** GOLDBEES on 19–20 Dec 2019 at 1/100 of its price; MON100 on 17–18 Jun
    2021 at 1/10. Kept GOLDBEES's annual volatility reading 207% instead of 16%, and its worst
    fall 99% instead of 32%.
  - **Checked on all 55 series used (10 years):** only those two runs are removed. Real crashes
    (Adani, Feb 2023; March 2020) are kept.
  - **Not handled yet:** demergers Yahoo doesn't adjust for, such as Tata Motors on 14 Oct 2025
    (−40%). These stay as quality outliers.

## Distribution

| Quantity | Definition | Source |
|---|---|---|
| Volatility | Sample standard deviation (n − 1) × √(periods per year) | |
| Drift standard error | σ / √n × periods per year. It is shown next to the mean because drift is estimated far less precisely than volatility | |
| Skewness, excess kurtosis | Population central moments: m₃ / m₂^{3/2} and m₄ / m₂² − 3 | as `scipy.stats` |
| Jarque–Bera | n/6 · (S² + K²/4), compared with χ²(2) | Jarque & Bera (1980) |
| Hill tail index | 1 / mean ln(xᵢ / x₍ₖ₊₁₎) over the k largest losses, with k = 5% of n (minimum 10). Lower means a fatter tail | Hill (1975) |

## Predictability

| Test | Definition | Source |
|---|---|---|
| Ljung–Box | Q = n(n+2) Σₖ ρₖ²/(n−k), k = 1..10, compared with χ²(10). Run on r (autocorrelation) and r² (volatility clustering) | Ljung & Box (1978) |
| Variance ratio | Overlapping, bias-corrected VR(q) for q = 2, 5, 10, with a heteroskedasticity-robust z*(q) | Lo & MacKinlay (1988) |
| ADF | t-statistic of γ in Δyₜ = a + γyₜ₋₁ + Σδᵢ Δyₜ₋ᵢ + eₜ, on log price. Lag order is ⌊12·(n/100)^¼⌋. Critical values are finite-sample | Dickey & Fuller (1979); Schwert (1989); MacKinnon (2010) |

When no test rejects at 5%, the report says there is **no evidence of predictability**, and the
forecast is presented as a range of risk, not a direction. For most liquid stocks this is the
honest finding (Fama 1970).

## Volatility

- **EWMA.** σ²ₜ = λσ²ₜ₋₁ + (1−λ)(rₜ₋₁ − r̄)², with λ = 0.94 (J.P. Morgan RiskMetrics 1996). It is
  seeded with the sample variance.
- **GARCH(1,1) with Student-t errors.** σ²ₜ = ω + αe²ₜ₋₁ + βσ²ₜ₋₁, where eₜ = σₜzₜ and z follows
  a standardised t(ν) (Bollerslev 1986, 1987).
  - **Fit.** Maximum likelihood on demeaned returns scaled ×100. The optimizer is Nelder–Mead
    (Nelder & Mead 1965) with two restarts.
  - **Constraints.** ω > 0, α, β ≥ 0, α + β < 1 and ν > 2, enforced by reparameterisation. The
    starting variance uses arch's backcast.
  - **Reported.** Persistence α+β, half-life ln½ / ln(α+β), and long-run volatility
    √(ω/(1−α−β)). Also the term structure: E[σ²ₜ₊ᵢ] = V_L + (α+β)^{i−1}(σ²ₜ₊₁ − V_L), averaged
    over 1, 5, 21 and 63 sessions.

## Forward distribution (Monte Carlo)

- **Paths.** 2,000 by default (range 100–20,000), using a ChaCha8 generator.
  - **Seed:** `seed` XOR a hash of the model name XOR FNV-1a(symbol). The same inputs, symbol and
    seed always give byte-identical output, but two instruments never share random draws.
  - **Why the symbol is in the seed:** until 27 Nov 2026 every symbol used the same draws, so
    every GBM fan had the same shape, only stretched by σ, and looked fake.
  - **Where the seed comes from (since 29 Nov 2026, #172):** unless a request names one, the API
    takes it from the data: FNV-1a of the symbol, the last close's date and the price
    (`montecarlo::data_seed`). The same data gives the same numbers (tests reproduce, a reload
    doesn't flicker); a new price or a new day gives a fresh draw. It replaces a fixed 42, which
    reused one set of draws every day. `seed=random` takes fresh entropy in the API layer only;
    the domain stays seeded.
  - **Why not truly random by default:** the seed only picks which of many equally likely sets of
    draws is used. What makes a forecast current is its inputs (the live price, the latest
    returns), fed in on every request. Random seeds would move the numbers on every reload by the
    simulation error alone, with no gain in accuracy.
- **Simulation error (`chance_error`).** Every projection and plan states the 95% margin that
  simulation alone adds to any chance it shows: Z₉₅·√(0.25/n), largest at a chance of one half.
  2,000 paths: ±2.2%; the planner's 10,000: ±1.0. Checked by re-running one projection with
  60 seeds (`the_stated_simulation_error_holds`).
- **Which model leads (`lead_model`, `lead_reason`).** Chosen by validation, not fixed:
  GARCH-t leads when it *earns its place* (below); otherwise the own-history bootstrap, which is
  what the historical-simulation baseline does. GBM is never validated and leads only when the
  history is too short for the others.
- **Own history (`bootstrap`).** A stationary bootstrap (Politis & Romano
  1994) of the instrument's own daily log returns.
  - **How it runs:** each path starts on a random past day. Each next day continues the same run of
    history, with probability 1 − 1/*L*, or jumps to a new random day.
  - ***L*:** the Politis & White (2004) automatic block length with the Patton, Politis & White
    (2009) correction, computed on **squared** returns. Volatility clustering is the dependence
    that matters for risk, and plain returns barely show it.
  - **Check:** *L* matches `arch.bootstrap.optimal_block_length` to 1e-9 on the AAPL, S&P 500 and
    NIFTY fixtures (17, 27 and 8 days).
  - **Effect:** the stock's own crash spells and calm periods shape its fan. It is also the
    historical-simulation family that every model is scored against in validation.
- **Sample paths.** The first 30 simulated paths of each model are returned and drawn faintly
  behind the bands, so the fan is visibly made of possible futures.
- **Typical path (`typical_path`).** Of all simulated paths, the one with the least total
  distance Σ<sub>d</sub>|log P<sub>d</sub> − median<sub>d</sub>| from the day-by-day median (the
  medoid under that distance), drawn in orange. A random walk has no single "most likely
  path"; this is the most ordinary of the simulated ones, and the chart says so.
- **Three highlighted futures (`highlights`, U4; chosen by their end since 0.14, #191).** First by
  where they end: only simulated paths whose end lies within `END_BAND` (2.5 percentiles) of the
  90th, 50th or 10th percentile of all end values qualify. Then, among those, the one closest to
  that percentile's day-by-day track (the same distance as the typical path), so the path is also
  ordinary for its ending. The label is therefore true of the path drawn: about 10% of all
  futures ended above the good case, about half above the middle case, about 90% above the
  bad case, and the exact share is shown. Before 0.14 only the track counted, and where the path
  ended was left to chance (a "typical" future with only 41% above it, the owner's
  complaint). They are three examples of 2,000, not predictions; the bands are the forecast.
  Tested: each ends within its band (±0.03), they are simulated paths, in order.
- **How much data stands behind each period (0.14, #193).** The simulation's own error (±2.2 in
  100 at 2,000 paths) is small next to the data's: a chance estimated from *n* separate periods is
  good to about ±1.96·√(0.25/n). Ten years (2,467 days) hold 493 separate weeks (±4), 117 months
  (±9), 39 quarters (±16), 9 years (±33) and one five-year stretch (can't be estimated). Ranges are
  tested out of sample up to 3 months; longer fans are labelled sketches. Under every futures chart,
  "How this forecast is made" lists that forecast's own numbers: days used and their dates, the
  bootstrap's mean run length, where the growth comes from and its yearly rate (`drift_annual`,
  `first_date` on `/projection`), paths and simulation error, and how 90% ranges from the same
  history held on unseen periods of that length (`plain.ranges[].held`). The full reasoning, with
  the evidence for each choice, is in [plans/phase-0.14.md](plans/phase-0.14.md).
- **The futures chart (desktop and web, U4).** Tabs 1D, 1W, 1M, 3M, 1Y and 5Y ask
  `/projection?days=` for one fan of 1, 5, 21, 63, 250 or 1,250 sessions from the live price.
  It shows the replay of the instrument's own days (`bootstrap`). For a single stock those days
  keep their own swings, but their average daily move is set to the home index's (the same
  finding as the long run: one company's past growth can't be told apart from its market's);
  the response names it (`drift_from`). Beyond three months the chart says "Not tested: only N
  separate periods in the history", since ranges are tested only up to 63 sessions. Fans longer
  than 250 days keep every k-th day for drawing.
- **GBM.** Log returns are μ + σZ, with Z ~ N(0,1) and μ, σ the historical daily mean and
  standard deviation.
- **GARCH-t.** rₜ = μ + σₜzₜ, with σ² updated by the fitted GARCH recursion from today's
  conditional variance.
- **Output.**
  - Price quantiles (5, 25, 50, 75, 95%) for every session up to 63.
  - At 5, 21 and 63 sessions: return quantiles, P(gain), P(loss ≥ 10%), and P(drawdown ≥ 10%
    at any point along the path).
- **Live fan (`/api/v1/projection`).** Every projection can be recomputed from a live price (the
  futures chart asks for one from the latest price when an instrument opens). The 10-year daily fit (returns, GARCH) is cached until the
  next daily close. The paths start at the live price. GARCH variance takes today's move so far
  as the shock of the session in progress, σ² = ω + α·e² + β·σ²<sub>next</sub> with
  e = ln(live / last close) − μ, so a sharp morning move widens the GARCH fan at once. The
  bootstrap and GBM fans keep their shape in % terms and move with the price. Approximation:
  the partial-day move counts as a full day's shock, and the session in progress counts as the
  first forecast day. Measured: about 0.8 s for the first fit, then about 17 ms per update
  (local, real data).
- **Caveat.** The drift μ is the historical average, and its standard error is printed next to
  it. The width of the fan is the reliable part; where the centre sits is not.

## Out-of-sample validation

Does any model forecast better than a simple baseline, on days it never saw? This is where models
earn their place. Validation runs when there are at least 600 daily returns.

- **Walk-forward.** The first 500 days are warm-up. After that, every day's 1-day return
  distribution is forecast from earlier data only.
- **Models.**
  - *Historical simulation* (the baseline): empirical quantiles of the last 500 returns.
  - *EWMA-normal*: RiskMetrics, zero mean, λ = 0.94.
  - *GARCH-t*: re-estimated every 63 days on all data so far, and filtered daily in between.
- **Pinball loss.** Mean of (p − 1{y < q})(y − q) over the 1, 5, 25, 50, 75, 95 and 99%
  quantiles. This is a proper scoring rule for quantile forecasts (Gneiting & Raftery 2007).
- **Diebold–Mariano.** Tests the daily loss difference against the baseline, using a Newey–West
  variance (Bartlett lag ⌊4(T/100)^{2/9}⌋) (Diebold & Mariano 1995).
- **VaR backtests at 99% and 95%.** Kupiec's proportion-of-failures LR test (Kupiec 1995) and
  Christoffersen's independence LR test (Christoffersen 1998), each against χ²(1). A level
  passes when neither test rejects at 5%.
- **Interval coverage.** The share of outcomes inside the forecast's central 90% interval.
- **Direction.** The sign of the forecast median against the sign of the outcome, with an exact
  two-sided binomial test against 50%. It is undefined for zero-median models.
- **Verdict.** A model *earns its place* only if its loss is significantly below the baseline's
  (DM, 5%) **and** both VaR levels pass. Being sharper but failing a VaR backtest is reported
  separately, as "don't use its tail numbers".

- **Is the chance of a gain honest? (`chance_of_gain`).** At 5, 21 and 63 sessions, walk
  forward over non-overlapping windows from day 500. At each start, the forecast is the share of
  all earlier windows of that length that gained (what replaying the stock's own history says,
  which is mostly its past average growth). The outcome is whether this window gained. Scored by
  the Brier (1950) score against a coin flip's 0.25, with skill = 1 − Brier/0.25 and a DM test on
  the per-window difference. The UI says "its history said about X%, it actually rose Y%",
  and whether that beats a coin flip. On simulated data with real drift the check finds
  skill; with none, it does not (`chance_check_rewards_real_drift_only`).

Verification: Kupiec, Christoffersen, DM and the binomial p-values match numpy/scipy computations
on fixed sequences. On simulated GARCH-t data, the harness rates GARCH-t as earning its place,
with 90% coverage within 2 points.

## Risk

- **One-day VaR and expected shortfall** at 95% and 99%, shown as positive losses. Losses are
  simple returns, 1 − e^r.
  - **Historical.** Empirical quantile with linear interpolation (numpy's default); ES is the mean
    loss beyond it.
  - **Student t (unconditional).** ν comes from the method of moments, ν = 4 + 6/excess kurtosis.
    ES uses E[T | T < q] = −f(q)/α · (ν+q²)/(ν−1) (McNeil, Frey & Embrechts 2005). Above ν = 200
    the normal distribution is used instead.
  - **GARCH-t (conditional).** The same formula with today's GARCH σ and the fitted ν.
- **Maximum drawdown.** Peak, trough and recovery dates, plus how far the price is below its peak
  today.
- **Sharpe ratio.** Uses a zero risk-free rate, and says so. The standard error is Lo (2002)'s iid
  formula, √((1 + ½SR²)/n), annualised. Sortino uses downside deviation.

## Benchmark exposure

- **Benchmark choice.** An equity is measured against its home-market index, looked up by listing
  suffix. There are 34 exchanges in `crates/gm-integrations/src/markets.rs`, for example
  `.NS`→NIFTY 50, `.T`→Nikkei 225, `.DE`→DAX and `.L`→FTSE 100. Other choices:
  - US listings (no suffix) use the S&P 500.
  - Unknown exchanges use MSCI ACWI, the global market.
  - Indices, FX, futures and crypto are the market themselves, so no benchmark is used.
  - The caller can pass `benchmark=none` or any symbol.
- **Regression.** OLS of the asset's returns on the benchmark's, using common dates only. It
  reports beta and alpha (Jensen 1968) with their standard errors, R², correlation and
  stock-specific volatility.
- **Currency.** When the asset and the benchmark trade in different currencies, the response says
  that beta includes currency moves.

## Comparing instruments (`/api/v1/compare`)
*The route and the Compare screen were removed in 0.39; the maths (`multi.rs`) stays for the physics study and random-matrix cleaning.*


Compares 2–10 instruments on the trading days they all share (at least 120). Every value is
checked against pandas, scikit-learn, numpy and statsmodels on the AAPL, S&P 500 and NIFTY
fixtures.

- **Correlation.** Pearson on daily log returns, Spearman (rank) for robustness to outliers, and
  Pearson on weekly returns (the last common close of each ISO week). Markets in different time
  zones close hours apart, which biases daily correlation down (asynchronous trading, Scholes &
  Williams 1977). For them the UI shows weekly correlation first.
- **Rolling correlation** over a 63-day window, sampled weekly.
- **Covariance.** Ledoit–Wolf (2004) shrinkage toward μ·I, exactly as scikit-learn's
  `ledoit_wolf`.
- **PCA.** Eigenvalues of the correlation matrix (cyclic Jacobi) give the share of variance
  explained by each factor. The first factor is usually "the market".
- **Cointegration.**
  - Engle & Granger (1987): OLS of one log price on the other, then ADF on the residual spread
    (no constant, lag ⌊12·(n/100)^¼⌋). Critical values are MacKinnon (2010) τ_c for two variables,
    at statsmodels `coint`'s sample size of n − 1.
  - Both orderings are tested and the more significant is reported, with its hedge ratio.
  - The spread's OU half-life comes from Δsₜ = a + φsₜ₋₁ (−ln 2 / ln(1+φ)), and its z-score today
    is also reported.
  - **Multiple testing.** k instruments give k(k−1)/2 tests, so about 5% of them pass by chance.
    The findings say how many to expect.
- **Performance.** Total and annual return, volatility, Sharpe and maximum drawdown on the common
  period, each in its own currency. When currencies differ the response says so.

**Plain words on the Compare screen** (`apps/desktop/src/compare.rs`, tested there).
- **Moving together:** a correlation is described with the Evans (1996) verbal scale on |ρ|:
  - ≥ 0.8 very closely; ≥ 0.6 closely; ≥ 0.4 somewhat; ≥ 0.2 loosely;
  - below 0.2 independently;
  - with "in opposite directions" when ρ < 0.
  - Weekly correlations are used when the markets close at different times.
- **Mixing them:** the equal mix's yearly swing is √(wᵀΣw), with w = 1/n and Σ the annualised
  covariance. It is compared with the average of each instrument's own swing.

## Data quality (`/api/v1/bars` and `/analyze`)

Every series is checked for:
- impossible prices (OHLC inconsistency, non-positive values);
- gaps against the home-market index's trading days;
- staleness;
- extreme returns. A robust z above 8 (MAD-based) is flagged, and flagged moves within 3 days of a
  split or dividend are marked as such.

## Signals and advice (`signals`, `advice` in `/api/v1/analyze`)

Buy/Hold/Sell appears only when a rule has worked **on this instrument**, out of sample. Code:
`crates/gm-domain/src/analysis/signals.rs`.

**Data.** Up to 10 years of daily split- and dividend-adjusted closes and volumes (a separate,
cached fetch), because the 3-month horizon needs 30+ separate calls.

**Rules.** Published parameters, never tuned here. Each gives +1 (buy), −1 (sell / stay out) or 0
(no view) at the close of day *t*, from data up to *t* only.

| Rule | Position | Source |
|---|---|---|
| `trend_200d` | +1 if close > 200-day simple average, else −1 | Faber (2007); Moskowitz, Ooi & Pedersen (2012) |
| `momentum_12_1` | sign of ln(P<sub>t−21</sub>/P<sub>t−252</sub>) | Jegadeesh & Titman (1993); Moskowitz et al. (2012) |
| `reversal_5d` | +1 if the 5-day log return is in the bottom 10% of the previous 252 days' 5-day returns, −1 if in the top 10% | Lehmann (1990); Jegadeesh (1990) |
| `rsi_14` | +1 if Wilder's 14-day RSI < 30, −1 if > 70 | Wilder (1978) |
| `volume_spike` | +1 if volume is in the top 10% of the previous 252 days | Gervais, Kaniel & Mingelgrin (2001) |
| `pressure_obv` | +1 if on-balance volume is above its value 20 sessions ago, else −1 | Granville (1963) |

"Top/bottom 10% of the previous year" is calibrated on the instrument's own trailing 252 days.
Volume rules run only when at least 90% of days report volume (indices and FX usually don't).

**Test.** For each rule and horizon *h* ∈ {5, 21, 63} sessions:
1. Regress the *h*-day forward log return on the position: *r*<sub>t→t+h</sub> = *a* + *b*·pos<sub>t</sub>.
   The slope *b* is the timing effect.
2. Forward returns overlap, so the error is MA(*h*−1). Standard errors use equal weights on lags
   1…*h*−1 (Hansen & Hodrick 1980), with Newey–West (1987) as the fallback if that sum is not
   positive. Bartlett (Newey–West) weights understated the variance here: on simulated random walks
   they gave 6.5% false "proven" rules.
3. One-sided p-value (H1: *b* > 0) from Student *t* with *n*<sub>ind</sub> − 1 degrees of freedom,
   where *n*<sub>ind</sub> = (days with a non-zero position) / *h*.
4. Holm (1979) step-down correction across every rule × horizon tested on the instrument (18 with
   volume, 12 without).
5. Hit rate on non-overlapping calls (every *h*-th active day), with a Wilson (1927) 95% interval.

**A rule earns its place** only if all four hold:
- Holm-adjusted p < 0.05;
- *b* ≥ 0.25%, the round-trip cost of an Indian delivery trade: STT 0.1% each side (Finance (No. 2)
  Act 2004, as amended), stamp duty 0.015% on the buy (Indian Stamp Act, 2020 amendment), NSE
  transaction and SEBI fees, GST on fees, and a spread allowance, rounded up;
- *b* > 0 in both halves of the sample;
- *n*<sub>ind</sub> ≥ 30.

**Advice.**
- **Buy:** a proven rule says +1 today and none says −1.
- **Sell / stay out:** the reverse.
- **Hold:** proven rules disagree (`conflict`), none is active today (`proven_but_quiet`), or none
  is proven (`no_evidence`).

The leading rule is the one with the smallest adjusted p. It sets:
- the horizon, and a review date *h* sessions ahead (weekdays, or calendar days when the history
  has weekend dates);
- the confidence: its hit rate, Wilson interval and number of calls;
- the flip level, if the rule has one (the 200-day average).

**Checks.**
- Positions, RSI, OBV and every test statistic match pandas/statsmodels (HAC, uniform kernel) on 5
  years of AAPL to 1e-8.
- A planted ±0.4%/day year-long trend makes the trend rule earn its place.
- 200 seeded fat-tailed random walks with random volume produce a proven rule in ≤ 5% of cases
  (measured: 1.5%).

**Graded against the NIFTY 50 (empirical Bayes, `signals::panel_priors`, `apply_priors`).**
For NIFTY 50 stocks, each rule-and-horizon's effect is pulled toward the panel.
- **Panel prior:** the DerSimonian & Laird (1986) random-effects mean across the 50 stocks, and
  the spread of true effects τ².
- **Design effect:** the 50 estimates share market days, so the panel mean's variance is
  multiplied by 1 + (k − 1)ρ̄ (Kish 1965). ρ̄ is the average correlation of the stocks' daily
  returns over the last 500 common days: 0.25 on 27 Nov 2026, so 50 stocks count as about 3.7.
  Without this, one rule looked certain on a 0.4% ± 1.5% estimate.
- **Chance:** P(true effect > the round-trip cost) under the normal posterior. A rule counts when
  that is at least 80% (owner, 27 Nov 2026) with 30+ separate calls. The hierarchical
  model takes the place of the Holm correction (Gelman, Hill & Yajima 2012).
- **Other instruments** have no panel and keep the strict test.
- **Result (27 Nov 2026):** 1 of 50 stocks has a rule that counts, Power Grid's RSI over a week
  at 85%. That is the same stock the strict test found, so grading didn't loosen the bar,
  in line with the panel evidence that timing rules don't work on these large caps.

**Measured on real data (26 Nov 2026):** 37 instruments were tested. They were 30 large NSE stocks,
NIFTY 50, Reliance, TCS, HDFC Bank, Infosys, AAPL, Bitcoin and the gold ETF. One rule earned its
place on one stock: Power Grid, RSI over a week. Every other instrument got "Hold: no proven edge".
That is the expected result for liquid markets, and it is why calls are rare.

## Plain-language cards and live ranges (retired with the React site, 0.13)

The React site computed a few cards in the browser (`plainLanguage.ts`). With it gone (29 Nov
2026, #171):
- **Moved into the app:** how much to put in (the bad-day limit from Settings / the 95% one-day
  expected shortfall, in "Every number behind it"); today's close range (now `close_range.rs`,
  below); chances in the domain's plain words (natural frequencies until 30 Nov 2026, percentages
  since).
- **Covered by the domain's plain answers since 0.11:** a typical day, a bad day, where it could
  be at 1 day to 3 months (profit or loss after costs, from the instrument's own stretches).
- **Dropped:** relative volume (it assumed volume accrues evenly through the day, which it
  doesn't) and the time-scaled "likely close tomorrow" (the 1-day profit-or-loss row answers it
  from tested stretches).

## News (`/api/v1/news`)

**Sources.** All are matched by the instrument's name, with legal suffixes such as "Limited" or
"Inc." dropped, so some stories are off-topic.
- Google News RSS search, India edition, last 3 days.
- The Economic Times and Mint markets RSS feeds: items whose title or summary contains the name.
- GDELT DOC 2.0 English articles.

Stories are de-duplicated by their first 60 alphanumeric characters of title.

**Reaction to a story.** Code: `crates/gm-domain/src/analysis/news.rs`.
1. Take the close of the last 5-minute bar that had finished when GDELT first saw the story
   (`seen_at`), and the latest close.
   - instrument move *r* = ln(now / before);
   - market move *r*<sub>m</sub>, the same window for the home index;
   - abnormal move = *r* − β·*r*<sub>m</sub>, with β from a year of daily returns.
2. Express time since the story in sessions: bars after it × bar length / session length.
3. *z* = abnormal / (σ·√sessions). σ is the daily volatility the market does not explain
   (idiosyncratic σ from the same regression), or total daily volatility when there is no index.
4. "About 1 in *N* without news": *N* = 1 / (2(1 − Φ(|*z*|))). Below |*z*| = 1.96 the UI calls the
   move ordinary.

This is the market-model abnormal return (MacKinlay 1997), applied intraday.

**How news enters the advice:** see "News reading" (Phase 0.7, #114).

## Track record: has the advice paid off? (`report.track_record`, `analysis/track_record.rs`)

The app's standing advice to a holder is "hold less when it moves more than usual".
- **The rule:** exposure = min(1, √(normal variance / EWMA variance forecast)), the
  volatility-managed rule of Moreira & Muir (2017), never above fully invested.
  - "Normal" is the average squared return over all history so far; the EWMA uses λ = 0.94.
  - Rebalanced weekly; each change pays half a round trip (0.125%).
  - Money not invested earns 7%.
  - Replayed on every instrument's own history, after a year's warm-up.
- **Reported:** growth, volatility, Sharpe over the deposit, worst fall, and the instrument's
  three worst falls (found in the data) with what each did.
- **The live size is the same measure:** EWMA ÷ the history's volatility.
- **Evidence (28 Nov 2026):**
  - *NIFTY 50 index:* worst fall −23% vs −38% just holding, Sharpe 0.22 vs 0.20, growth 10.2% vs
    10.7%. Covid crash: −21% vs −37%.
  - *Single NIFTY 50 stocks:* smaller worst fall in 44 of 49, more money in 10 of 49. That's
    insurance, not extra return (Liu, Tang & Zhou 2019).
  - *Not avoided:* one-day shocks (election day 2024, the April 2025 tariff shock), because the
    rule reacts once the swings have started.

## Short holding periods and day trading

- **Rule horizons.** The six rules are tested at 1, 2, 3, 5, 10, 21 and 63 sessions: 42 tests,
  Holm across all of them, graded with the NIFTY 50 panel. On 28 Nov 2026 no NIFTY 50 stock
  gained a passing rule from the short horizons.
- **Panel study** (`scripts/research/short_horizons.py`, 10 years, delivery cost 0.25%). Long
  trades entered at the close after:
  - a 1-day fall over 2%, or a 5-day fall over 5%;
  - RSI below 30;
  - the price being above its 200-day average;
  - being among the top 10 12-month winners, or the top 10 weekly losers.

  None beat buying the same stocks on a random day at any of 1, 2, 3, 5, 10 or 21 sessions;
  every "vs random" t is below 2, apart from significantly negative ones. Trades held 10–21 days
  made money only from the market's general rise.
- **Day trading** (`scripts/research/day_trading_5min.py`).
  - *Daily bars:* fading opening gaps of more than 1% looked profitable over 10 years (about
    +0.2% a day after a 0.06% round trip). But Yahoo's daily "open" for NSE differs from the
    first 5-minute open by a median 0.13% (90th percentile 0.47%), as big as the effect, so
    those results are unreliable.
  - *5-minute bars (60 days), entering at 09:20:* buying a gap down earned +0.32% a day (t 1.9,
    47 days), and shorting a gap up lost 0.30%.
  - *Intraday momentum* (first half hour predicting the last; Gao, Han, Li & Zhou 2018) lost
    0.05% a day (t −3.4).
  - *Conclusion:* no tested day-trading edge, so no intraday call. From 28 Nov 2026 the app keeps
    each trading day's 1-minute bars for the NIFTY 50 and NIFTY (`intraday/<date>.jsonl` on the
    volume) to test the gap-down pattern on enough days.

## Penny shares and multibaggers (0.25: `bin/multibagger`; the view was removed in 0.28)
**The study.**
- **Data:** NSE's daily files from 2015, every EQ listing including the delisted (no
  survivorship bias). Prices are chained from each day's close over its previous close, so splits
  and bonuses aren't moves (dividends are left out).
- **Starts:** each listing on the first session of each month, 2016 to 3 years before the data
  ends, if it traded ₹10 lakh on a typical day of the previous 20 and has a year of history
  (107,252 starts).
- **Outcomes:**
  - the best multiple within 1 and 3 years (a peak nobody sells at exactly);
  - the multiple after 3 years, or at the last trade if it stopped trading;
  - lost 80% or more, or stopped trading.
- **Features known at the start:**
  - price;
  - the year's return to a month ago, and the last month's;
  - swings (annualised standard deviation of daily log returns);
  - fall from the 2-year high, and nearness to the 52-week high;
  - traded-value surge (20-day average over the year's median);
  - 6-month tightness (range over swings);
  - liquidity.
- **Separation:** every link was measured on 2016–19 starts, and rules fixed there were judged on
  2020–23 starts.

**Results.**
- **How often:**
  - under ₹10: 4.0% touched 10× within 3 years, 1.7% ended 10×, 37.3% were wiped out;
  - ₹10–20: 1.7%, 1.0% and 21.3%;
  - ₹100 and more: 0.7%, 0.2% and 10.0%.
- **A multibagger score** (the sum of each feature's quintile, in its 2016–19 direction) failed
  in 2020–23. Its top 20 a month:
  - touched 10× 2.7% of the time, against 4.0% for every penny share;
  - were wiped out 40.7%, against 22.3%;
  - ended at a median 1.34×, against 1.82×.
- **The safer list** (fixed on 2016–19; constants in `penny.rs` until 0.28, now `potential.rs`): price ≥ ₹5.20, swings under
  62% a year, not 76% or more under the 2-year high. In 2020–23: wiped out 12.8% (against 22.3%),
  median 1.95× (against 1.82×), touched 10× 3.6% (against 4.0%).
- **The small-cap window:**
  - **Measure:** NIFTY Smallcap 100 at least 30% under its 2-year high, from NSE's daily index
    file.
  - **Penny shares bought then:** median 1.44× in 2016–19 (against 0.47× within 10% of the
    high) and 2.52× in 2020–23 (against 1.90×).
  - **Baskets of 20 safer shares bought the same month** (200 random baskets a month): median
    1.78× and 4.18×, with 0.1% and 0% of baskets losing money. At other times in 2016–19, 56% of
    baskets lost money.
  - **Caveat:** the window months come from few crashes (2018–19 and 2020), so this is a lean.

**What the app did (0.25–0.27).** Explore's "Penny shares" view listed every tradeable penny
share with the safer list first and recommended baskets of 20. **Removed in 0.28:** price alone
can't find a multibagger (the score test above failed), and a low price says nothing about
potential. The business rule in "Possible multibaggers (0.28)" replaced it, in Experimental.

## Chart tools (0.24, `indicators.rs`)
These are drawing tools on the Instrument chart. None drives a call: none has a CHART-TO-QUANT
entry that earned one. Parameters are in CONSTANTS.
- **Averages:** simple (`sma_series`) or exponential (`ema_series`, seeded with the first simple
  mean) for 5, 10, 20, 50 and 200 days.
- **RSI:** Wilder's 14-bar RSI at every bar (`rsi_series`); its last value equals the one-shot
  `rsi`.
- **MACD:** the 12-bar EMA minus the 26-bar, its 9-bar EMA signal, and the gap between them as
  bars.
- **Bollinger bands:** the 20-bar average ± 2 population standard deviations of those closes.
- **VWAP:** Σ(typical price × volume) / Σ volume within each session, where the typical price is
  (high + low + close) / 3.
- **Support and resistance:** swing lows and highs (the extreme of 5 bars each side). Up to 2 of
  each are drawn: the nearest under and over the latest price.
- **Find consolidation:**
  - From each bar, take the longest run whose whole range stays within 1.5 × the 14-bar average
    true range before it; keep it when it is 5 or more bars, with no overlaps.
  - A random walk's 5-bar range is about 2.7 ATR, so 1.5 is tight, and a steady trend of half an
    ATR a day breaks it (tested).
  - The latest box says whether a close above its high would break out, or whether the price has
    already left it.

## The lean, re-tested; Sell now; news only holds back (0.26, `bin/lean_study`)
**The study.**
- **Universe:** at each date, the NSE shares that traded ₹1 crore on a typical day of the 20
  before it, so there is no survivorship from today's list.
- **Starts:** the first session of each month from 2016.
- **Outcomes:** crashes and delistings kept; a share that stops trading ends at its last trade.
- **Score:** each result after 0.25% costs, measured against the average eligible share that
  day; t is over months.

| Group | Over the average share, a month | t | 2016–20 | 2021–26 |
|---|---|---|---|---|
| The lean's Buy now (rising and calm) | +0.84% | 2.9 | +1.27% | +0.48% |
| Rising, any swings | +0.38% | 2.7 | +0.41% | +0.36% |
| Rising but stormy or after a fall | +0.24% | 1.3 | +0.30% | +0.20% |
| Calm (alone) | +0.27% | 1.6 | +0.52% | +0.06% |
| A big fall this month (alone) | −0.45% | −3.1 | −0.53% | −0.38% |
| The lean's Avoid (falling) | −1.00% | −5.6 | −0.67% | −1.27% |

These are the 0.27 figures, after unadjusted splits and bonuses stopped counting as moves
(`quality::real_move`); before, Buy now read +0.55% (t 2.2) and Avoid −0.71% (t −4.7).

- **Calm earns its place:** rising and calm beat rising and stormy. The calm test stays.
- **Avoid is the strongest finding:** shares the lean avoids lagged the average share by 1.00% a
  month.

**Sell now** (`lean::sell_now`) is two tested signals; the stop recomputed from each day's close
is gone.
- **Urgent:** a fall of 2 or more usual days in one session while under the 200-day average.
  Such shares lagged the average share by 1.12% over 5 sessions (t −6.1) and 2.19% over 21
  (t −6.1), in both halves.
- **Sell now:** 10% or more under the highest close of the last 21 sessions. Such shares lagged
  by 0.73% over 21 sessions (t −4.6), in both halves.

**News only holds back.** On NSE, published news predicted nothing after its day, and
news-driven Buy nows have no record. So news can turn a share to Wait, never to Buy now.
- A share's market-news ties count only when it moves with the asset (same sign).
- Overnight moves in copper, crude, the rupee or Wall Street count only before NSE opens: after
  09:15 the open has priced them in.

**The day trade needs a market-wide gap-down:** see "Day trades" (breadth 30%).

## Possible multibaggers (0.28, `bin/potential`, Experimental)
Business numbers, not price: the rule and its first test are in `docs/CHART-TO-QUANT.md` §15
(step 7), with the constants in `docs/CONSTANTS.md`.
- **Data:** Yahoo's yearly statements (revenue, net income, free cash flow, debt, equity, shares)
  and adjusted daily closes. A year counts only 90 days after it ends. Worth = price × shares.
- **Universe:** NSE shares that traded ₹1 crore on the last day of NSE's files (1,548), and the
  S&P SmallCap 600 (604) from Wikipedia's list. "Every small company" is those with both years'
  statements before the start and worth under the size line then.
- **Survivorship:** companies Yahoo no longer lists are missing from both groups.
- **Result (1 Jul 2024 to 10 Dec 2026):** 2 NSE and 1 US company passed; too few to say
  anything. The app lists today's passes (4 on NSE, none in the US on 10 Dec) under
  Experimental, as research, never as a call.
- **Yahoo revenue (found here, 11 Dec 2026):** Yahoo now returns `TotalRevenue` empty and serves
  sales as `OperatingRevenue`. The parser takes the second when the first is missing, which also
  restored sales in the company checks on Instrument.

## Multi-timeframe structure (0.30, `analysis/structure.rs`, `bin/structure`, `gm-api/src/structure.rs`)
**The method** is a trader's, described to the owner on 12 Dec 2026:
- the higher timeframe's trend and its supply and demand zones;
- a lower-timeframe break of structure after a zone touch;
- the stop at the structure;
- 1:2 to 1:4 targets, half out at 1:1.

**The rules** were fixed as exact definitions in CHART-TO-QUANT §21 before testing (commit
`f786ec5`).

**The test:**
- Yahoo's bars: 2 years of hourly, 60 days of 5-minute;
- three pairs: daily→1h, 4h→15m, 1h→5m;
- NSE's 300 most traded, the S&P 500, six currency pairs, gold and silver;
- each market's costs;
- a placebo of random entries in the same higher-timeframe trend with the same stops and exits;
- t ≥ 3 over months, both halves, beating the placebo, a deflated Sharpe ≥ 0.95 across the 72
  variants.

**Result:** none passed. Currencies lost about their costs on every pair. NSE lost on every
pair. US 4h→15m and metals daily→1h were slightly positive but within chance. Details in
CHART-TO-QUANT §21.

**Live** (every 5 minutes):
- the same rules on today's bars, for the 30 most traded NSE and US shares, the pairs, and gold
  and silver;
- the daily→1h and 1h→5m reads, each with trend, live zones and today's setup (entry, stop,
  1:2 and 1:3 targets, result so far);
- 1h→5m setups are scored after their session into `structure.jsonl` (1:2, half at 1:1);
- `/api/v1/structure`.

**Research sources considered:**
- Dukascopy's free history host could not be reached from the build machine's network, so
  multi-year minute history waits for an OANDA practice token.
- Zerodha's free API has no market data (₹500 a month with history).
- MT5 needs a Windows terminal and a broker.

## Intraday signals: NSE, US and currencies (0.29, `analysis/intraday.rs`, `bin/intraday`, `gm-api/src/intraday.rs`)
**The test** (CHART-TO-QUANT §20):
- opening-range breakouts (15 and 30 minutes) and the VWAP pullback, long and short;
- Yahoo's 5-minute bars, the last 60 sessions;
- per-market costs;
- t ≥ 3 over days and positive in both halves.

None of the 18 passed, and the currency rules lost reliably after costs.

**Live** (every 5 minutes while each market trades):
- the same rules on today's closed 5-minute bars, for NSE's 30 most traded shares, the 30 most
  traded S&P 500 shares and the seven pairs (09:00–17:00 IST);
- each signal shows its entry, stop and exit minute, and its result so far after costs;
- when a session ends, its trades are appended to `intraday.jsonl` on the data volume;
- `/api/v1/intraday_signals` reports the live record by market, rule and side beside the test.

The screen opens with SEBI's figures (R77, R78).

## Penny shares with potential, NSE and US (0.29, `analysis/potential.rs`, `bin/penny`, `penny.rs`)
The rule is in CHART-TO-QUANT §15 step 8, written before the test. It has three parts:
- **Price:** penny shares by price and trading.
- **The business turning up:**
  - sales up 20% or more;
  - profitable over the last year, so a turnaround counts;
  - debt at most equity;
  - operating cash flow positive.
- **The 0.25 safer limits.**

**Inputs** (`penny::business_of`):
- the last 4 quarters against the 4 before when Yahoo has 8 in a row, otherwise the last two
  years;
- every period counted 90 days after it ends;
- lenders left out (no current assets).

**Test** (`bin/penny`):
- **Starts:** 1 Jul 2024 and 1 Jan 2025, every tradeable penny share with statements, followed to
  today.
- **Where the prices come from:**
  - NSE from its own files, so crashes and delistings stay in;
  - the US from Yahoo for today's NYSE and NASDAQ listings, so US losses are understated.
- **Results:** below.

**Result (11 Dec 2026)**, the median multiple to date and the share that lost half or more:

| Market | Start | Every penny share with statements | Passing the rule |
|---|---|---|---|
| NSE | 1 Jul 2024 | 146: 0.61×, 34% lost half | 6: 0.56×, 50% |
| NSE | 1 Jan 2025 | 161: 0.58×, 34% | 6: 0.49×, 67% |
| NYSE | 1 Jul 2024 | 131: 1.05×, 21% | 1: 1.46× |
| NYSE | 1 Jan 2025 | 156: 0.89×, 26% | 2: 1.19× |
| NASDAQ | 1 Jul 2024 | 350: 0.94×, 31% | 5: 1.13×, 40% |
| NASDAQ | 1 Jan 2025 | 451: 0.70×, 39% | 4: 1.35×, 0% |

Not proven anywhere. On NSE the rule's picks did worse than the average penny share. In the US
they did a little better, but on 1–5 shares.

**Kept fresh** (0.29, owner: nothing may rely on old data):
- **The job runs on its own:** every 12 hours, from today's prices (NSE store, US boards) and
  statements at most a day old.
- **After a restart:** the saved list is used only if it is under 12 hours old. Otherwise the
  check runs as soon as prices are loaded.
- **A run that falls short** (no prices yet, or Yahoo failing for half the shares) never
  replaces a good list. It is retried in 15 minutes and noted.
- **Lists over 24 hours old** are flagged "out of date" on screen and in "Is it working?".
- **The studies' "passing now" lists are no longer served:** every "now" list is the live
  check, including the multibagger rule's (`penny::multibagger`, the 0.28 rule now shared with
  `bin/potential`).

**Live** (`penny::build`, every 12 hours):
- every tradeable penny share on NSE (the exchange store), NYSE and NASDAQ (the boards) is
  checked with its latest statements;
- Explore → Penny shares lists them, passing first, each saying why not;
- Experimental names those that pass;
- the US boards' traded value is the year's median, not 20 sessions (the boards keep only that).

## The momentum list in the US; the NYSE and NASDAQ boards (0.29)
**The test** (`bin/lean_study`, `momentum.md`): each month, the top tenth of eligible shares
by 12-1 momentum against the average eligible share, t over months.

| Market | Months | Over the average share | 2016–20 | 2021–26 |
|---|---|---|---|---|
| NSE (liquid shares) | 130 | +0.70% a month (t 2.9) | +0.64% (t 1.6) | +0.75% (t 2.5) |
| US (today's S&P 500) | 107 | +0.82% a month (t 1.7) | +0.61% (t 1.2) | +0.92% (t 1.4) |

- **NSE** reproduces the 0.26 result (+0.71%, t 3.6 on the earlier sample), which checks the
  code.
- **The US** is positive in both halves but within chance, so the US list says "a list, not a
  proven edge".
- **The boards:** Explore's NYSE and NASDAQ boards hold every listed common stock (Nasdaq
  Trader's directory), screened like the other boards on five years of Yahoo bars:
  - safety checks;
  - the momentum list;
  - each row's lights as facts (`boards::lights`), with no Buy now / Avoid.
- **Survivorship:** shares that left the exchange are missing (Yahoo drops them).

## Buy now in a falling market; the lean in the session (0.29, `bin/lean_study`)
The owner saw Explore saying Buy now while NIFTY fell. Tested before changing anything: Buy now
months on NSE since 2016, absolute money after costs, by NIFTY's state at the month start
(`target/lean_study/market_state.md`):

| Buy now, when | Share-months | Months | Rose after costs | Month after costs | t |
|---|---|---|---|---|---|
| NIFTY above its 200-day average | 30,097 | 97 | 51.8% | +1.73% | 3.2 |
| NIFTY under its 200-day average | 4,816 | 33 | 45.3% | +2.69% | 1.3 |
| NIFTY down 3% or more in 5 sessions | 330 | 3 | 25.8% | −12.11% | −1.5 |

- **Under the average,** fewer rose but the average was higher (rebounds), so it gives no reason
  to hold Buy now back. Three months after a sharp fall are too few to judge.
- **So the leans don't change with the market.** Explore's header says where NIFTY stands
  (`market_today`), with this result.
- **What did change:** in the session each row's lean is the same rule with today's live price
  as the latest close (`exchange::leans_of`, `live_at`), so a share that breaks its 200-day
  average or has one of its worst days today shows it. Before, it waited for the evening's file.

## The lean re-run on fresh files, with t for each part (0.33, `validate` workflow)
NSE's files to 14 Dec 2026 (2,961 sessions from 2015, downloaded afresh on GitHub's runners), ETFs
left out by NSE's name as well as the symbol (453 listings):

| Record | Whole period | 2016–20 | 2021–26 | Last 36 months |
|---|---|---|---|---|
| Buy now against the average share | +0.84% (t 2.9) | +1.27% (t 2.1) | +0.49% (t 3.4) | +0.45% (t 1.8) |
| Avoid against the average share | −1.00% (t −5.6) | −0.67% (t −2.5) | −1.27% (t −5.5) | −0.81% (t −3.0) |

- **The quoted numbers reproduce** to the second decimal.
- **Buy now is the smaller, less certain finding.** Its edge since 2021 is about half its
  2016–20 edge. Over the last three years it is +0.45% a month with t 1.8, under the usual bar.
  With the dozen groups tried in this study, Harvey, Liu and Zhu (2016) ask for t of about 3 or
  more, and Buy now's 2.9 sits just under it. Avoid's −5.6 clears it in every part.
- **It is the known momentum and low-volatility premia.** The plain top tenth by 12-1 momentum
  beats the average share by +0.69% a month (t 2.9). Both premia are documented on Indian shares
  [R93], and on the NSE 500 low volatility with a momentum filter did better than either [R94],
  which is the lean's Buy now. Harvey, Liu and Zhu is [R42].
- **One trade is a coin toss:** 50.8% of Buy-now share-months rose after costs. The edge is in
  the average, so it needs a basket.
- The workflow re-runs this every Saturday and fails when either record stops holding
  (`bin/claims`).

## The lean in the US (0.28, `bin/lean_study --market us`)
The same test on today's S&P 500 members (503 with bars), Yahoo's adjusted daily closes from
December 2016 to December 2026, the first session of each month, against the average member.
- **Buy now (rising and calm):** −0.00% a month over the average share (t 0.0; 19,840
  share-months). Avoid: −0.08% (t −0.4). No vote of the lean separates anything (all |t| < 1).
- **Urgent sell** (a fall of twice the usual day under the 200-day average): +0.04% over 21
  sessions (t 0.2), so nothing.
- **Trailing sell** (10% under the month's high): the wrong way round. Those shares *beat* the
  average by 0.87% over 21 sessions (t 3.4), more in 2016–20 (+1.51%) than in 2021–26 (+0.53%):
  large US shares bounced back after a dip.
- **Survivorship:** only today's members, so shares that fell out of the index are missing. The
  benchmark is the same members, which takes most of that out of the gaps, not all.
- **What the app does:** a US share's Maths side says the lean was tested there and showed no
  edge (rung `tested-none`). Sell now stays NSE-only. The lean's lights are still shown, as
  facts, not as advice.

## Sell now (0.24, `lean::sell_now`)
- A holding is **Sell now** when its price is at or under the lean's stop (`lean::stop_for`: the
  200-day average, or 4% under the price), or when today's news turned its lean to Avoid.
- The price is live: the stream's last trade, checked every 2 seconds on Today and every 2
  minutes in the brief.
- The stop is the one the lean's trade was tested with (`TradeRecord::with_stop`). Selling there
  is what a broker's stop-loss (GTT) order does the moment it trades, so the app says "now", not
  "at the close".
- Each alert quotes the record: the worst 5% of such trades with the stop against holding.

## Every market, by what it is (0.27, `why.rs`, `bin/trend_study`)
- **NSE and BSE shares:** five sides from NSE's files. A BSE listing is read as its NSE twin.
- **Shares on other markets:**
  - the lean's votes from Yahoo's 10 years of bars, marked "not tested on this market";
  - its home index's trend;
  - the company and its business, with its own numbers only (no peers read there).
- **Currencies, metals, energy and coins:** no company, earnings or (for currencies) volume, so
  their own logic:
  - **Trend:** tested in `bin/trend_study` on Yahoo's last 10 years of daily bars: 10 currency
    pairs, 5 metals, 3 energy futures and 2 coins. Two rules, the year's move and the 200-day
    average, were scored by next month's move when up against when down, pooled by month.
  - **The study's result:** no class passed.

    | Class | Gap (12 months) | t |
    |---|---|---|
    | Currencies | +0.00% | 0.0 |
    | Metals | −0.38% | −0.5 |
    | Energy | −2.00% | −0.7 |
    | Crypto | +0.41% | 0.1 |

    The 200-day rule did no better.
  - **Drivers:** what usually moves it (rates, crude, the dollar), with today's dollar index.
  - **How to hold it:** the Indian route from `asset.rs`.
  - **The verdict:** "no tested edge either way; hold it only for a purpose".
- **Sell now** quotes NSE's record on NSE and BSE shares only. Elsewhere it says the rule was
  tested on NSE, not on that market.

## The business against its industry (0.27, `analysis/business.rs`, `company.rs`)
- **Numbers (Yahoo's latest):**
  - EBITDA margin (how much of its sales it keeps);
  - sales growth over a year (demand);
  - return on equity;
  - profit margin and free cash flow (does profit turn into cash);
  - EV/EBITDA (what the market already pays).
- **Its industry:**
  - Yahoo's industry key, with the median of every other NSE company in it.
  - A background sweep reads every screened NSE company, one every 4 s, and rereads each after a
    week. Any page opened or suggestion made adds its company too.
  - With fewer than 5 companies in the industry, no comparison is made.
- **Reasons:**
  - **Margin or return on equity:** 5 points or more above or below the median.
  - **Sales growth:** 10 points or more faster ("demand is growing faster than its peers'") or
    slower.
  - **EV/EBITDA:** 2× the median or more ("much is already in the price") or 0.7× or less.
  - **Cash:** profit that isn't turning into cash.
- **The rung:** reasons only, not tested, so they never make a share Buy now. They are the fifth
  side of Why, beside the maths, the news, the market and the company's announcements.
- **What it does** comes from the company's own description, worded by Gemini through
  `/api/v1/explain`: every number checked against the facts, with the description's first two
  sentences as the fallback. Market-size figures are not given, because there is no free, citable
  source for them.

## A few days, a month or 3 years (0.27, `plain::horizons`, `bin/long_hold`)
- **A few days and a month:** the share's own past stretches of 5 and 21 sessions, in rupees for
  the amount entered, after costs:
  - the most likely result, the typical one, the 90% range and the chance of a profit;
  - a few days is "not worth it" under a 45% chance of a profit, otherwise "a coin toss" (no
    short-term rule passed on NSE);
  - a month takes its verdict from the lean.
- **3 years, from the long-hold study:**
  - **Data:** every month's start from 2016 on NSE's files, liquid shares only, delisted shares
    kept and sold at their last trade, after costs.
  - **Question:** what did ₹1 lakh in one share do against the NIFTY 50 index fund (NIFTYBEES)
    bought the same day?
  - **Rules, fixed in advance:** any share; the 10% that rose most; the lean's Buy now; the 30%
    that swing least.
  - **The bar:** t ≥ 2.5 over start years and a positive gap in both halves.
- **Result for 3 years:**
  - A typical share turned ₹1 lakh into ₹1.30 lakh; the index fund, ₹1.46 lakh.
  - A share beat the fund 43% of the time and lost money 35% of the time; the worst 5% ended at
    ₹29k.
  - No rule passed. Their average gaps are negative before 2020 and positive after: that is the
    2020–23 small-cap boom, not an edge.
- **What the app says:** "the index fund has done better", with these rupee numbers, never as a
  bare verdict.

## Splits and bonuses NSE didn't adjust (0.27, `quality::real_move`)
- **The problem:** NSE's daily files usually adjust the previous close for a split or bonus, but
  about 1,100 days since 2015 don't. They are mostly 1:1 bonuses (÷2) and 1:5 or 1:10 splits, plus
  a few bad prints. Chained as moves, they read as 50–90% crashes or jumps.
- **The rule:** a close more than about +50% or −33% from the previous close (|log return| >
  0.405) is not a move. NSE's price bands cap most shares at 20% a day.
- **Where it applies:** the exchange store, which rescales the bars before such a day, and every
  study.
- **What it changed:**

  | Finding | Before | After |
  |---|---|---|
  | Lean, Buy now | +0.55% a month (t 2.2) | +0.84% (t 2.9) |
  | Lean, Avoid | −0.71% (t −4.7) | −1.00% (t −5.6) |
  | Momentum's monthly edge | +0.48% (t 2.4), under the bar | +0.71% (t 3.6), passes |

  Two more chart warnings held up. The penny and day-trade figures moved slightly.

## The most probable result (0.27, `plain::most_likely`)
- **The most probable value** of a result after costs is the peak of a Gaussian kernel density
  over its 1st–99th percentiles.
  - Each percentile is an equal share of outcomes.
  - Bandwidth by Silverman's rule of thumb: 0.9 · min(sd, IQR/1.34) · n^(−1/5).
  - The density is read on 200 points.
- **It is shown beside the median ("typical")** because for a skewed result the two differ: the
  peak sits below the median when big gains are possible.
- **Separate past periods** = stretches ÷ days held, because the stretches overlap.

## Charts vs maths (0.26, `indicators::chart_signals`, `bin/chart_vs_maths`)
- **Signals:** 29 common chart signals, found with only the bars up to each day.
- **Prices:** chained from NSE's previous close (splits and bonuses are not moves); the day's
  high and low are scaled the same way.
- **Universe, point in time:** shares (no ETFs) that traded ₹1 crore or more on an average day
  of the 20 sessions before.
- **Edge:** the return after the signal minus the average liquid share's, bought the same day,
  held 1, 5 or 21 sessions, averaged by month so a crash month counts once.
- **Missing holds:** a share that stops trading inside the hold is left out, because in the
  daily files a rename looks like a failure.
- **The bar:**
  - |t| ≥ 3.45 from monthly means (Bonferroni over 90 tests);
  - the same sign in both halves;
  - an edge above the 0.25% cost.
- **The maths** (the top 10% by 12-1 momentum, every day) is scored the same way.
- **Results:** in CHART-TO-QUANT §16.

## Today's chance of closing up (0.26, `close_range::chance_up_today`, `bin/close_odds`)
- **Formula:** chance = Φ(ln(price now / yesterday's close) / (σ_oc × √(variance left) × k)).
  - The variance still to come in the session is the fitted profile of "Today's close range".
  - σ_oc is the share's usual open-to-close move over 250 sessions.
  - k = `CLOSE_ODDS_SPREAD`.
- **The check:** Yahoo's 5-minute bars for the 300 most traded NSE shares, about 55 sessions, at
  10:00, 12:00 and 14:00, against whether NSE's official close ended above yesterday's.
- **With k = 1** (a pure random walk) it beat a coin and "it stays as now" by the Brier score
  (0.159, 0.120 and 0.085, against 0.25 for a coin and 0.223, 0.164 and 0.107 for "stays as
  now") but was too modest: it said 70–80% when 84.8% closed up.
- **k = 0.61,** fitted on the sessions before 21 Oct 2026, made the later sessions calibrated:
  - said 20–30%: 27.1% closed up;
  - said 50–60%: 58.2%;
  - said 70–80%: 74.4%;
  - said 80–90%: 84.7%.

  The test-half Brier score was 0.117 against 0.120 at k = 1. NSE's close is an average of the
  last half hour, which smooths the end of the day.

## Why, from four sides (0.26, `gm-api/src/why.rs`)
- **The sides:**
  - **Maths:** the lean and its NSE record (Buy now +0.84% a month, Avoid −1.00%).
  - **News:** a story moving the lean today.
  - **Market:** NIFTY 50 against its 200-day average, and small caps against their 2-year high.
  - **Company:** its strongest reason or red flag.
- **The verdict follows the maths.** A company red flag holds a Buy now back as Wait, and so
  does news against it. Neither can make a share Buy now on its own.
- **Buy today** uses the same sides.

## Buy today (0.26, `gm-api/src/suggest.rs`)
- **Candidates:** every NSE share that passes the safety checks (no ETFs) and whose lean is Buy
  now, with today's news applied.
- **Ranking:** the year's rise to a month ago (12-1 momentum, the ranking `MOMENTUM_EVIDENCE`
  backs).
- **The company side:** the top 16 are read through `company::read`. A share with a red flag is
  held back; for the rest, the strongest reason is shown.
- **Banks, lenders and insurers** (Yahoo sector "Financial Services") are spared the debt rules.
- **The sides:**
  - **Maths:** the lean and its NSE record, +0.84% a month over the average share, t 2.9.
  - **News:** a driver against it, if any.
  - **Market:** NIFTY 50 against its 200-day average, and the small caps against their 2-year
    high.
  - **Company:** its strongest reason or red flag.
- **The rung:** a lean, not a proven edge; the company and news sides are untested reasons.

## What the company says (0.26, `analysis/company_view.rs`, `/api/v1/company`)
**Announcements.**
- Every item of NSE's announcements feed is kept as it arrives, on the volume
  (`company_events.jsonl`). The feed itself holds about 10 hours.
- The symbol is the PDF's file-name prefix; the subject follows "|SUBJECT:"; fund NAV notices
  are left out.
- `classify` types each one and gives its usual direction:
  - orders: up;
  - an auditor or director resigning: down;
  - a pledge created: down; released: up;
  - a rating upgraded: up; downgraded: down;
  - results, acquisitions and exchange queries: depends on the details, so neutral.

**Numbers.** From Yahoo:
- the quoteSummary year-on-year sales and profit growth, profit margin, debt to equity and
  insider holding;
- the debt change from the annual statements.

**The view (rules, not a tested edge):**
- **Reasons:** profit up or down 30%+ on a year; sales up or down 20%+; debt falling 20%+;
  insider trades in the last 90 days; and the share's announcements.
- **Red flags:**
  - a loss;
  - debt over 1.5× equity;
  - debt up 30%+ when it is already half of equity or more (a jump from a tiny base is only
    noted);
  - an auditor or director resigning, a pledge created, a downgrade.
- **Direction:** down when there is any red flag, otherwise the side with more reasons.

**How it is used.** A company reason can hold a share back but never makes it Buy now on its
own.

## Day trades (0.24: `bin/day_trade`, `analysis/day_trade.rs`, `/api/v1/daytrade`)

**The study.**
- **Data:** NSE's daily files, 2015 to 2 Dec 2026: every listing that traded ₹10 crore or more on
  a typical day of the previous 20, at ₹50 or more, with no ETFs.
- **Rules:** thirteen, each known at 09:15 (gaps, yesterday's move and range, NIFTY's gap).
- **The trade:** in at the open, out at the close. A stop (none, 1%, 2%) is hit when the day's
  low (or high, for a short) reaches it. Costs are `EQUITY_INTRADAY` (0.126%).
- **The pass bar:** t ≥ 3 with days clustered, and a positive average in 2015–20, 2021–26 and
  2025–26.
- **Results at NSE's official open:**
  - buying shares that opened 2% or more lower: +0.5% to +0.8% a trade (t 4.7–9.4);
  - shorting shares that opened 1–2% higher: +0.2% to +0.4%;
  - every other rule lost. Buying at the open every day lost 0.28% (t −13).

**At a price you could get.** The official open is the pre-open auction price. The same rules
were run on Yahoo's bars for the 300 most traded shares (`day_trade intraday [1h]`), keeping only
days whose last bar is within 1% of the official close (Yahoo adjusts past bars for splits):

| Opened 2% or more lower, buy | Trades | Average | t, by day |
|---|---|---|---|
| Official open (2 years, hourly bars) | 2,795 | +0.96% | −0.2 |
| 09:15 first trade (2 years) | 2,795 | +0.67% | −1.5 |
| 10:15 (2 years) | 2,795 | +0.14% | −5.0 |
| 09:20, 1% stop (55 sessions, 5-minute bars) | 270 | +0.17% | 0.9 |

- **Market-wide gap-downs.** The pooled average is positive, but the day-clustered t isn't: the
  buy wins on days when many shares gap down together, and a share falling alone on its own news
  keeps falling.
- **Shorts.** Shorting gap-ups lost at every gettable entry (e.g. −0.21% at the first trade).
- **The skew of the open.** Over the same 57 sessions, buying every share at the official open
  lost 0.33% a day, against 0.14% at the first trade: the open is about 0.2% skewed for shares
  too, not only for ETFs.
- **Conclusion:** no day trade is proven. The gap-down buy at 09:20 with a 1% stop is the
  best-supported one. It is offered as a lean, recorded and scored.

**What the app does.**
- **The scan.** At 09:21 IST the 150 most traded NSE shares that pass the safety checks are read
  on Yahoo's 1-minute bars. Yesterday's close is Yahoo's previous close, which allows for a split
  or bonus that day.
- **A pick** is a share whose first trade is 2% or more below that close. It is bought at 09:20's
  price (the 09:19 minute's close), with a stop 1% under, and sold at the 15:19 minute's close.
  It is sized so the stop loses `sizing::RISK_NORMAL` of ₹10 lakh.
- **During the day** each pick is followed on the same bars. It is stopped the first minute a low
  reaches the stop.
- **After 15:31** each pick's final result is appended to `day_trades.jsonl`. The card quotes that
  record beside the study's.

## Today's close range (`analysis/close_range.rs`, `/quote` → `close_range`)

- **Formula:** price × exp(± b(t) · σ<sub>oc</sub> · √V(t)).
  - σ<sub>oc</sub> is the standard deviation of daily open-to-close log moves over the last
    250 sessions.
  - V(t) is the share of a day's open-to-close variance still to come at minute t since the open.
  - b(t) is the symmetric band that held 90% of closes.
- **Fitting:** V and b were fitted on 50 NIFTY 50 stocks × 60 days of 5-minute bars
  (31 Aug–27 Nov 2026). Variance is U-shaped: 18% falls in the first half hour and 15% in the
  last, so at 15:00 about 19% of it is still to come with 8% of the time left.
- **Checked out of sample:** fitted on the first 30 days, it held 88.8% of closes on the last 30
  (target 90%). The time-based range it replaces (daily quantiles × √(time left)) held 94%: too
  wide midday, 89% at 15:00.
- **Other markets:** the NSE profile is applied by share of the session; intraday U-shapes are
  typical of equity markets (Wood, McInish & Ord 1985).

## Long run against a fixed deposit (`report.long_run`, `analysis/long_run.rs`)

The decision most people face is "should this money be here or in an FD?", not "can I time it?".
A panel test on the NIFTY 50 (10 years, 105 monthly rebalances) found no timing edge: momentum,
low volatility, reversals, 52-week highs and the pooled 200-day trend are all insignificant.
- **Distribution.** At 1, 3 and 5 years the total log return is computed two ways.
  - *Resampled:* a stationary bootstrap of the de-meaned daily returns (block length from
    Politis & White 2004 on the returns), 2,000 paths. Each path adds a growth rate drawn from
    N(drift, se²), because ten years pin an average down only to about ±σ/√10.
  - *As it happened:* every overlapping past window, with how many separate periods there are.
    NIFTY's "88%" 3-year windows rest on only 3 separate periods; resampled, it's
    about 65–70%.
  - With fewer than 3 separate 3-year periods (`plain::MIN_PERIODS`), the 3+ year answer is
    "Too little history to tell" (#246; the brief's "Invest in" section went in 0.40). With 2
    periods, both beating an FD happens 25% of the time by chance alone.
- **Growth for single stocks is their market's.** Fitted on the NIFTY 50, 2016–2026: the
  spread of the stocks' 10-year average returns (8% a year) is smaller than sampling noise alone
  (10% a year), so the data can't tell their true growth apart (method-of-moments τ̂ = 0). The
  group average (16%) is inflated by survivorship (today's members are past winners), so the
  home index's growth and its uncertainty are used: NIFTY for India, the S&P 500 for the US. The
  stock's own swings are kept. Indices, funds, ETFs, gold, FX and crypto use their own growth.
  Yahoo labels Indian ETFs "EQUITY", so names with ETF, BeES, fund or index aren't single stocks.
- **Chance to beat a deposit at rate r** = the share of percentiles above years × ln(1 + r).
  The FD rate is editable on the page; the default is 7%, a typical big-bank 1–3 year rate.
- **Wording tiers.** At 80% or more (the owner's bar, 27 Nov 2026), "clearly beaten".
  From 60, "usually, but not reliably: invest gradually". Under 45, "an FD has done better".
  In between, "about a coin flip".
- **Holder size today.** The most to hold so the average bad day (worst 5%, historical
  ES) costs the chosen limit, divided by today's GARCH volatility over its long-run level.
- **Best moves today** (Today page):
  - timing calls, where any pass;
  - up to six instruments, plus NIFTY, with a 3-year chance of at least 60%;
  - how many single NIFTY 50 stocks fall below the index fund's chance;
  - the three most unusually jumpy instruments, with today's size;
  - the weakest long-term cases.

  Currencies are excluded from the long-term list.

## Today's list (`/api/v1/today`, web "Today")

- **Universe.** The NIFTY 50 (`gm-integrations/src/universe.rs`, membership as of late 2025,
  every ticker checked on Yahoo on 27 Nov 2026), NIFTY, gold and silver ETFs, USD/INR, two
  Indian-listed US ETFs, the S&P 500, eight large listed AI companies and the user's watchlist.
- **Per instrument.** The same engine as `/analyze`: 10 years, no benchmark, 1,000 paths. It gives
  the call (rules plus today's news for companies), the lead model's chances at 1 and 3 months,
  and the walk-forward check of the 3-month chance.
- **Company news.** Comes from the desk's feeds and topic searches, matched to each company by
  name, so the list makes no per-company searches.
- **Caching.** Entries are cached for 30 minutes and a background pass keeps the universe warm.
  A cold scan of 67 instruments took 12 s locally.
- **Real result (27 Nov 2026):** no proven rule was active on any of the 67 instruments. Power
  Grid's proven rule was quiet. The page says "No Buy or Sell today" and leads with the chances.
- **US in rupees.** The return in ₹ is (1 + return in $)(1 + change in USD/INR) − 1.
- **A mix to consider.** Each chosen holding is weighted by 1/σ. This is naive risk parity, which
  gives equal risk contributions when correlations are equal (Maillard, Roncalli & Teïletche
  2010). With no proven edge it is the evidence-based default, and it makes no claim about which
  holding will do best.
- **Private beta only** (owner decision): publishing buy/sell lists to the public needs SEBI
  Research Analyst or Investment Adviser registration. The page says it is research signals, not
  registered advice.

## Market news desk (`/api/v1/desk`, `analysis/macro_news.rs`)

- **Sources.** The RBI's press releases and SEBI (the regulators' own decisions, added 5 Dec 2026),
  the ET, Mint, Business Standard, BusinessLine, The Hindu, Indian Express, NDTV Profit,
  CNBC-TV18, CNBC and Bloomberg Markets RSS feeds and NSE's three filing feeds (headlines and
  links only; read every minute in NSE hours, every 30 minutes otherwise), and Google News searches over the last day (India: RBI,
  rupee, FII, Sensex, Nifty; global: Fed, crude, gold, silver, Wall Street, dollar; AI: Groq,
  OpenAI, Nvidia, xAI, Anthropic). Stories are de-duplicated by title, kept for 36 hours from the
  newest one, newest first, at most 150. Moneycontrol's RSS was dropped: on 27 Nov 2026 it served
  one item from 2017.
- **Reading.** Each headline is matched to themes. A theme's direction comes from the first
  direction word in the 4 words after its subject, else the 3 words before it, stopping at a clause
  break ("as", "amid", "against", ...). Rates use hike/cut words, and only when the headline names a rate ("rate", "repo", "bps", "policy"): "RBI raises MSME loan limit" is not a hike. Forecasts and commentary ("seen", "expected", "likely", "may", "could", "to keep", "outlook", "looks") carry no direction (5 Dec 2026). Flows use buy/sell words.
  The usual effects:

  | News | Effect |
  |---|---|
  | RBI rate hike | property developers ↓, carmakers ↓, NIFTY ↓ (banks only when the model reads them: a hike can widen their margins, as on 4 Dec 2026) |
  | Inflation up | property developers ↓, carmakers ↓, NIFTY ↓ (a hike more likely) |
  | Copper up | copper ↑, metal makers ↑ |
  | Aluminium, zinc, steel, iron ore up | metal makers ↑ |
  | Fed hike | US shares ↓, Nasdaq ↓, gold ↓, dollar/rupee ↑ |
  | Crude up | crude ↑, oil marketers ↓, dollar/rupee ↑ |
  | Gold or silver up | gold or silver ↑ |
  | Rupee down | dollar/rupee ↑, IT exporters ↑ |
  | Dollar up | dollar/rupee ↑, gold ↓ |
  | Foreign investors buying | NIFTY ↑ |

  The reverse news has the reverse effect. Reports of index moves ("Sensex rises 300 points")
  are shown but never count. "Dollar" right after another country's name (Australian, Canadian,
  New Zealand, Hong Kong, Singapore, Taiwan; `OTHER_DOLLARS`) is not the US dollar and counts for
  nothing (6 Dec 2026: "Australian Dollar Extends Slump" had moved the rupee and gold leans).
- **Leans.** Per asset: Σ direction × 0.5 × ½^(hours / 48). Within a theme the stories count for
  no more than the strongest one, since many outlets cover one event. A lean shows from
  |score| ≥ 0.25, about one fresh story.
- **Uncalibrated.** The 0.5 weight and the 0.25 threshold are judgement. #127 records headlines
  and what prices did afterwards, to test them. Since 0.21 the leans reach each share through its
  measured ties (below) and can change its lean, labelled "no track record yet".
- **Known limits.** It reads keywords, not meaning. For example, "eases pressure on RBI to use
  rate hikes" still reads as a hike. An optional model reader (`GM_LLM_*`) or Claude (#121) can
  replace it.

## News moves the lean (`analysis/exposure.rs`, `gm-api/src/news_move.rs`, 0.21)

Owner decision, 5 Dec 2026: today's news changes the action both ways.
- **Ties.** For each news asset, an OLS of the share's daily log return on its market's (NIFTY 50
  for Indian listings, the S&P 500 otherwise) and the asset's, over the last 500 sessions (at
  least 120). The asset's β counts when |β/se| ≥ 2. For an Indian share, assets that trade while
  India is closed (copper, crude, the rupee, the S&P 500, the Nasdaq 100) enter one session late:
  their move up to the day before is regressed on the share's move that day (Eun & Shim 1989:
  US moves reach other markets the next day). Ties are worked out once a day per NSE listing.
- **Three parts, each +1, −1 or 0.**
  1. *Company news:* the judgement news vote on headlines naming the company (strong = |score|
     ≥ 0.9). The fitted weights (below) found no kind of news that kept moving prices after the
     day; they are reported as evidence and no longer silence the vote.
  2. *Market news:* the desk's leaning assets that the share is strongly tied to (|β| ≥ 0.5,
     `MIN_TIE_BETA`), each giving lean × sign(β); they must all agree. Small cross-sector betas
     don't count: on 5 Dec 2026, summing them let one headline change 471 shares.
  3. *Market moves:* Σ over next-session ties of β × the asset's log move since the share's last
     close; it counts when it reaches one typical day of the share (its daily σ over the last
     year). Judgement, uncalibrated.
- **The lean.** Parts that agree give the stance; any disagreement gives none ("points both
  ways"). Good news makes a share that isn't falling Buy now; bad news makes a rising share Wait
  and a falling one Avoid. A proven rule still overrides. A lean is marked as changed only when
  its action differs from what it would be without the news. A changed lean says "Changed by today's
  news (no track record yet)" and links to the story.
- **Scored.** Each change is kept once per listing, action and day in `news_flips.jsonl`;
  `/calibration` reports the move after that day, 1 and 5 sessions on, signed by the news, and
  the share that beat a round trip's cost.
- **Known limits.** Explore's company news covers NIFTY 50 names only (whole-name matches); Today's
  cards are refreshed every 30 minutes, so a change can reach them that much later than
  Instrument and Explore (a minute).

## Calibration run (`/api/v1/calibration`, `gm-api/src/recorder.rs`)

The news weights are judgement until outcomes test them (owner decision, 27 Nov 2026: record
now, calibrate later, compare with a model reader once one is configured).
- **Recording.** Every 30 minutes the recorder reads the desk sources and appends each new
  headline once (by normalised title) to `news.jsonl` in `GM_DATA_DIR`, a Railway volume. Each
  line holds the time, source, the NIFTY 50 companies named (whole-word match on the names
  headlines use, `gm-integrations/src/universe.rs`), the company reading and the market reading.
  Prices are not stored; outcomes are computed from price history when asked.
- **Events.** One per (company, kind, day) and per (asset, theme, day), so many outlets covering
  one event count once. Only voting kinds with a direction count. The event day is the story's
  date if it appeared before the 15:30 IST close, else the next day.
- **Outcome.** The log return from the close before the event day to the close 1 and 5 sessions
  later. For companies it is taken beyond NIFTY 50 over the same days (the market-adjusted model,
  MacKinlay 1997). Market news uses the asset's raw return. US assets use the IST event day,
  an approximation.
- **Backfill** (`backfill_news` binary, run once from a workstation). Three years of Google News
  for each NIFTY 50 company, month by month (`"<name>" after:<month start> before:<next month>`),
  paced at one search every 3 s with a minute's pause on a refusal, and resumable. The headlines
  are written in the recorder's format to `news_backfill.jsonl` and uploaded to the volume with
  `scripts/upload_backfill.sh` (token-gated import route, idempotent), so
  the study has three years of events at once instead of 2–3 months of waiting.
  `backfill_news read` has the model read every recorded headline that names a company, into
  `model_readings.jsonl`.
- **Study.** Uses five years of prices. For each (kind or asset, direction): n, mean and
  standard error, and the share that moved the way the reading said.
- **Fitted weights** (`news_reader::fit_weights`, refitted on every recorder pass). Until 5 Dec
  2026 they replaced the judgement ones, which left no kind voting; since 0.21 the vote uses the
  judgement weights (owner decision) and the fit is reported as evidence (`news_weights.used_for_vote:
  false`). What follows describes the fit.
  - For each kind of company news, the weight is the average move beyond NIFTY 50 from the close
    of the day the news came out to 5 sessions later, signed by the reading's direction. That is
    what someone reading the headline could still earn; the same-day reaction is reported but
    not fitted. Readings are the model's where stored, else the built-in
    reader's, which is how the live vote reads.
  - A kind gets a weight only with at least 30 events and t ≥ 1.96; otherwise it doesn't vote.
  - The fitted vote's score is the expected move beyond the market over the next week. A
    news-driven call needs it to exceed a round trip's trading cost (0.25%), instead of the
    arbitrary 0.9.
  - The materiality weights are no longer used once a fit exists. The 48-hour half-life is still
    judgement until measured.
  - The advice card says which weights it used, and on how many events.
  - Once any kind has 30+ events the fit is authoritative: a kind without a weight doesn't vote,
    even if none has one.
- **Result on three years** (27 Nov 2026; built-in reader; 68,149 headlines, 4,207 company events).
  - *On the day:* news moves prices. Bad results average −1.44% beyond NIFTY that day, going the
    way they were read 72% of the time. Good results average +0.47%, and broker ratings +0.38%.
  - *After that day's close:* no kind of news keeps moving prices over the next 5 sessions.
    Results +0.09% (t = 0.9), legal −0.17%, ratings −0.03%.
  - *So:* published headlines are priced the same day, no kind of news gets a vote, and news
    explains the day's move without making a call.
  - *Still to compare:* the model reader's readings (`model_readings.jsonl`, being filled).
  - *Caveat:* Google's publication date can lag the first report, which only makes the
    after-the-news window more favourable to news, and it still found nothing.
- **Comparing readers.** `?reader=built-in` and `?reader=model` run the same study with only one
  reader's readings. `model` uses only headlines it has read. `best`, the default, uses the
  model's where stored. The hit rates and fitted effects of the two can be compared on the same
  events.

## The model reader (Gemini, `gm-integrations/src/llm.rs`)

With `GM_LLM_*` set (production: `gemini-3.1-flash-lite` through Google's OpenAI-compatible
endpoint, free tier), a language model reads headlines in two ways.
- **Company news:** kind, direction, materiality and a reason, the same fields as the built-in
  reader. `price_move` is a kind, so "shares rise 3%" never votes.
- **Market news (desk):** a theme and asset effects, validated against the desk's ten assets
  (`macro_news::reading_from`: unknown assets dropped, one effect per asset). The prompt is
  strict: no effects for price reports, forecasts, speeches without a decision, routine
  regulatory items or one company's news. Checked on real headlines (27 Nov 2026): price
  reports, speeches and circulars got no effects; a rate cut, FPI outflows, a falling rupee and
  rising crude got the textbook ones.
- **Requests never wait for the model.** Each request uses the readings already made and queues
  the rest. A background reader sends batches of 25, one every 5 s (free tiers allow about 15
  a minute), and retries once on 429 or 503. Until a headline is read, and whenever the model
  fails, the built-in reader covers it, and each reading says which reader made it. The
  recorder's 30-minute pass keeps both caches warm.

## News reading and the news vote (`analysis/news_reader.rs`)

**Reading a headline.**
- **Built-in reader** (default, free, instant): hand-written event patterns in priority order:
  - legal and regulatory, with relief wording such as "dismisses", "quashes" or "probe dropped"
    flipping it to good news;
  - court matters, debt and insolvency, credit ratings;
  - results (beat/miss or up/down wording), guidance, broker ratings, order wins, management exits;
  - stake sales and purchases, payouts, fund-raising, deals, approvals.
  - Anything else falls back to a small finance word list. The list is our own, not Loughran–McDonald:
    that list's licence for redistribution is unclear.
- **Each reading** has a kind, a direction (good, bad or unclear for the company), a materiality
  (major, notable or minor) and a one-line reason.
- **Optional model:** any OpenAI-compatible chat endpoint (`GM_LLM_BASE_URL`, `GM_LLM_MODEL`,
  `GM_LLM_API_KEY`), e.g. a free Groq, Gemini or OpenRouter tier or a local Ollama.
  - It returns the same fields.
  - Each headline is read once and cached.
  - Any failure falls back to the built-in reader.

**What doesn't vote.** Two kinds are shown to the user but never count:
- **price reports** ("surges 3% to day's high", "52-week high", "top gainers"), which describe a
  move that already happened;
- **general wording** without a clear event.

**The vote.** Score = Σ direction × weight × 0.5^(hours since the story / 48). Within each event
kind, the stories together count for no more than the strongest single one, because one event is
covered by many outlets.
- **Measured on 27 Nov 2026** (10 large NSE stocks): one news-driven call, a Sell on HDFC Bank. The
  driver was a court order about prosecution sanction in a fraud case, where the bank is probably
  not the accused. Keyword reading can't tell, which is why a model can be plugged in.
- **Weights:** major 1.0, notable 0.5, minor 0.25.
- **Strong news** means |score| ≥ 0.9 with at least one notable or major story pointing that way. One
  fresh major story qualifies; minor chatter alone never does.
- **These constants are judgement, not estimates.** They are uncalibrated (owner decision, 27 Nov
  2026, to let news vote before it can be tested) and are to be calibrated by #107 once news
  history is stored (#80).

**Only for companies.** News votes only for single company stocks (`EQUITY`). For an index,
ETF, fund, currency or crypto, a name search returns market commentary, which the reader isn't
built for. On 27 Nov 2026 NIFTY 50 got a news-driven Buy from a story about exchange operators'
shares.

**Combining with the trading rules** (`signals::advise_with_news`):
| Situation | Call |
|---|---|
| A proven rule is active and agrees with strong news | The rule's call, noting the news agrees |
| A proven rule is active, strong news points the other way | Hold (`news_conflict`) |
| No proven rule is active, strong news | Buy or Sell (`news_driven`) with a 5-session review, labelled "no track record yet", headlines shown |
| Weak or no news | The rules' advice unchanged |

## Plain words and the tested range (`analysis/plain.rs`, Phase 0.11)

**Why.** The owner (28 Nov 2026): "everywhere it says Hold", the Monte Carlo fan is unreadable,
and "have you tested the predictions?". Tested on the NIFTY 50 and the index over 10 years, walk
forward from day 500 with non-overlapping windows (19,253 one-week, 4,545 one-month and 1,513
three-month forecasts; `scripts/research/range_check.py`):

| | 1 week | 1 month | 3 months |
|---|---|---|---|
| 5–95% range of the stock's own past stretches: held | 90.2% | 88.9% | 86.2% |
| Same range rescaled by today's volatility: held | 85.8% | 84.0% | 81.4% |
| Normal curve with EWMA volatility (close to the old fan): held | 88.5% | 87.5% | 84.6% |
| Up/down guess ("up if most past stretches rose"): right | 53.0% | 56.3% | 59.7% |
| Always saying "up": right | 53.9% | 57.3% | 61.6% |

So the range is honest and the direction is not predictable from price history. The app shows
the simplest, best-calibrated range (past stretches) with each instrument's own record
(`range_held`), and says the direction can't be told unless guessing beat "always up" by 5 points.

**Profit or loss after costs** (0.12). The same walk-forward check now runs at 1, 3, 5, 21 and 63
sessions. For each period the report keeps every percentile (0–100) of the instrument's past
stretches of that length, and of the lowest point reached within each stretch. For an amount A the
app shows A·r − costs, with costs = A × 0.25% (delivery round trip) + ₹15.93 (the DP charge per
stock sold): the 90% range, the share of stretches that ended in profit after costs, the
worst 5%, and the dip on the way on the worst 5% of stretches. On Reliance (Nov 2026, ₹10,000) the chance of a
profit after costs was 39% over 1 day, 46 over 3 days, 50 over a week, 51 over a month and
57 over 3 months: costs weigh most on the shortest holds.

**Actions.** One per instrument, from the first that applies: a tested call (a rule that earned its
place, active today); "trim to N% of your usual amount" when today's swing is above usual, using
exactly the rule the track record replays (hold min(1, usual ÷ today's volatility), never above
100%; "keep" above 95%); otherwise the long-term answer: a single stock → its market's index fund
(its own long-run growth can't be told apart from the index's, τ̂ = 0, so it only adds risk); other
instruments → "buy and hold" at 80% of beating the FD over 3 years, a SIP at 60–80, "an FD
has done as well" below; currencies are not investments.

**Unrecorded splits** (`quality::unrecorded_splits`). A one-day jump that lands within 3% (log) on
a usual split ratio (1:2, 1:3, 1:4, 1:5, 1:10, a 1:2 bonus, or the reverse) and stays is a split
the vendor hasn't adjusted for; earlier bars are put on the new level. Found: TECHM.NS halved on
19 Nov 2026 with no split recorded (its volatility read 6.7× normal, so the app said "trim to
15%"); TRENT.NS dropped to 2/3 on 1 Jan 2026 although its 3:2 split is recorded for June. Over 10
years of the other 49 NIFTY 50 series the rule flags nothing else.

**Costs, corrected.** A delivery round trip costs about 0.25% (STT 0.1% each side, stamp duty
0.015% of the buy, exchange and SEBI fees, GST, DP charge, spread), as used. An intraday round trip
costs about 0.11% all in (STT 0.025% on the sell, stamp 0.003%, exchange fees, ₹20 brokerage per
order, GST, spread), not the 0.06% the 0.10 day-trading study charged, so that study's "no edge"
verdict only gets stronger.

## Morning-to-close, 3-day and day trades: the maths tested (Phase 0.11 research)

**Data.** NSE's own end-of-day files (bhavcopy, `scripts/research/fetch_bhavcopy.py`) for today's
NIFTY 50, Jan 2016 – Nov 2026 (2,689 trading days): the official open (the pre-open auction price),
high, low, close and the exchange's previous close, so open→close and close→close are split-safe.
Costs: 0.11% for an intraday round trip, 0.25% for delivery.

**Signals known at 09:15 IST** (`scripts/research/quant_study.py`): the opening gap (Lou, Polk &
Skouras 2019), yesterday's return (Lehmann 1990), the Ornstein–Uhlenbeck s-score of the 60-day
residual against the market (Avellaneda & Lee 2010), volatility against its usual level, yesterday's
range, the S&P 500's last session, and a 2-state Gaussian hidden Markov model's "stormy" probability
(Hamilton 1989; Baum–Welch, refit each year on earlier data only).

**1. Do they sort the day's winners?** (Fama–MacBeth, slope per standard deviation, Newey–West t)

| Signal | Open→close | Open→3 days |
|---|---|---|
| Opening gap | −0.128% (t −15.6) | −0.139% (t −9.3) |
| Yesterday's return | −0.015% (t −2.2) | −0.036% (t −2.6) |
| Yesterday's range | −0.042% (t −5.5) | −0.028% (t −1.5) |
| Volatility ratio | −0.021% (t −3.2) | −0.060% (t −3.0) |
| OU s-score | +0.001% (t +0.2) | −0.008% (t −0.6) |
| S&P 500 last session (time series) | −0.037% (t −1.3) | +0.061% (t +0.7) |
| HMM storm probability (time series) | +0.015% (t +0.5) | +0.007% (t +0.1) |

Stocks that open lower recover by the close (and vice versa): a strong, real pattern. The OU
s-score, the HMM regime and the US session say nothing about direction here.

**2. Does it make money after costs?** A ridge model of all signals, refit each January on earlier
years only (2019 – Nov 2026 out of sample):

| Trade | Net a trade | t | Won | Sharpe |
|---|---|---|---|---|
| Buy all 50 at the open, sell at the close | −0.171% | −9.0 | 42% | −3.1 |
| Buy the model's top 5 at the open (when above cost), sell at the close | +0.047% | +1.2 | 53% | +0.4 |
| Top 5 long and bottom 5 short, intraday | +0.082% | +4.2 | 56% | +1.5 |
| Buy the top 5 at the open, sell 3 days later | −0.033% | −0.4 | 49% | −0.1 |

By year, the long-short trade made +0.12% to +0.23% in 2019–21 and +0.03% to +0.05% since 2022
(−0.02% in 2026). The deflated Sharpe ratio (Bailey & López de Prado 2014), for the 21 variants
tried, gives a 0.73 chance that the best one is real, short of the 0.95 a call needs. The edge has
faded below costs, as published anomalies do.

**3. Intraday momentum** (Gao, Han, Li & Zhou 2018), on 60 days of 5-minute bars for the NIFTY 50:
the first half hour's return and the last half hour's correlate (+0.046), but following it earns
+0.012% gross a trade against a 0.11% cost.

**4. News on the next day** (Lopez-Lira & Tang 2023; `scripts/research/news_next_day.py`):
headlines from the 3-year backfill, each acted on at the next trading day's open, returns beyond
the average NIFTY 50 stock (not NIFTYBEES, whose official open sits above its trading price: its
open→close averages −0.41% a day against −0.04% for the average stock). Trading the reader's
direction lost after costs for both readers. On the 2,360 events Gemini read, the next day's move
beyond the market was +0.002% after good news and +0.001% after bad news. The LLM-news effect found
in US small caps does not appear in NIFTY 50 large caps.

**What the app says.** No short-term or day-trading call: the short-term answer quotes these numbers
(`plain::SHORT_TERM_EVIDENCE`). The opening-gap reversal is the one signal to keep watching: the
app's 1-minute archive will show whether it returns.

## Stochastic models judged on risk (Phase 0.12, `scripts/research/stochastic_check.py`)

Stochastic calculus describes how prices *spread*; since the research found no direction edge,
each model is judged on its ranges. Walk-forward on NSE bhavcopy for the NIFTY 50 (2016–2026),
refit yearly on earlier data only, 20,000+ forecasts a period (1,559 at 3 months). "Held" is the
share inside the 5–95% band (target 0.90); "DM t" compares each model's pinball loss with past
stretches (positive = worse).

| Model | 1 day | 3 days | 1 week | 1 month | 3 months |
|---|---|---|---|---|---|
| Past stretches (the app) | 0.900 | 0.899 | 0.897 | 0.889 | 0.850 |
| Brownian motion, dS/S = μdt + σdW | 0.942, t +47 | 0.941, +48 | 0.941, +45 | 0.937, +20 | 0.910, +7 |
| Normal on today's (EWMA) volatility | 0.894, +7 | 0.891, +8 | 0.884, +10 | 0.873, +7 | 0.842, +2 |
| GARCH(1,1) volatility forecast (whose continuous-time limit is a stochastic-volatility diffusion, Nelson 1990) | 0.932, +35 | 0.933, +38 | 0.936, +39 | 0.937, +22 | 0.919, +12 |
| Merton jump-diffusion, dS/S = μdt + σdW + (J−1)dN, by maximum likelihood | 0.896, +14 | 0.905, +13 | 0.908, +12 | 0.912, +8 | **0.889, −0.8** |

Nothing beats past stretches up to a month. At 3 months the jump-diffusion matches their loss and
is calibrated (89 against 85%), so the app uses it there (`validation::JUMP_DIFFUSION_FROM`),
refitted and tested walk-forward on each instrument; the scoreboard reports its own record. The
Itô drag (a typical path grows σ²/2 a year slower than the average) is stated per instrument.
Heston itself was not fitted (it needs filtering on daily closes); GARCH stands for that family.
The Fokker–Planck equation of these diffusions is what the percentiles already sample, so it adds
no separate forecast; it will draw the probability mountain.

## Is the maths real? (`plain::scoreboard`)

One line per claim, each tested on the instrument's own past: the ranges (a one-sided binomial
test per period, Bonferroni-corrected, fails only a range that is too narrow, since that
understates losses), telling up from down (against always saying up), the chance of a gain
(Brier skill against a coin, Diebold–Mariano), volatility models (against historical simulation
with VaR backtests), timing rules (Holm-corrected walk-forward), the holder rule (track record),
news (the NIFTY 50 study) and the jump-diffusion. On 28 Nov 2026: Reliance's ranges were honest
at every period; NIFTY's were too narrow at 1 day, 3 days and 1 month; GOLDBEES's at every period
(gold's recent swings are larger than its past).

## The whole exchange and the funds (`analysis/screen.rs`, `gm-api/src/exchange.rs`, `funds.rs`)

**Stocks and ETFs.** NSE's own daily file (bhavcopy) lists every listing's official close, the
exchange's previous close (adjusted for splits and bonuses) and traded quantity. The server keeps
the last 520 trading days on the data volume and adds each evening's file. The screen cannot pick
winners (no tested method can; see the NIFTY 50 and whole-exchange research), so it protects money:
**avoid** when the median traded value over the past year is under ₹1 crore a day (selling moves the
price against you), when there are fewer than 500 trading days (too little to judge), or when
swings exceed 60% a year (a bad day, the worst 5%, then costs about 6%). Everything else is **fit to
consider**, with its numbers. Daily moves beyond a halving or doubling are dropped as bad prints.

**Funds.** AMFI's daily NAV file gives every scheme and its category; AMFI's history report gives the
NAV on any date, so returns over 1 month, 3 months and 1 year come from four files a day. Only
direct-plan growth options are shown (no distributor commission, no payouts). For money needed
within days or weeks: overnight and liquid funds. For years: index funds and ETFs, grouped by the
index they follow (factor versions such as "Low Volatility 30" are separate indices); within one
index the funds hold the same shares, so the gap in return is mostly costs and tracking. Active
funds are listed with the evidence that about three in four Indian large-cap funds trailed their
index over 10 years (SPIVA India, 2025).

**Can anything pick stocks across the whole exchange?** (`scripts/research/universe_study.py`) Every
EQ-series NSE listing 2016–2026 (3,793, delisted ones included, so no survivorship bias). Each
month-end, among stocks with two years of history and ₹1 crore a day traded, the top 30 by each
idea, held a month, against buying every eligible stock equally; costs are turnover × 0.25% plus
the DP charge on a ₹1 lakh portfolio. Feb 2018 – Nov 2026, 106 months:

| Idea | Net a month | Beyond the market | t | Worst month | Chance it's real (deflated Sharpe, 4 ideas) |
|---|---|---|---|---|---|
| Momentum (past year, skip last month) | +1.74% | +0.67% | +2.1 | −26.3% | 63% |
| Low volatility | +0.75% | −0.32% | −0.7 | −13.5% | 1% |
| Small (least traded) | +0.72% | −0.34% | −1.2 | −35.9% | 0 |
| Last month's losers | −0.01% | −1.08% | −2.4 | −34.1% | 0 |
| Every eligible stock | +1.07% | | | −28.8% | |

Momentum was ahead in every year (+0.1% to +1.3% a month) but, allowing for the ideas tried, short
of the 80% a call needs. Explore shows it as a labelled **lean** (`view=momentum`), with the
evidence and the practical catch: 30 stocks rebalanced monthly need about ₹1.5 lakh before the
per-stock charges stay small. Within the NIFTY 50 alone momentum did nothing (Phase 0.9), which
fits the literature: the effect lives in the broader market.

## Warnings: smoke before fire (`analysis/warnings.rs`, `/api/v1/warnings`, #174)

**Owner's choice (29 Nov):** "flag now, call later". Cautions with their facts from day one;
anything stronger only for a sign proven on data it wasn't tuned on.

**Data.** NSE's daily files for two years. The full file (`sec_bhavdata_full`, same archive)
adds the open, high, low and the **delivered** share of each day's volume.

**Detectors.** Each compares the latest day with the listing's own previous 60 sessions using
robust z-scores (median and 1.4826 × MAD), so one wild day can't hide the next:

| Sign | Fires when | Kind |
|---|---|---|
| Volume spike | log traded value ≥ 4 robust σ above its median | unusual |
| Jump | its move minus the exchange's median move that day ≥ 4 robust σ | unusual |
| Gap | log(open / previous close) ≥ 4 robust σ from its normal | unusual |
| Low delivery | a volume spike with delivery under half its usual share | unusual; **manipulation risk** in a thin share |
| Band hit | closed at its high (low) with a move on a 2/5/10/20% price band | unusual; **manipulation risk** in a thin share |
| Thin spike | median traded value under ₹1 crore and a volume spike or jump | **manipulation risk** |

**ETFs are never called a pump (#245).**
- An ETF's volume jumps when market makers create or redeem units, or a fund rebalances.
- Arbitrage keeps its price tied to the index.
- So ETFs get the unusual-activity flags only: no thin spike, no low delivery, and no manipulation risk.
- They are also left out of the study.

**Facts name their day.** Facts are worded with the file's date ("Traded ₹67 cr on 2 Dec"), never "today": they are read during the next session too (#244).

The manipulation-risk patterns are the ones SEBI's orders describe in operator cases in thin
shares: heavy volume that is barely delivered, prices pinned at the band, and sudden activity in
something nobody trades. A flag says what happened; it is never a buy or sell.

**The study** (`warnings::study`): does a firing come before a *big move* more often than an
ordinary day? A big move is a market-adjusted move over the next 5 sessions beyond 2 × the
listing's usual robust σ × √5 (Meulbroek 1992; Llorente, Michaely, Saar & Wang 2002 on volume
and what follows).
- A listing's firing counts once per 5 days.
- The base rate is every listing-day in the same half.
- Halves split at 13 Nov 2025.
- One-sided binomial test of the second half's hits against its base rate, Holm-corrected
  across the six signs.
- "Proven" needs Holm p < 0.05, at least 30 firings and a lift in *both* halves.

Measured on 29 Nov 2026 (512 days, every EQ listing, delivery on all 512):

| Sign | Firings (1st / 2nd half) | Big move after (1st half) | Big move after (2nd half) | Ordinary day (2nd half) | Times as often | Went the other way | Proven |
|---|---|---|---|---|---|---|---|
| Volume spike | 3,885 / 5,887 | 22% | 25% | 13% | 1.9 | 53% | yes |
| Jump | 5,595 / 9,875 | 26% | 27% | 13% | 2.0 | 53% | yes |
| Gap | 11,013 / 16,595 | 13% | 18% | 13% | 1.4 | 49% | yes |
| Low delivery | 1,887 / 3,282 | 24% | 27% | 13% | 2.1 | 57% | yes |
| Band hit | 1,177 / 2,452 | 24% | 21% | 13% | 1.6 | 44% | yes |
| Thin spike | 2,365 / 4,465 | 26% | 28% | 13% | 2.2 | 57% | yes |

**Reading it.** Every sign comes before a big move about 1.4–2.2 times as often as an ordinary
day, in both halves.
- **Direction:** about half the time the move went the other way. The signs forecast
  *turbulence*, not direction, so they say "expect big moves", never "buy" or "sell". Each one
  shows its own rate on the Instrument screen.
- **A caution on the p-values:** they are near zero but overstated. Firings cluster in time
  (a market-wide shock fires many listings at once). Market-adjusting the moves, counting each
  listing once per week and requiring both halves to agree are the guards; the size of the lift
  is the robust part.
- **Volatility clustering:** part of the effect is the same thing GARCH captures (a share that
  just jumped keeps moving), which is exactly what a warning should say.
- **Not yet included, with reasons:**
  - news bursts and silences: the recorder started on 27 Nov, and a company's normal headline
    count needs months of records;
  - sector divergence: there is no free sector map of every NSE listing yet; the market-adjusted
    jump covers moves the whole market didn't make.

## The planner (`analysis/planner.rs`, `gm-api/src/plan.rs`)

**0.29:** the owner found the same answer for every period, naming one fund house.
- **Cause:** the app's default loss limit was 5% of the amount, and over days to weeks trading
  costs (about 0.4% on ₹10,000) are larger than what shares typically earn, so cash was the
  only choice that fit.
- **Now:**
  - the cash choice is "an overnight fund", grown at the typical (median) overnight fund's
    yield, with three named examples;
  - the answer says what the period means in rupees;
  - it shows the best choice beyond the limit with the loss it would take;
  - the app's default limit is 10% of the amount.

"₹X for N days, losing at most ₹L." The choices are real and buyable: an overnight fund (AMFI;
no exit load, no market risk; until 0.28 the one with the best 3-month return), NIFTYBEES, GOLDBEES,
NIFTY and gold at equal risk contribution (Ledoit–Wolf is unnecessary for two assets; plain
covariance), the momentum lean (as many of its stocks as ₹10,000 each allows, 2 to 10, labelled
unproven) and the user's own picks at equal risk. Each is bought in whole units (fund units to
3 decimals), and charged delivery costs (0.25% round trip) plus the DP charge for each holding
sold.

Each choice is played out 10,000 times (seeded ChaCha8). A future is a run of past trading days
drawn in blocks of 5 (a stationary-style block bootstrap, Politis & Romano 1994), **the same days
for every holding**, so their co-movement and fat tails are kept. Each holding's average daily
return is replaced by the NIFTY 50's ten-year average (11.5% a year): its swings are its own,
its growth is not, because one holding's recent run can't be told apart from luck (and the
momentum stocks were chosen for theirs). The pick is the choice with the best median result after
costs among those whose average loss in the worst 5% of futures (CVaR, Rockafellar & Uryasev
2000) is within the limit; if none is, the overnight fund.

**Today's leans and news (0.22, 6 Dec 2026).** The planner looks at today, but only to choose
what is offered, not to change the odds. A momentum stock is offered only when its lean, with
today's news and tied-asset moves applied (`news_move::nse_overlay`, as everywhere else), is Buy
now. Every share and ETF held in any choice returns its lean, the news behind it and a month's
sparkline (`leans`), and the app shows them beside the orders ("Avoid · think again" on the
user's own picks, which are kept: they are the user's call). The 11.5% growth stays the same for
every holding: no tested signal shows that a lean or a headline changes how much a share grows
over the plan's period (news-driven leans are only now being recorded and scored in
`/calibration`), so letting it move the odds would be a forecast without evidence.

**Stop-losses (3 Dec 2026, after the live test).** Held to the end, almost no market choice
fits an ordinary limit (₹5,000 on ₹1 lakh over a month), so the planner used to say "park it"
nearly every time.
- **How it is applied.** A choice that breaks the limit when held to the end is simulated again
  with a stop-loss. Each traded holding is sold at the first day's close at or below `1 − s` of
  its buy price. A gap past the stop is taken in full, and the money then waits in cash.
- **How it is chosen.** `s` is the widest stop that keeps the average of the worst 5% within the
  limit, found by bisection between 0.3% and 50% (8 halvings, each on all 10,000 futures).
  - If even 0.3% can't keep it within the limit, the choice stays "too risky".
  - A one-day plan gets no stop, because it sells at the first close anyway.
- **What it changes.** A stop adds no edge: by optional stopping, no stopping rule makes a
  driftless price pay (Karatzas & Shreve [R39]). It caps the loss the person said they can stand,
  and the typical result usually falls a little, because a stop also sells futures that would
  have come back.
  - Example: ₹1 lakh for a month with a ₹5,000 limit. NIFTY held to the end averaged −₹5,196 in
    its worst 5%, which is too risky. With a stop 3.2% below, it is −₹4,944, typical +₹235.
- **What is shown.** The stop is in the table, in the pick's sentence and in the orders:
  - buy N units at about the last close;
  - a stop-loss at ₹P × (1 − s), which at most brokers is a GTT stop-loss order;
  - sell around the day N trading days on.
  The app never places an order (principle 6).
- **Picks** must have traded in the last 5 sessions. A renamed or delisted symbol (ZOMATO, which
  became ETERNAL; TATAMOTORS) keeps its old days in the store. It used to price the order at an
  old close and cut the whole simulation to its old dates. It is now named and left out.
- **Limits.**
  - Tested on daily closes. A broker's stop triggers during the day and usually sells nearer its
    price, so the real worst 5% is usually a little smaller.
  - The replayed track record (#163) was made without stops.

Diversification shows up in the numbers: over 3 years, NIFTY and gold at equal risk had a
narrower 90% range (−₹130 to +₹9,945 on ₹10,000) and a smaller worst 5% (−₹903) than
either alone (−₹1,413 and −₹3,884), for about the same typical result, because they rarely fall
together. Over 3 days every market choice loses on average after costs.

### Choosing, adjusting, the fan and the day trade (0.23)
- **Pools** (`pools=`): the overnight fund (always included), the NIFTY 50, gold and silver
  ETFs, the momentum lean, shares passing the 5-Star check today (nearest their breakout first),
  the most traded NSE shares leaning Buy now, and your own picks.
  - Each list holds as many shares as the amount carries (`stocks_for`), at equal risk.
  - Choosing a pool lifts the 126-day floor on single shares. The plan then shows what such a
    pick did, still with the market's growth and no edge assumed.
- **Your weights** (`weights=`): your picks at the weights you set, normalised, as one more
  choice next to equal risk. A pick you give no weight is left out.
- **The fan:** the pick's result at up to 60 days (`FAN_POINTS`) along the period. It is drawn
  from the same 10,000 futures, seed and stop as the outcome, so its last median is the
  outcome's median (tested), with 5/25/50/75/95% bands. The Plan draws it with the stop's ₹ loss
  and the sell-by date.
- **The day trade** (`intraday=true`): open to close on past sessions, as in CHART-TO-QUANT §13.
  - Costs are `EQUITY_INTRADAY` (0.126%).
  - A stop is hit when the day's low reached it.
  - ETFs are left out. Their official open is the pre-open auction price, which runs high: from
    it to the close, NIFTYBEES lost 0.41% a day over 2016–26 (the 0.11 study) and 0.26% on a
    typical day of the last 500, while shares like RELIANCE were flat (−0.05%). The default
    pool is the NSE shares leaning Buy now.
  - Every past session is one outcome. The chance shown is a share of past days, with its
    margin of error from that count.
- **"How this plan was chosen":** five steps with the plan's own numbers. These are the
  candidates, the weighting, the simulation (or the past sessions), how many choices meet the
  limit (and how many only with a stop), and the pick rule with its result.

## Profit goals (`analysis/goal.rs`, `/api/v1/goal`, `/plan?goal`)

The owner asked for the other side of the loss limit: "I want to make ₹X".
- **Stretches:** every past stretch of 1, 3, 5, 21 and 63 sessions in the instrument's ten
  years (the same overlapping stretches as the profit-or-loss ranges). The result on day k is
  amount · (e^{Σr} − 1) − costs, with the round trip and the DP charge of `plain::pnl`, paid on
  selling.
- **Ended at the goal:** the share of stretches whose result on the last day is at least the goal.
- **Reached it on the way:** the share whose best day reaches it (selling the moment it does),
  with the typical day it happened. Always at least as likely as ending there (tested).
- **Which came first:** walking each stretch day by day, the goal (a take-profit) or minus the
  loss limit (a stop-loss); the rest reached neither. The three shares add up to one (tested).
- **Realistic goals:** the best result after costs reached in half and in two of three stretches,
  and the result half of them ended above.
- **Checked by hand:** for RELIANCE.NS, ₹10,000, a ₹1,000 goal and a ₹500 limit over a month, an
  independent recomputation from the cached closes gave the same shares to four decimals
  (12.7% ended there, 18.3% reached it, the goal came first in 17.3%, the limit in 37.0%).
- **The planner** (`planner.rs`): with a goal, each choice gets the share of its 10,000 futures
  that end at or above it (ending only: the planner simulates results, not paths), and the pick
  is the choice most likely to reach it among those within the loss limit (ties: the better
  typical result). If none reaches it in 5% of futures (`REALISTIC`), the answer says the goal
  isn't realistic within the limit and names the choice that would reach it with a bigger loss,
  with that loss.
- **The ranges** also report how high each stretch rose on the way (`peak_percentiles`, the
  mirror of the dips), shown as "rose ₹X on the way (5%)".

## Your mix (`analysis/mix.rs`, desktop "Your mix")

Each picked holding gets the same share of the mix's risk (equal risk contribution, Maillard,
Roncalli & Teïletche 2010), using the Ledoit–Wolf-shrunk covariance of 5 years of daily returns
from `/api/v1/compare`, so two holdings that move together count as less than two independent
ones. Solved by the damped fixed-point iteration w_i ∝ 1/(Σw)_i (Chaves, Hsu, Li & Shakernia
2012); a test checks every contribution is within 1% of equal. The amount is then spent in whole
shares at today's price (dollar listings at today's USD/INR): each target floored to whole shares,
the leftover spent one share at a time on the holding furthest below its target. A holding whose
single share costs more than its target is left out (dearest first) and the rest re-balanced, so
₹10,000 and ₹10 lakh give different, buyable answers. With no proven edge between the holdings,
this is the evidence-based default, not a forecast of which will do best.

## The morning brief (`gm-api/src/brief.rs`)

The owner asked for a daily feed answering: what to do now and next, what to invest in, what's
flagged or going bad, whether to get out or in right now, and the 1-day / 3-day / day-trading
picture. The facts are the app's own: "do now" is the tested trims and calls (largest swings
first); "invest in" the non-single-stock instruments whose long-term answer is to buy; "going bad"
a fall today of more than 2 usual daily swings; "flagged" holdings swinging 1.3× their usual level
not already in "do now", and the news desk's leans; "get out / get in now" only tested calls
(otherwise it says none qualifies, and why); the short-term section quotes the research above.
A template writes the brief from these facts. Gemini may reword it, but its version is used only
if every number in it appears in the facts (a guard against invented targets or forecasts, not
proof of good prose); otherwise the template's is shown, with the reason.

## The model reader's quota

Gemini's free tier allows 500 requests a day for `gemini-3.1-flash-lite`. On 28 Nov 2026 it ran
out by morning: every background caller (each NIFTY 50 stock's news, the desk, the recorder) sent
its own request even for two headlines, and a local backfill read shared the key. Now one queue
fills batches of 25 across callers (a test: 30 headlines from 10 callers take 2–3 requests, not
10), a daily-limit refusal pauses the reader for 30 minutes, and the desk says why the built-in
reader is reading ("over its free daily limit; it resets at 13:30 IST"). Since 28 Nov two free keys are configured (`GM_LLM_API_KEY=key1,key2`); a key refused for its
daily limit hands over to the other.

## References

Bollerslev (1986) J. Econometrics 31; Bollerslev (1987) REStat 69; Dickey & Fuller (1979) JASA 74;
Fama (1970) J. Finance 25; Hill (1975) Ann. Statist. 3; Jarque & Bera (1980) Econ. Letters 6;
Engle & Granger (1987) Econometrica 55; Jensen (1968) J. Finance 23; Ledoit & Wolf (2004) J.
Multivariate Analysis 88; Scholes & Williams (1977) J. Financial Economics 5; J.P. Morgan/Reuters (1996) RiskMetrics Technical Document; Ljung & Box
(1978) Biometrika 65; Lo (2002) FAJ 58; Lo & MacKinlay (1988) RFS 1; MacKinnon (2010) Queen's
Economics WP 1227; McNeil, Frey & Embrechts (2005) Quantitative Risk Management; Nelder & Mead (1965)
Computer J. 7; Schwert (1989) JBES 7; Christoffersen (1998) IER 39; Diebold & Mariano (1995)
JBES 13; Gneiting & Raftery (2007) JASA 102; Kupiec (1995) J. Derivatives 3; Faber (2007) J. Wealth Management 9(4); Gervais, Kaniel & Mingelgrin (2001) J. Finance 56;
Granville (1963) New Key to Stock Market Profits; Hansen & Hodrick (1980) JPE 88; Holm (1979) Scand.
J. Statistics 6; Jegadeesh (1990) J. Finance 45; Jegadeesh & Titman (1993) J. Finance 48; Lehmann
(1990) QJE 105; Moskowitz, Ooi & Pedersen (2012) JFE 104; Newey & West (1987) Econometrica 55;
Wilder (1978) New Concepts in Technical Trading Systems; Wilson (1927) JASA 22. MacKinlay (1997) J. Economic Literature 35. Evans (1996) Straightforward Statistics for the Behavioral Sciences. Brier (1950) Monthly Weather Review 78; Moreira & Muir (2017) J. Finance 72; Liu, Tang & Zhou (2019) J. Financial Economics 133; Gao, Han, Li & Zhou (2018) J. Financial Economics 129; Wood, McInish & Ord (1985) J. Finance 40; Politis & Romano (1994) JASA 89; Maillard, Roncalli & Teïletche (2010) J. Portfolio Management 36(4); DerSimonian & Laird (1986) Controlled Clinical Trials 7; Kish (1965) Survey Sampling; Gelman, Hill & Yajima (2012) J. Research on Educational Effectiveness 5; Gigerenzer & Hoffrage (1995) Psychological Review 102.

## Event studies: the market model (0.14, #64)

`event_study::market_model_car` follows MacKinlay (1997).
- **Estimation window:** [−250, −30] trading days before the event (`ESTIMATION`). OLS of the
  stock's daily log return on the market's gives α and β, with $\hat\sigma^2 = \text{RSS}/(n-2)$.
- **Abnormal returns:** $AR_t = r_t - \hat\alpha - \hat\beta\, r_{m,t}$, and
  $CAR = \sum_{t \in [\tau_1, \tau_2]} AR_t$ for the windows [−1, +1], [0, +5] and [0, +20]
  (`WINDOWS`).
- **Variance,** including the estimation error:
  $\operatorname{Var}(CAR) = \mathbf 1^\top \hat\sigma^2\,(I + X^*(X^\top X)^{-1}X^{*\top})\,\mathbf 1$.
  The t-statistic is $CAR/\sqrt{\operatorname{Var}}$, with a two-sided normal p.
- **Across N events:** the mean CAR, with $t = \bar{CAR}/(s/\sqrt N)$ and Student t on N − 1 degrees of freedom.
- **Missing data:** a missing market return is an error. The old shortcut treated it as 0.
- **Checked:** against statsmodels (`gen_reference.py`, `event_study_aapl_gspc`) on Apple against the
  S&P 500 at three fixed dates, to 1e-9 for α, β, their standard errors, σ², CAR, se and t.

## The formulas in one place (with sources)

The full derivations, step by step from first principles, are in [FORMULAS.md](FORMULAS.md) (0.37, #377).

Sources in square brackets are numbered in [REFERENCES.md](REFERENCES.md). What recent research
says about each method, and why we adopt or reject it, is in [RESEARCH.md](RESEARCH.md).

- **Returns:** $r_t = \ln(S_t / S_{t-1})$.
- **Geometric Brownian motion:** $dS_t = \mu S_t\,dt + \sigma S_t\,dW_t$. Itô's lemma gives
  $S_T = S_0 \exp\big((\mu - \tfrac{\sigma^2}{2})T + \sigma W_T\big)$. The $-\sigma^2/2$ term is
  the volatility drag.
- **GARCH(1,1) with Student-t innovations** [R16]: $\sigma_t^2 = \omega + \alpha\varepsilon_{t-1}^2 + \beta\sigma_{t-1}^2$.
- **Merton jump-diffusion:** $dS_t/S_{t-} = (\mu - \lambda\kappa)\,dt + \sigma\,dW_t + (J-1)\,dN_t$,
  where $N$ is Poisson($\lambda$) and $\kappa = E[J-1]$.
- **Stationary bootstrap** (Politis & Romano 1994): blocks of past returns of length
  $L \sim \text{Geom}(1/b)$, with $b$ chosen by Politis & White (2004).
- **Filtered historical simulation** [R17] (0.14, `filtered.rs`): $z_t = r_t/\hat\sigma_t$, resampled
  as $z^*$, and $r^*_{T+h} = \hat\sigma_{T+h}\, z^*$.
- **Statistical jump model** [R2, R3] (0.14, `regime.rs`):
  $\min_{\theta,s}\sum_t \lVert x_t-\theta_{s_t}\rVert^2 + \lambda\sum_t \mathbf 1[s_t\ne s_{t-1}]$.
- **Adaptive conformal inference** [R12, R13], not built yet (see below):
  $\alpha_{t+1} = \alpha_t + \gamma(\alpha - \mathrm{err}_t)$.
- **Risk:**
  - VaR: $\text{VaR}_\beta = -\inf\{x : P(r \le x) > 1-\beta\}$, and
    $\text{ES}_\beta = -E[r \mid r \le -\text{VaR}_\beta]$.
  - CVaR (Rockafellar & Uryasev 2000): $\min_\zeta\ \zeta + \frac{1}{1-\beta}E[(L-\zeta)^+]$.
  - Euler contributions (Tasche 1999): $RC_i = w_i(\Sigma w)_i / \sqrt{w^\top\Sigma w}$.
- **Error of a chance** estimated from $n$ separate periods: $\pm 1.96\sqrt{p(1-p)/n}$. For the
  simulation's own error, $n$ is the number of futures.

**How chances are worded:** a chance is a percentage with what it counts, for example "58% of
2,000 simulated futures ended above today's price". The owner found natural frequencies ("58 in
100") unclear on 30 Nov 2026, so tests in `gm-domain` and the app now reject them in any
user-facing string.

## Today's market in the futures (0.14): volatility now, and bull or bear

The owner, 30 Nov 2026: "Monte Carlo always predicts the default baseline… even though a stock
is in a bullish market or a bearish market, it does not even consider that."

**Today's volatility: filtered historical simulation** (`filtered.rs`, model `"filtered"`).
- **Method:** as in the formula above. GARCH(1,1)-t gives each past day's σ; the
  standardised days are replayed in the same runs as the bootstrap. Each path's variance
  starts at today's (including this session's move so far) and follows the fitted GARCH.
- **Test** (walk-forward): at separate windows from day 500, GARCH is refitted yearly on data
  before each date. The filtered 90% range (400 paths) is compared with past stretches' 5–95%.
- **Rule:** the chart uses the filtered fan at a period only where its coverage is closer to 90% and not
  too narrow (one-sided 1%). Beyond 3 months, nothing is tested and the plain replay is used.
- **Real fixtures** (5 years of daily closes, so few windows at 1–3 months):

| Instrument | 1 day | 3 days | 1 week | 1 month | 3 months |
|---|---|---|---|---|---|
| NIFTY 50, filtered / past | 0.899 / 0.906 | 0.922 / 0.943 | 0.918 / 0.905 | 0.886 / 0.886 | 0.909 / 0.818 |
| S&P 500 | 0.906 / 0.947 | 0.908 / 0.952 | 0.913 / 0.953 | 0.943 / 0.943 | 1.000 / 0.909 |
| Apple | 0.898 / 0.919 | 0.900 / 0.912 | 0.880 / 0.900 | 0.914 / 0.943 | 1.000 / 0.818 |

At short periods the filtered range is nearer 90% (S&P 500: 90.6% against 94.7%), because past
stretches mix calm and stormy days. The test uses 735–753 dates at 1 day but only 11 at 3 months.
Production instruments have ten years, and the chart quotes each instrument's own numbers.

**Bull or bear: a statistical jump model** (`regime.rs`).
- **Fit:** two regimes on standardised features: the 21-day return, the 21-day downside
  deviation, and the log distance from the 200-day average.
  - Each fit alternates dynamic programming (labels) with means (centres).
  - λ is chosen per instrument on the first half of the monthly walk-forward.
- **Labels:** online, from a Viterbi pass over the trailing 250 days ending that day. They never use later data.
- **Forecasts:** the regime forecast of "ends higher" is the share of earlier windows that
  started in the same regime and ended higher; the plain forecast is all earlier windows.
- **Test:** scored by Brier score on the second half of the dates with a one-sided
  Diebold–Mariano test, Holm across the five periods.
- **Rule:** a regime may set the forecast's growth only where it wins there and also on the
  first half. Otherwise it is shown with its record.
- **Checked:**
  - On 20 years of planted calm-rise and stormy-fall years, the online labels agree with the
    truth on more than 75% of days (they lag a switch by weeks). Knowing the regime wins at
    1 month and is used.
  - On random walks it is never used.
  - On the 5-year fixtures of NIFTY, the S&P 500 and Apple it is named (NIFTY: uptrend for
    14 days) but never used at any period: the regime forecast's Brier score was no better
    than the plain one's. This agrees with Huang et al. (2020) [R5].

**The most likely area:** the narrowest price range holding 20% of the simulated endings (a
highest-density interval). The median path is not the most likely one; this range is.

**Not built yet:** conformal correction of the bands [R12, R13]. Filtered replay already
removes most of the short-period miss; conformal correction is next if production
instruments still miss.

## Yahoo against NSE's own closes, and NSE as the fallback (#45)

For an NSE listing, `/bars` compares Yahoo's closes over the last 20 sessions with NSE's own
daily file (the exchange store; `quality::cross_check`).
- **What is compared:** Yahoo's split-adjusted `close` (not the dividend-adjusted close) with
  NSE's unadjusted close.
- **Tolerance:** the larger of one tick (₹0.05) and 0.1%.
- **Left out:** sessions within 3 days of a corporate action, and every session before an action
  inside the window, because Yahoo adjusts the history before a split and NSE's file doesn't.
- **Result:** in `nse_cross_check`, with a quality warning naming each mismatch.

When Yahoo fails, an NSE listing's bars for up to 3 months come from NSE's files, marked
`source: "nse_bhavcopy"` with a note.
- **Close only:** open, high and low are set to the close. The store keeps closes; the full file's
  open, high and low arrive with the warnings work.
- **Up to 3 months only:** longer ranges need the vendor's split adjustments, so they return
  Yahoo's error.

## The planner's track record: replayed on past dates (#163)

`cargo run --release -p gm-api --bin replay_plan` replays `/api/v1/plan`'s planner at
92 month-ends from 2019-03-28 to 2026-10-30, at ₹10,000 and ₹1 lakh, for
3 days, 1 week, 1 month, 3 months and 1 year, with loss limits of 2%, 5% and 15%.
- **No look-ahead:** at each date the planner sees only the 500 days before it, with the same
  market growth (11.5% a year), the same choices and 10,000 futures each, as live.
- **Choices:** the cash-like fund, the NIFTY 50 ETF, the gold ETF, and NIFTY and gold at equal risk.
- **Scoring:** each choice is bought in whole units after the same costs
  (`planner::realise`) and valued with the prices that actually came.
- **Cash-like fund:** the Franklin India Liquid Fund's daily value (AMFI 118577, via
  api.mfapi.in), standing in for the overnight fund and an FD.
- **Left out:** the momentum lean (the NSE store has two years).
- **Counting:** results are averaged over both amounts, so each row has 160–184 cases.

| Period | Loss limit | Pick, average | A third each | NIFTY alone | Cash fund | Pick ≥ third-each | Lost more than the limit |
|---|---|---|---|---|---|---|---|
| 3 days | 2% | +0.1% | +0.1% | +0.2% | +0.1% | 44% | 0% |
| 3 days | 5% | +0.1% | +0.1% | +0.2% | +0.1% | 44% | 0% |
| 3 days | 15% | +0.1% | +0.1% | +0.2% | +0.1% | 45% | 0% |
| 1 week | 2% | +0.1% | +0.2% | +0.4% | +0.1% | 47% | 0% |
| 1 week | 5% | +0.1% | +0.2% | +0.4% | +0.1% | 46% | 0% |
| 1 week | 15% | +0.3% | +0.2% | +0.4% | +0.1% | 52% | 0% |
| 1 month | 2% | +0.5% | +0.7% | +0.7% | +0.5% | 47% | 0% |
| 1 month | 5% | +0.7% | +0.7% | +0.7% | +0.5% | 49% | 1% |
| 1 month | 15% | +0.7% | +0.7% | +0.7% | +0.5% | 53% | 1% |
| 3 months | 2% | +1.5% | +3.1% | +3.0% | +1.5% | 29% | 0% |
| 3 months | 5% | +1.6% | +3.1% | +3.0% | +1.5% | 35% | 1% |
| 3 months | 15% | +3.5% | +3.1% | +3.0% | +1.5% | 54% | 1% |
| 1 year | 2% | +5.8% | +14.6% | +14.5% | +5.8% | 3% | 0% |
| 1 year | 5% | +8.0% | +14.6% | +14.5% | +5.8% | 18% | 0% |
| 1 year | 15% | +14.1% | +14.6% | +14.5% | +5.8% | 62% | 2% |

**What it shows:**
- **The loss limit is kept.** The pick lost more than the limit in 0–2% of cases. Keeping
  the average of the worst 5% of futures within the limit implies a breach rate of at most
  about 5%.
- **A tight limit means cash, correctly.** At 2% every pick was the cash fund.
- **With room to take risk, it does about as well as a simple mix, not better.**
  - At 15% over 3 months it made +3.5% on average against +3.1% for a third each.
  - Over a year it made +14.1% against +14.6%.
  - The planner is a risk-keeper, not a market-beater, and the Plan screen says so with its
    own row of this table.
- **Ties:** "at least as well" counts a tie, because the pick is often the choice it is
  compared with.

## Choices by period and amount (#175)

The planner's choices now depend on the period and the amount (`plan.rs`).
- **Under 126 trading days (about 6 months):** the cash-like fund, the NIFTY 50 ETF, gold, and
  the two at equal risk. There are no single stocks unless you name them, because no tested
  method picks single stocks over days or weeks.
- **From 6 months:** the momentum lean is added. Its number of stocks is set by the amount so
  the DP charges (₹15.93 per stock sold) stay within 0.5% of it.
- **Replay:** the replay above covers every period's choices except the momentum lean, which
  can't be replayed until the NSE store has more than two years.

## Your own holdings: portfolio risk (0.14, #91)
*Removed in 0.39 with the Holdings screen (docs/plans/phase-0.37.md §6); kept as the record of what it did.*


`POST /api/v1/portfolio/analyze` with up to 10 `{symbol, quantity}` pairs (`portfolio::analyze`).
Nothing is stored.
- **Weights:** value today, from the last close × quantity × the currency's rupee rate.
- **History:** on the days every holding traded, the daily return is
  $r_p = \sum_i w_i (e^{r_i}-1)$ with today's weights (rebalanced daily, stated).
- **VaR, ES and the worst fall:** from `risk::measure` on $\ln(1+r_p)$, the same code as for one
  instrument.
- **Who carries the risk:** each holding's share of the volatility is its Euler contribution
  (Tasche 1999), $RC_i = w_i(\Sigma w)_i/(w^\top\Sigma w)$, on the Ledoit–Wolf shrunk covariance.
  The shares sum to 1.
- **One factor:** the first principal component's share of the correlation matrix (as Compare).
- **Currencies:** each holding's returns are in its own currency, so exchange-rate moves are
  left out, and the answer says so.
- **Checked:** against numpy and scikit-learn (`gen_reference.py`, `portfolio_aapl_gspc_nsei`: ₹500
  Apple, ₹300 S&P 500, ₹200 NIFTY) to 1e-9 for historical VaR/ES at 95/99%, both
  volatilities, the shrinkage, each risk share and the first factor.
  - In that example Apple is 50% of the money and 72.5% of the risk.
  - On live data (30 Nov), Reliance 50, HDFC Bank 40, GOLDBEES 500 and Apple 10: Apple was 68%
    of the money and 93% of the risk.
- **Hedge the market part (0.23, #251):** the holdings as one line (`index`) are regressed on
  NIFTY 50's daily log returns (`risk::exposure`, OLS). The slope β is the minimum-variance
  hedge ratio, so selling NIFTY futures worth β × value leaves the least swing, and the share of
  the swing it removes is the regression's R² (Ederington 1979). What is left is the residual
  volatility, the holdings' own risk. Futures track the index closely but not exactly (basis),
  lots are fixed sizes, and a hedge gives up the market's gains while it is on; the app says
  all three, gives no lot count and places no orders. Test: on simulated returns built as
  1.3 × market + own noise, β comes back within 0.05 of 1.3 and R² near its true 0.82.
- **What to do with each (0.23):** each holding's lean and when to sell, as everywhere else.
- **Your mix (0.23):** weights by equal risk (default), equal money or the user's own %
  (`mix::allocate_to`, same whole-share rounding). The mix's risk is now this same analysis of
  the shares as bought (historical worst 5% of days and worst fall), replacing the normal-curve
  1.645σ bad day. Its ₹100 line ("your own index") is shown with NIFTY 50's over the same days.

## A company's figures (0.16, #86, #87)

`GET /api/v1/fundamentals` reads Yahoo's fundamentals time series: about four years of annual
statements and five quarters, as the company reported them, in its own currency. For each year,
`gm_domain::analysis::company::quality` works out the ratios below. Balance-sheet lines are
averaged over the year's start and end; the first year uses its closing figure.
- **Profit on shareholders' money (ROE)** = net income ÷ average shareholders' equity. This is the
  standard definition in financial-statement analysis.
- **Profit on all the money invested (ROIC)** = EBIT × (1 − tax rate) ÷ average invested capital.
  - The tax rate is the year's own: tax provision ÷ pretax income, kept between 0 and 1.
  - Invested capital = total debt + equity − cash: the money the business uses, however it was
    raised.
  - Definition as in Koller, Goedhart & Wessels, *Valuation* (McKinsey).
- **Margins** = gross profit, operating income and net income, each ÷ revenue.
- **Debt to equity** = total debt ÷ equity. **Interest cover** = EBIT ÷ interest expense.
- **Cash conversion** = operating cash flow ÷ net income: is the profit arriving as cash?
- **Owner earnings** (Buffett, Berkshire Hathaway letter for 1986) = net income + depreciation and
  amortisation − capital spending.
  - Buffett takes off only the spending needed to keep the business where it is. Statements don't
    separate that out, so we take off all of it, and the figure errs low.
  - Changes in working capital are left out.
- A ratio is left blank when a line is missing or its denominator isn't positive (negative equity
  has no meaningful ROE). It is never shown as 0.
- **Checked:** RELIANCE.NS's year to March 2026 was worked by hand from Yahoo's figures
  (`company::tests`).
- **Checked against the companies' own reports** (18 Dec 2026, #87), year to 31 March 2026:
  - **Reliance:** profit ₹80,775 crore is the profit attributable to owners. The ₹95,754 crore
    headline also includes minority shareholders' share. Owners' equity ₹9,04,030 crore matches.
    Yahoo's sales (₹10,57,219 crore) are below the ₹11,75,919 crore "gross revenue" headline,
    which includes GST and excise; margins use the lower figure.
  - **TCS:** sales ₹2,67,021 crore, profit ₹49,210 crore and equity attributable to shareholders
    ₹1,07,240 crore (audited Ind AS) all match exactly.
  - **Infosys:** Yahoo has it **in US dollars**, from its US (IFRS) filing.
    - Sales $20,158 million match.
    - Yahoo's profit, $3.31 billion, matches the release: free cash flow of $3,733 million was
      112.6% of profit, so profit was about $3,315 million.
    - Equity $9.78 billion is consistent with ₹92,852 crore at about ₹95 a dollar (the exact
      rate is unchecked).
  - **What the app does with this:** the company card states its amounts in the currency the
    company reports. It says ₹ only for rupee figures, and names the currency otherwise.
  - **Sources:** each company's results release (April 2026) and its consolidated statements.
- **Not yet:** the DCF in #87's scope. It needs a discount rate and a growth path, each with a
  cited source (principle 3), and it comes with the investor formulas (#176).

## The partner's 5-Star Setup, tested on every NSE listing (0.16, #229)

`cargo run --release -p gm-api --bin five_star` (about 30 minutes the first time, while it
downloads NSE's daily files; seconds after that). The results are saved in
`crates/gm-api/src/five_star.json`, which the app quotes. Run on 3 Dec 2026, and again the same
day after adding NSE's weekend sessions (below).

- **Data:** NSE's own daily file for each of 2,953 trading days (1 Jan 2015 – 2 Dec 2026), 12 of
  them weekend sessions, and all 2,819 EQ listings that traded for at least 400 days, including those later delisted, so there
  is no survivorship bias.
  - Prices are adjusted backwards for splits and bonuses wherever the file's previous close
    differs from the last close.
  - NIFTY 50 and NIFTY Smallcap 100 closes come from NSE's daily index file, under all three
    names NSE has used for the Smallcap 100.
- **The setup** is `analysis/setup.rs`, the same code as the app's check. The rules are listed in
  CONSTANTS.md:
  - the trend above the 50- and 200-day EMAs;
  - a 4–8 month base under one high, at most 25% deep;
  - a right side no wider than the base;
  - a mother candle and its inside bar, or a second touch of the high;
  - more volume on up days.
  Only the first close above a base's high counts, only on listings trading at least ₹1 crore a
  day, and only from 2016.
- **Exits:**
  - the book's: half at 3R, breakeven after +3.5%, the rest on a close under the 10-day EMA;
  - the call's: +10% within 2 days, else a close under the 10-day average;
  - fixed targets from 1:1 to 1:8.
  - In every exit, a gap fills at the open, a day touching both stop and target counts as the
    stop, and 0.25% is taken off each round trip.
- **Benchmark:** for each trade, 20 listings drawn at random from those trading that day (seeded),
  bought at the same open with the same stop distance and exit.
- **Luck:** the deflated Sharpe ratio (Bailey & López de Prado 2014) over all 27 exit and filter
  combinations, and the two halves of the sample (split at 2020-12-01).

**Results.** 2,918 first breakouts on liquid listings; 141 pass the whole checklist, about 13 a
year across the exchange.

| Filter | Exit | Trades | Won | No-edge win | Mean R | Random entries | Setup minus random (±2 SE) | Deflated Sharpe |
|---|---|---|---|---|---|---|---|---|
| none | book | 141 | 23% | – | −0.19 | −0.08 | −0.11 (±0.18) | 0% |
| none | 1:3 | 141 | 31% | 25% | +0.12 | +0.04 | +0.09 (±0.33) | 1% |
| NIFTY > 10 EMA | 1:3 | 114 | 35% | 25% | +0.30 | +0.07 | +0.23 (±0.37) | 10% |
| NIFTY and Smallcap > 10 EMA | book | 105 | 26% | – | −0.14 | +0.08 | −0.22 (±0.21) | 0% |
| NIFTY and Smallcap > 10 EMA | 1:2 | 105 | 44% | 33% | +0.26 | +0.08 | +0.18 (±0.30) | 15% |
| NIFTY and Smallcap > 10 EMA | 1:3 | 105 | 36% | 25% | +0.34 | +0.20 | +0.14 (±0.38) | 16% |

- **No edge from the pattern.**
  - With the book's market filter, the fixed targets win more often than the no-edge line
    1/(1+R) and make money after costs.
  - Random listings bought on the same days with the same stops do about as well, so the gain is
    the market filter's timing, not the stock picked.
  - No combination beats random entries by more than its noise. The widest gap, NIFTY's filter at
    1:3, is +0.23R ± 0.37. The best deflated Sharpe ratio is 16%, far below the 95% a finding
    needs.
  - Under the filter both halves of the sample made money, but the second half much less (+0.68R,
    then +0.19R a trade at 1:3 with both filters).
- **The book's exit and the call's are the two worst tested.** A close under the 10-day average
  comes soon after a breakout and cuts winners before 3R; fixed targets do better under every
  filter.
- **The market filter:**
  - Breakouts with NIFTY under its 10 EMA failed (stopped before ever being up 1R) 59% of the
    time against 46% above it, which is the book's direction, but z = 1.2 on 27 trades is not
    enough.
  - Random entries also did better on filtered days, so the filter's value, if real, is about
    the market, not the setup.
- **Sensitivity** (book exit, no filter):
  - Shallower bases did no better: 15% deep gave 15 trades, mean R +0.01; 25% gave −0.19;
    35% gave 259 trades, −0.04.
  - Tighter right sides did worse: the tightest tenth gave 34 trades, mean R −0.28; no tightness
    rule gave 419 trades, −0.03.
- **Minimum R:R (the call's question).** Under the filter, every target from 1:1.5 to 1:8 clears
  its break-even win rate, but none beats random entries. The R:R choice sets how often a trade
  wins, not whether there is an edge.
- **What the app does with this.** The Setup check (#230) and the 5-Star watch (#231) show the
  checklist and these numbers. They give no Buy call, because the setup has no proven edge on NSE
  (principle 1).
- **Weekend sessions.** The first run read weekdays only. It missed the 12 sessions NSE held on a
  weekend: Diwali's Muhurat hour, Budget-day Saturdays and Sundays, and 2024's disaster-recovery
  Saturdays. The next day's previous close then looked like a split, which rescaled the earlier
  prices by that session's move. With them, the filtered 1:3 row went from +0.22R to +0.34R
  (random entries from +0.15R to +0.20R), and the best deflated Sharpe from 20% to 16%. The verdict
  stands.
- **Limits:**
  - "Shallow" and "tight" are our readings of chart words; the sensitivity rows show how much
    they matter.
  - The book's relative-strength and fundamentals checks are not in the scan yet (#86, #176).
  - 131 trades is a small sample, which is why each answer carries its ±2 standard errors.

## Asset classes and real costs (0.18, #257)

`gm_domain::asset::classify` sorts every instrument into a share, an ETF or fund, an index, a
currency, a metal, energy, another futures contract, or crypto. It uses Yahoo's instrument type,
the symbol (`=X`, `=F` with a table of metal and energy codes, `^`) and the name (Indian ETFs
are typed "EQUITY" by Yahoo).

**Costs follow the way a resident of India would hold it.** Every rupee result uses the class's
own round trip (`asset::costs`): profit or loss, the mountain, goals, and the "does a rule beat
its costs" test. Sources and arithmetic are in CONSTANTS.md.
- **Shares, ETFs, and gold and silver** (held through NSE ETFs): NSE delivery, 0.25% plus the DP
  charge.
- **Currencies:** NSE currency futures, 0.072% (no STT).
- **Copper, aluminium, WTI crude and natural gas:** MCX futures, 0.088%.
- **Crypto** keeps the share rate until an Indian exchange's fee schedule is confirmed.

**What a resident may hold.** RBI lets residents deal in forex only with authorised persons and
on RBI-authorised platforms or the recognised exchanges. So only the pairs listed on NSE and BSE
are "tradable in India":
- the rupee against the dollar, euro, pound and yen;
- euro-dollar, pound-dollar and dollar-yen.

The rest are "watch only". Each instrument page says how it can be held: a pair, an ETF route,
MCX futures, or watch only.

**Data.**
- Only shares and funds split, so a jump in a currency, futures or index series is never "split
  adjusted". A futures contract roll stays as the move it is.
- A price at or below zero (WTI crude, −$37.63 on 20 Apr 2020) can't be taken through returns.
  The day is left out and listed with the bad prints.

**Live or not.** The quote reports how old its last trade is while the market is open. Past a
minute the app says "this price is N min old" instead of "live": BSE comes about 15 minutes late,
CME futures about 10, and a share nobody is trading has no fresh price either.

## Results in rupees for foreign-currency instruments (0.18, #258)

An Indian holding gold futures, crude, crypto or a US share gets back the price's move *and* the
currency's move.
- **How the series is built.** `gm_domain::fx::in_rupees` multiplies each day's price by that
  day's rate from Yahoo's `{CUR}INR=X`. Markets and currencies keep different holidays, so a
  missing rate day uses the last rate known. Days before the first rate are left out.
- **What uses it.**
  - Every ₹ figure: the profit-or-loss rows, the mountain, the chance of profit and goals. These
    rows are rebuilt from the rupee returns, with the same past stretches and 3-month
    jump-diffusion as before (`validation::chance_checks`).
  - The pasted-holdings risk.
  - The rest of the page (swings, models, the advice) stays in the instrument's own currency, and
    the page says so.
- **Exceptions.**
  - Currency pairs aren't converted: USD/INR already is the rupee view.
  - London prices in pence use the pound's rate × 0.01.
- **Checked.** A dollar asset flat in dollars shows exactly the dollar's move in rupees, worked by
  hand (`fx::tests`).

## Markets as a physical system (0.19)

Explained in [PHYSICS-OF-MARKETS.md](PHYSICS-OF-MARKETS.md). NSE-wide results come from
`cargo run --release -p gm-api --bin physics`. It reads NSE's daily files from the 5-Star study's
cache and covers liquid shares: ₹1 crore a day or more, four years or more. Returns come from
NSE's own previous close (split-adjusted by the exchange). Moves beyond a halving or doubling are
dropped.

### Brownian check and diffusion (`diffusion.rs`, #263)
- **Brownian check.** Three yes/no answers at 5%, each read off a test the report already runs:
  - independent steps: Ljung-Box on returns;
  - bell-shaped: Jarque-Bera;
  - steady size: Ljung-Box on squared returns.
- **DFA exponent H** (Peng et al. 1994), on returns and on |returns|:
  - non-overlapping windows of 10–160 days, ×√2 apart; a window size is used only with ten
    windows;
  - a linear trend in each window, and the slope of log F(n) on log n;
  - matches `nolds.dfa(overlap=False, order=1, fit_exp="poly")` to 1e-9 on AAPL, the S&P 500 and
    NIFTY;
  - recovers H ≈ 0.5 for white noise, > 1.3 for a random walk's levels and < 0.3 for alternating
    steps, and shows long memory in regime-switching volatility.
- **√t ranges.** From each date with 500 days behind it, the 90% range for h days is
  h·m + √h·(q05 − m) to h·m + √h·(q95 − m), from the window's 1-day quantiles and mean. It is
  checked on non-overlapping stretches, with at least 30 needed. In "Is the maths real?" it fails
  when it holds significantly less than 90% (`held_z`, as the other ranges).
- **NSE, 2015–2026, 1,185 liquid shares (run 4 Dec 2026):**

  | Measure | Result |
  |---|---|
  | Independent steps | 51% |
  | Bell-shaped | 0% |
  | Steady size | 13% |
  | All three | 0% |
  | H of moves, p10/p50/p90 | 0.46 / 0.50 / 0.56 |
  | H of size, p10/p50/p90 | 0.60 / 0.66 / 0.73 |
  | √t ranges held, 1 week / 1 month / 1 quarter | 88% / 86% / 83% (aimed 90%) |

### Fat tails (`tails.rs`, #264)
- **Power-law tail of the losses** (Clauset, Shalizi & Newman 2009).
  - ζ = n / Σ ln(x/x_min), by maximum likelihood.
  - x_min is the data value minimising the KS distance between the empirical i/n and the fitted
    CDF, keeping at least 50 points.
  - At a given x_min, matches the `powerlaw` package to 1e-6 on AAPL, the S&P 500 and NIFTY. Its
    own x_min search isn't used as a reference: its optimiser stalls at α = 3.0 for some x_min,
    where the closed form gives 3.6.
- **Generalised Pareto** on losses beyond the 95% point of all days' losses, by maximum likelihood
  (Nelder-Mead on ξ and ln β).
  - Agrees with scipy's `genpareto.fit(floc=0)` to 1e-3.
  - Gives VaR and ES at 99% and 99.9% (McNeil & Frey 2000).
- **Backtest:** each day's 99% limit comes from the 500 days before it, refitted every 21 days,
  against replaying the window's 99th percentile loss. Then Kupiec and Christoffersen.
- **NSE, 1,185 liquid shares (run 4 Dec 2026):**
  - ζ, 10th / 50th / 90th percentile: 2.3 / 2.9 / 3.7.
  - Pooled losses in units of each share's own standard deviation (x_min searched among the
    largest 20,000): ζ = 3.19 above 3.3, on 9,408 points.
  - The 99% limit passed for 55% of shares with EVT and 59% with replaying the past. EVT doesn't
    earn a place in the limits.

### Random matrices (`rmt.rs`, #265)
- **Spectrum:**
  - the correlation's eigenvalues, from `multi::sym_eigen`, the Jacobi solver already checked
    against numpy through the compare reference;
  - the Marchenko-Pastur bounds (1 ± √(N/T))²;
  - the count above λ+, the largest eigenvalue's share of the trace, and each real pattern's
    inverse participation ratio Σv⁴.
- **Clipping:** eigenvalues at or below λ+ are replaced by their average, the matrix is rebuilt
  and its diagonal reset to 1 (Laloux et al. 1999).
- **NSE study (`bin/physics`):**
  - the 200 most liquid shares with a return on every day of the window, leaving out shares with
    more than 5% still days (price-limit or suspended);
  - a spectrum over the last 750 trading days;
  - rolling windows of 250 days to estimate and 63 to hold a minimum-variance mix, with raw,
    Ledoit-Wolf and clipped correlations, each with the window's own volatilities.
- **Run 4 Dec 2026:**
  - 9 of 200 eigenvalues above λ+ = 2.30, and a market mode of 28%;
  - realised risk over 42 windows: raw 20%, Ledoit-Wolf 12%, clipped 11% a year.

### Mechanics: market impact (`impact.rs`, #266)
- **Square-root law:** impact = Y·σ·√(Q/V), with Y = 1 (Tóth et al. 2011; Bouchaud et al. 2018,
  ch. 12: Y is about 0.5 to 1).
  - σ is the last year's daily standard deviation, and V the median daily traded value.
  - Shown on Plan's orders, from the NSE store, and on the Setup card, from Yahoo's bars.
- **Amihud (2002):** the mean of |r| / value, per ₹1 crore. **Corwin & Schultz (2012):** the spread
  from two days' highs and lows, with negative estimates set to 0. Both are checked by hand in
  tests.
- **NSE, 1,185 liquid shares (run 4 Dec 2026):**
  - median impact 0.077% for ₹1 lakh, 0.245% for ₹10 lakh and 0.77% for ₹1 crore;
  - Spearman rank correlation of Amihud and the Corwin-Schultz spread: 0.61.

### Statistical mechanics (`statmech.rs`, #267)
- **Permutation entropy** of order 3, normalised by ln 6 (Bandt & Pompe 2002). Ranks use a stable
  sort. Matches `ordpy.permutation_entropy(dx=3)` to 1e-9.
- **Negentropy:** ½ ln(2πeσ²), with σ² the population variance, minus Vasicek's (1976) spacing
  entropy with m = ⌊√n + ½⌋. Matches `scipy.stats.differential_entropy(method="vasicek")` to
  1e-9.
- **Temperature and herding (`bin/physics`):**
  - on each day with 100 or more liquid shares trading: the equal-weighted mean return, the
    cross-sectional standard deviation, and the share moving with the mean;
  - **forecast test:** on non-overlapping 21-day months after 500 days, an OLS of the next month's
    realised market volatility on the last month's, with and without the last month's mean
    temperature, refitted on all earlier months (from 30); then Diebold-Mariano on the squared
    errors.
- **Run 4 Dec 2026:** mean temperature 2.44% a day; herding 65%; over 86 months, temperature
  changed the squared error by +2% (p 0.49), so no edge.

### Aftershocks (`aftershock.rs`, #268)
- **Big falls:** a day at or below the series' 1% quantile, at least 63 days after the previous
  counted fall, with 60 days after it.
- **Excess:** each of the next 60 days' |r|, divided by the series' mean |r|, minus 1, averaged
  over falls. In `bin/physics` it is pooled over all liquid shares' falls, sorted by date, with
  the earlier half to fit and the later half to judge.
- **Fits:** OLS of ln excess on ln t (Omori) and on t (exponential, GARCH(1,1)'s shape), on days
  with positive excess.
- **Judging:** squared error on the later half, on the log scale (positive days) and on the plain
  scale (all days). A law wins only on both.
- **Run 4 Dec 2026:**
  - 14,902 falls, split at 12 Mar 2021, p = 0.71;
  - log scale: power 110, exponential 120; plain scale: power 1.16, exponential 1.01;
  - no winner, so GARCH is unchanged.

## The lean (0.20, `lean.rs`, #275)
- **Votes on day t:**
  - **trend:** close above its 200-day mean;
  - **momentum:** P_{t−21}/P_{t−252} > 1;
  - **swings:** EWMA σ (λ 0.94, seeded with the first squared return) × `KEEP_ABOVE` (0.95)
    above the σ of the previous ≤750 returns counts against;
  - **big fall:** a return at or below the 1% quantile of those ≤750 returns in the last 21
    days counts against;
  - news and the 5-Star check are today only.
- **Action:**
  - Buy now if trend and momentum are for, the swings calm, no big fall and no strong bad news;
  - Avoid if trend and momentum are against, or the trend is against after a big fall;
  - otherwise Wait.
  - A proven call (signals' `Basis::Proven`) replaces the lean.
- **Record:** if today's four votes matched fewer than `MIN_MONTHS` × 21 past days, days with
  the same trend and momentum are used instead (`matched` says which). Among past days whose
  month has finished, the share with
  P_{t+21}/P_t − 1 > `ROUND_TRIP_COST` among days with today's four historical votes, against all
  days. The Wilson range uses ⌊days/21⌋ separate months.
- **NSE (`bin/physics`, run 4 Dec 2026; liquid shares, closes chained from close/prev_close):**

  | Days | Rose more than costs within a month | Average month after costs | Days counted |
  |---|---|---|---|
  | Buy now | 53.3% | +2.27% | 730,822 |
  | Wait | 50.7% | +1.60% | 926,768 |
  | Avoid | 49.5% | +1.05% | 833,432 |
  | Any day | 51.0% | +1.61% | 2,491,022 |

  Buy now is first in both halves: 54.3% before 2021, 52.7% from 2021. Survivorship flatters
  every row. The day counts overlap.
- **The trade (`lean::todo`, `lean::replay`, 5 Dec 2026):** every instrument, whatever its
  lean, is offered the same trade: buy at today's close, sized by `sizing::position` so the stop
  costs `RISK_NORMAL` (0.6%) of ₹10 lakh. It is replayed on every past day whose month has
  finished, two ways, after `ROUND_TRIP_COST`:
  - **hold:** P_{t+21}/P_t − 1;
  - **with the stop:** sold at the first close at or below the stop (the 200-day average, or
    `MAX_STOP` 4% under the price, whichever is closer), else after 21 days.

  On the days that match today (the same rule as the record), `TradeRecord` gives for each way
  the share in profit (Wilson range over separate months), the average win and loss and their
  ratio, the average result, and the 95th and 5th percentiles, each beside the same on any day.
  On NSE (same shares and days as above):

  | Days | Held a month: in profit, average | With the stop: in profit, average |
  |---|---|---|
  | Buy now | 53.3%, +2.27% | 39.2%, +1.47% |
  | Wait | 50.7%, +1.60% | 35.0%, +0.87% |
  | Avoid | 49.5%, +1.05% | 35.4%, +0.72% |
  | Any day | 51.0%, +1.61% | 36.4%, +1.00% |

  Tried and dropped, same data:
  - **A target at three times the risk** (`setup::PARTIAL_R`) cut the Buy-now trade to +0.28%:
    it caps the winners.
  - **Turning a Buy now into Wait when the instrument's own trade lost money on days like
    today** (only months finished by then) made Buy-now days worse: +1.92% held a month instead
    of +2.27%. One instrument's own record is too small a sample to choose with, so it is shown
    for the size of wins and losses, and the lean comes from the shared rule.

- **When to sell (0.23).** Every lean names its exit, on every screen: "Buy now → sell by 6 Jan,
  or sooner if it closes below ₹2,444". The stop is `lean::stop_for` (the 200-day average, or 4%
  under the price, whichever is closer). The date is 21 weekdays after the last close, the month
  every lean figure is measured over (`lean::HORIZON`; NSE holidays are not counted, so the date
  can fall a day or two early). Holders of a Wait are told to keep it and sell below the stop;
  holders of an Avoid to sell or trim.

## Classic indicator rules on every bar size (0.31, `timeframe.rs`, CHART-TO-QUANT §22)
- **Indicators:**
  - RSI(14) with Wilder's smoothing: 100 − 100 / (1 + average gain / average loss);
  - MACD = EMA12 − EMA26, signal = EMA9 of MACD;
  - Bollinger bands = SMA20 ± 2 population standard deviations;
  - EMA with α = 2 / (n + 1);
  - ATR(14) with Wilder's smoothing: ATRₜ = (13·ATRₜ₋₁ + TRₜ) / 14.
- **Trades:**
  - one position at a time;
  - longs only above the 200-bar EMA, shorts only below;
  - a stop 1.5 ATR from the entry, with a bar that opens past it filled at its open;
  - the stop is checked before any target in the same bar;
  - out at the rule's own exit or the time limit (the session's last bar; five days on 1-hour
    and 4-hour bars).
  - Result = side × (exit − entry) / entry − round-trip cost.
- **Scoring:**
  - t of per-period averages (days for intraday bars, months for 1-hour and 4-hour);
  - both halves positive;
  - against a placebo of one random entry per trade, on the same side and held as long, with
    the t of the per-period difference ≥ 2;
  - a deflated Sharpe ratio (Bailey & López de Prado 2014) across all 270 variants ≥ 0.95.

## The lean's live record (0.32, `lean_record.rs`)
- **Recording:** once per NSE day, every share trading ₹1 crore on a typical day (no ETFs) with its
  lean.
- **Scoring:** after 21 sessions, each group's average return minus the average recorded share's,
  from NSE's daily files. This is the same benchmark as `bin/lean_study`.
- **Reading it:** consecutive days overlap by 20 sessions, so the line is a running average, not an
  independent test; the 2016–26 study is the test.

## The holder rule's no-trade band (0.33, `track_record_band`, `bin/holder_band`)
- **The rule:** at each weekly check, exposure moves to min(1, usual vol / forecast vol) only
  when it is at least 30 points away (Davis & Norman 1990: with proportional costs, trade only
  outside a band).
- **Chosen by a rule written beforehand** (`docs/plans/phase-0.33.md`). On 1,361 NSE shares
  2016–26, it kept more of the worst-fall saving than trading every week (+3.6 against +2.7
  points, median) at the same Sharpe, with about 1 change a year instead of 21.
- **On screen:** "Sell some" shows only past the band; a smaller cut reads "Keep it all", with
  the reason.
- **The retest (0.34):** the band was chosen on 2016–26, so it is retested only on days after the
  choice. `holder_band --since 2026-12-17` warms the rule up on the years before and scores only
  the new days (`track_record_band_since`); the weekly validate workflow adds the table to its
  Saturday summary. Fixed on 17 Dec 2026: after 120 NSE sessions or more (around June 2027),
  switch to 20% only if it beats 30% on both median worst-fall saving and median Sharpe;
  otherwise keep 30%.

## One maths library, and the numbers it moved (0.37, #375)
- **Why:** each study and screen had written its own maths:
  - four EWMA seeds;
  - σ divided by n in places and by n−1 in others;
  - a normal 1.645 beside Student-t;
  - 252 against 250 trading days;
  - two ATRs and three RSIs;
  - costs typed in several files.
  Two screens could therefore disagree about the same share.
- **Now one implementation each:**
  - `volatility::ewma_step`;
  - `numeric::{variance, population_variance, std_err, t_stat, quantile_sorted, Z_975}`;
  - `indicators::rsi_series` (with `signals::rsi_series` as a wrapper);
  - `indicators::mean_true_range` (the simple-mean ATR the chart signals were tested with) and
    `timeframe::atr_wilder`;
  - costs in `asset.rs`.
- **Sessions a year, measured:**
  - NSE's daily files hold 247.8 sessions a year over 2016–2025, so NSE uses 248. The US
    calendar is 252, and currency pairs 260 (a bar every weekday).
  - `asset::sessions_a_year(symbol)` picks the right one. A yearly swing on an NSE share is
    √(248/252) ≈ 0.99 of the old figure.
- **The screen's bad day:**
  - **Before:** σ × 1.645, the normal 95% point. NSE returns have fat tails, so that understates
    falls.
  - **Now:** the share's own 5th-percentile daily return over the past year. It assumes no
    distribution.
- **The news-weight bar:** mean ÷ standard error is now compared with Student t's 97.5% point
  at n − 1 degrees of freedom (2.045 at the minimum n = 30), not the normal 1.96.
- **The lean's swings vote:** it uses the sample σ (n − 1).
  - **Re-run on NSE's files:** Buy now +0.83% a month (t 2.9) against the quoted +0.84%;
    Avoid −1.00% (t −5.6), unchanged. The record holds.
- **Guard:** `typed_statistics_and_calendar_numbers_live_only_in_constants` (docs/FAILURES.md 4b).


## The replay engine and the evaluation kit (0.38, `replay.rs`, `evaluate.rs`, #379, #380)
- **Replay:** a strategy sees only the bars up to now, and has no other path to the data.
  - Fills at the next open, gaps included; stop orders fill at their level, or the open when it
    gapped past.
  - A protective stop sells at the stop on a touch, or at the open on a gap; on the entry bar a
    touch counts as stopped (the order inside a bar is unknown).
  - Costs are taken once a round trip.
  - Size: the level's risk ÷ (entry − stop + costs), capped by its leverage.
  - The day's loss limit stops new entries; a day can overshoot it by at most one trade's risk.
  - A short earns (entry − exit) ÷ entry.
- **The bar rises with tries:** |t| ≥ Φ⁻¹(1 − 0.05 / (2m)), with m the total in
  `docs/tries.json`: 698 through §25, so 3.97. Holm's step-down is used where several results
  are judged together.
  - Results set before the ledger keep the bars they were judged at, each named in its
    CHART-TO-QUANT section. The NSE lean's t 2.9 is under 3.97; it stays as the owner froze it
    (AGENTS principle 1), shown outlined as "Not a proven edge".
- **Clustered t** (Petersen 2009): var = G/(G−1)·Σ_g(Σ_{i∈g} e_i)²/N², as statsmodels gives it.
- **Segments:** the mean in each of k consecutive periods, and how many were positive.
- **CPCV** (López de Prado 2018): every choice of test groups. Training observations within the
  gap of a test group are dropped, both before (purge) and after (embargo).
- **PBO** (Bailey et al. 2017): over every half of s groups, the in-sample best variant's
  out-of-sample rank ω = rank/(N+1); PBO = share of ln(ω/(1−ω)) ≤ 0.
- **Placebo:** p = (1 + draws of n random entries with a mean at least as high) ÷ (1 + draws),
  seeded.
- **Capacity:** the daily amount at which the square-root impact costs half the edge,
  Q = V·(edge / (2Yσ))².
- **Checked:**
  - Bonferroni against scipy;
  - Holm and the clustered t against statsmodels;
  - PBO against a numpy CSCV written from the paper (`reference.json` → `checks.evaluate`);
  - the opening-range rule through the engine against §20's own code, on 2,000 seeded days.
