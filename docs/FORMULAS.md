# The formulas, from first principles

**Who this is for:** anyone who wants to know *why* the app's numbers are what they are.

**How each entry is written:**
1. **The plain idea:** said so a newcomer gets it (the Feynman test).
2. **From first principles:** the steps from what we assume to the formula, none skipped.
3. **What it assumes, and when that fails.**
4. **How the app uses it.**
5. **Where it's checked:** the test, and the independent library behind it.
6. **References:** `[R#]` in [REFERENCES.md](REFERENCES.md), each checked.
7. **The evidence** on NSE and the US.

The detail of each study is in [METHODOLOGY.md](METHODOLOGY.md); the physics ideas are in
[PHYSICS-OF-MARKETS.md](PHYSICS-OF-MARKETS.md); the trading ideas, with their tests, are in
[CHART-TO-QUANT.md](CHART-TO-QUANT.md). This page links to them instead of repeating them.

**About the checks:**
- Every formula in `gm-domain` is meant to be checked against an independent implementation
  (scipy, statsmodels, arch, numpy), whose values are in `crates/gm-domain/tests/fixtures/reference.json`
  (made by `scripts/gen_reference.py`).
- Where that check is still missing, the entry says so: #376 added them for the deflated Sharpe,
  the target-first chance, the chance of a fall and Wilder's ATR. The rest come with their code
  (#379–#381).

**Notation:**
- **Returns** are log returns, r = ln(Pₜ/Pₜ₋₁).
- **Φ** is the standard normal distribution function and Φ⁻¹ its inverse.
- **σ** is volatility per period; **μ** is drift per period.
- **"A year"** is the market's sessions a year (`asset::sessions_a_year`): NSE 248 (measured,
  2016–2025), US 252, currency pairs 260.

---

## 1. Random walks and stochastic calculus

### 1.1 Brownian motion: why prices spread out like √t
1. **Idea:** a price nudged by many small, independent shocks wanders. Its spread grows with the
   square root of time, not with time: four times the horizon, twice the range.
2. **First principles:**
   - Let a day's return be the sum of many small independent shocks.
   - By the central limit theorem the sum is close to normal, whatever each shock looks like.
   - Independence means variances add: over T days Var = Tσ², so the standard deviation is σ√T.
   - In the limit of ever smaller, ever more frequent shocks this is Brownian motion W: W(t+s) −
     W(t) ~ N(0, s), with independent increments (Bachelier 1900; Einstein 1905).
3. **Assumes:** independent increments and constant variance. Real returns have volatility
   clusters and fat tails, so the app tests the assumption rather than trusting it (1.1's
   evidence).
4. **Used:** the √t ranges (`diffusion.rs`); the spreading fan on Instrument; every Monte Carlo
   path.
5. **Checked:**
   - `diffusion::dfa` against nolds (`reference.json`);
   - the Brownian check (Ljung-Box, Jarque-Bera, variance ratio) against statsmodels.
6. **References:** PHYSICS-OF-MARKETS §1–2 and their [R#].
7. **Evidence:** on NSE, 0% of shares pass all three random-walk tests: returns cluster and have
   fat tails. The √t rule still gives ranges that hold out of sample at short horizons
   (METHODOLOGY "Markets as a physical system").

### 1.2 Geometric Brownian motion and Itô's lemma: why the typical result trails the average
1. **Idea:** prices grow by percentages, not by rupees. Swings cost growth: +10% then −10% leaves
   you at 99%. So the middle outcome grows more slowly than the average daily gain suggests.
2. **First principles:**
   - Model the price as dS = μS dt + σS dW (geometric Brownian motion).
   - To find what ln S does, expand f(S) = ln S to second order: df = f′ dS + ½ f″ (dS)².
     - Here f′ = 1/S and f″ = −1/S².
     - (dS)² = σ²S² (dW)², and in Itô calculus (dW)² = dt: the squared shock doesn't vanish; it
       becomes time.
   - So d ln S = (μ − σ²/2) dt + σ dW.
   - The log price drifts at μ − σ²/2: the **volatility drag**. The median price grows at
     e^{(μ−σ²/2)t} while the mean grows at e^{μt}.
3. **Assumes:** constant μ and σ, and no jumps. Jumps and changing volatility are handled by 1.7
   and §3.
4. **Used:**
   - the Monte Carlo fans (`montecarlo.rs`);
   - the long-run drag (`stochastic_models::volatility_drag`);
   - why the app quotes the most probable value, not only the average (METHODOLOGY "The most
     probable result").
   - **Consistency check (0.37 audit):** `sizing::target_first` takes the drift of *log* returns,
     which already includes the −σ²/2. Mixing in the arithmetic drift would be the classic error,
     and the code doesn't.
5. **Checked:** the Monte Carlo is checked by its stated simulation error
   (`the_stated_simulation_error_holds`) and seed determinism. The drag has no library reference
   yet (#376).
6. **References:** Itô's lemma in any stochastic calculus text, e.g. Karatzas & Shreve (1991),
   *Brownian Motion and Stochastic Calculus*.
7. **Evidence:** NIFTY 50's 10-year mean daily return against its median shows the drag directly
   (METHODOLOGY "Long run against a fixed deposit").

### 1.3 The reflection principle: the chance noise alone touches your stop
1. **Idea:** if a price is pure noise, the chance it touches a level below you at *some point*
   before time T is exactly twice the chance it *ends* below that level.
2. **First principles (zero drift):**
   - Take any path that touches the level −d before T.
   - Reflect the part after the first touch in the line at −d.
   - Each path that touches and ends above −d pairs with exactly one path that ends below it, with
     the same probability, because Brownian increments are symmetric.
   - So P(min over [0,T] ≤ −d) = 2·P(W_T ≤ −d) = **2Φ(−d/(σ√T))**.
   - **With drift μ:** P(min ≤ −d) = Φ((−d − μT)/(σ√T)) + e^{−2μd/σ²}·Φ((−d + μT)/(σ√T)).
3. **Assumes:** continuous monitoring, no jumps, constant σ.
   - Bars are seen only at their close, so 1.6 corrects for that.
   - A gap opens straight through a stop, so the replays measure how often that happened.
4. **Used:**
   - **The stop distance:** the level allows a noise stop-out chance q (Safe 10%, Medium 20%,
     Aggressive 30%).
   - Solving 2Φ(−d/(σ√T)) = q gives **d = σ√T·Φ⁻¹(1 − q/2)**, with σ forecast for the holding
     time T (§3).
5. **Checked:** to be added with its code (the stop distance, #381): closed form against a seeded simulation.
6. **References:** Karatzas & Shreve (1991); any first-passage text.
7. **Evidence:** §26 test A checks whether the stated noise stop-out chance comes true on NSE and
   US minutes.

### 1.4 The scale function: the chance of reaching the target before the stop
1. **Idea:** with no edge, the chance of hitting a target before a stop is just how far the stop
   is, divided by the total distance. A 1:3 trade wins 1 time in 4. An edge (drift) tilts that.
2. **First principles:**
   - Let h(x) be the chance of reaching the target a above the entry before the stop b below,
     starting from x.
   - Over a tiny step, h must equal its own expected value one step later (it's a martingale),
     and Itô's lemma turns that into ½σ²h″ + μh′ = 0.
   - Solve it with h(−b) = 0 and h(a) = 1:
     **h(0) = (1 − e^{2μb/σ²}) / (e^{−2μa/σ²} − e^{2μb/σ²})**.
   - With μ = 0 the equation is h″ = 0, a straight line: h(0) = **b/(a+b)**, so 1/(1+R) for a
     1:R trade.
3. **Assumes:** the same as 1.3, and a known μ. The app's μ is uncertain, so it uses tested drifts
   only, and §2.4 says how sure to be.
4. **Used:**
   - `sizing::target_first` for the 5-Star card and the planner's odds;
   - **the tracker's live odds:** h evaluated at today's price is a martingale, so the chance can
     be updated each bar (§2.1).
5. **Checked:** against the scale function computed independently in Python, and Python's own
   simulation within 1.5 points (`target_before_stop_matches_the_scale_function_and_a_simulation`,
   #376). The simulation sits slightly above in every case: checked every 1/100 day, it misses
   touches (1.6).
6. **References:** Karlin & Taylor (1981), *A Second Course in Stochastic Processes*, ch. 15.
7. **Evidence:** CHART-TO-QUANT §7: 1:3 trades won 36% against the 25% no-edge rate, yet no
   target beat random entries.

### 1.5 The Brownian bridge: was the stop touched between two prices we saw?
1. **Idea:** you saw the price at 10:00 and at 10:05, both above your stop. It may still have
   dipped through the stop in between, and the closer both prices are to the stop, the likelier
   that is.
2. **First principles:**
   - Fix both ends: x at the start and y at the end, Δt apart (a Brownian bridge).
   - Reflect as in 1.3, but now the end is fixed, so the count compares two bridge densities.
   - The ratio is **P(min ≤ b | x, y) = exp(−2(x − b)(y − b)/(σ²Δt))** for x, y > b.
3. **Assumes:** Brownian motion inside the bar. A bar's recorded low already shows the touch, so
   the bridge matters only where just the open and close are known.
4. **Used:** stop odds when only closes exist, and forecasts of touches inside the next bar. The
   replays read touches from each bar's low, which is exact.
5. **Checked:** to be added with its code (#381): closed form against simulation.
6. **References:** Karatzas & Shreve (1991); Broadie, Glasserman & Kou (1997).
7. **Evidence:** §26 test A.

### 1.6 The Broadie–Glasserman–Kou correction: a stop watched once per bar
1. **Idea:** if you only look once a minute, you miss some touches. A stop checked at bar closes is
   effectively a little *further* away than it looks.
2. **First principles:**
   - Compare continuous monitoring with m checks at spacing Δt.
   - The error comes from the overshoot at the first crossing, and its expected size is
     β·σ·√Δt, with β = −ζ(½)/√(2π) ≈ **0.5826** (ζ is Riemann's zeta function).
   - So a continuous formula applies to discrete checks if the level is moved away by
     e^{βσ√Δt}. The error is O(1/m).
3. **Assumes:** Brownian motion between checks.
4. **Used:** the stop odds for 1-, 5- and 60-minute bars: the level is shifted before using 1.3
   or 1.4.
5. **Checked:** to be added with its code (#381): simulation at fixed seeds.
6. **References:** Broadie, Glasserman & Kou (1997), *Mathematical Finance* 7(4), 325–349,
   doi:10.1111/1467-9965.00035.
7. **Evidence:** §26 test A compares the odds with and without it.

### 1.7 Merton's jump-diffusion: sudden moves
1. **Idea:** prices sometimes jump (results, policy, shocks). A model with only smooth noise
   underrates those days.
2. **First principles:**
   - dS/S = μ dt + σ dW + (J − 1) dN, where N counts jumps (Poisson, rate λ a day) and ln J ~
     N(μ_J, σ_J²).
   - A day's log return is then a Poisson mixture of normals, and its likelihood is a sum over
     the number of jumps (truncated at 5 a day).
3. **Assumes:** jumps independent of each other and of the noise.
4. **Used:** the 3-month range (`stochastic_models.rs`): it was the only model that earned its
   place there.
5. **Checked:** behavioural only (fit and quantiles on simulated data). A library reference is
   to be added (#376).
6. **References:** Merton (1976), *J. Financial Economics* 3, 125–144.
7. **Evidence:** NIFTY 50's 3-month 9-in-10 range held 89% of the time against 85% for past
   stretches (METHODOLOGY "Stochastic models judged on risk").

---

## 2. Conditional probabilities (how the chances update)

**Bayes' rule underlies all of this:** P(A | B) = P(A and B) / P(B), the chance of A *once we know*
B. Every live number the app shows is conditional on what is known at that moment, and on
nothing later (§6.5).

### 2.1 The target-first chance, given the price now
- **The plain idea:** the trade's odds are not fixed at entry. They improve as the price rises
  towards the target and worsen as it falls.
- **Why it's consistent:** the chance h(x) from 1.4, recomputed at today's price, is a
  martingale. Its expected value tomorrow equals today's (Doob).
- **What that means:** the tracker can show the chance "now" without contradicting what it said
  at entry. Good and bad news move it, but on average it doesn't drift.

### 2.2 Survival: the stop hit by the close, given it hasn't been so far
- **The calculation:** by the Markov property only today's price matters. The chance is 1.3
  with T replaced by the time left and d by today's distance to the stop.

### 2.3 Volatility given the time of day and the regime
- **Intraday volatility has a U-shape:** high at the open, low at midday, rising into the close.
- **So σ is conditional on the minute:** σ(minute) = σ_day × (that minute's usual share of the
  day's variance). The share is measured on each market's own minutes (`close_range.rs` already
  does this for NSE half-hours).
- **The regime** (calm or stormy, `regime.rs`) conditions σ further.

### 2.4 Whether an edge is real, given its t and how many ideas were tried
- **The plain idea:** try enough rules and one will look good by luck.
- **What protects against it:**
  - **Bonferroni:** with N tries, require p < α/N. Holm's step-down version is less strict and
    still controls the family error.
  - **The deflated Sharpe** (§6.4): the best of N tries is judged against the best of N
    no-skill strategies, not against zero.
  - **Bayes on the base rate:** if most ideas fail (Hou, Xue & Zhang: 82% of 452 published
    anomalies fail a multiple-testing bar), a t of 3 is weaker evidence than it looks.
    - With prior π that a tried rule is real, power 1 − β and false-positive rate α:
      P(real | passed) = π(1 − β) / (π(1 − β) + (1 − π)α).
    - With π = 0.1, power 0.5 and α = 0.05, P = 0.53: a pass is a coin flip.
  - **The tries ledger** (#380) counts every try, so N is honest.

---

## 3. Volatility

### 3.1 EWMA (RiskMetrics)
1. **Idea:** recent days tell you more about tomorrow's swings than old ones, so weight them more,
   fading geometrically.
2. **First principles:**
   - σ²ₜ₊₁ = λσ²ₜ + (1 − λ)rₜ². Unrolled, that's a weighted average of past squared returns with
     weights (1 − λ)λᵏ, which sum to 1.
   - λ = 0.94 gives a half-life of ln 0.5 / ln λ ≈ 11 days.
3. **Assumes:** zero mean (or demeaned), and a fixed λ.
4. **Used:**
   - the vol-sizing rule and the 30-point band (`track_record.rs`);
   - the lean's swings vote;
   - the walk-forward's RiskMetrics model.
   - One step, `volatility::ewma_step`, since 0.37.
5. **Checked:** `volatility::ewma` against arch (`reference.json`).
6. **References:** J.P. Morgan/Reuters (1996), *RiskMetrics Technical Document*.
7. **Evidence:** volatility scaling cut the worst falls on 1,361 NSE shares (METHODOLOGY "The
   holder rule's no-trade band"). Harvey et al. (2018) found the same across 60+ assets.

### 3.2 GARCH(1,1) with Student-t shocks
1. **Idea:** tomorrow's variance is a long-run level, plus a share of today's surprise, plus a
   share of today's variance.
2. **First principles:**
   - σ²ₜ₊₁ = ω + α rₜ² + β σ²ₜ, with α + β < 1 so it returns to ω/(1 − α − β).
   - Shocks are Student t with ν degrees of freedom (fat tails).
   - Fit by maximising the log-likelihood (Nelder–Mead in `numeric.rs`).
3. **Assumes:** symmetric response; stable parameters. Under 250 returns there's no fit.
4. **Used:** the volatility card; the futures' filtered historical simulation; the walk-forward.
5. **Checked:** the log-likelihood to 1e-6 against arch. Parameters within tolerance: α ±3%,
   ν ±3%, ω ±15%.
6. **References:** Bollerslev (1986), *J. Econometrics* 31; Bollerslev (1987) for the t.
7. **Evidence:** GARCH-t earns its place against historical simulation only where
   Diebold–Mariano says so, per instrument (METHODOLOGY "Out-of-sample validation").

### 3.3 HAR-RV: volatility from days, weeks and months (for intraday)
1. **Idea:** traders act on different clocks (day, week, month), so tomorrow's realised volatility
   is a mix of the last day's, week's and month's.
2. **First principles:**
   - RVₜ₊₁ = β₀ + β_d RVₜ + β_w RV_{t−4..t} + β_m RV_{t−21..t} + ε, fitted by OLS.
   - Realised variance RV is the sum of squared intraday returns: with minute data it is a nearly
     error-free measure of the day's variance.
3. **Assumes:** a stable linear mix. It can lag a regime break.
4. **Used:** the σ_T that sets the stop distance (§7 of the 0.37 plan). It is compared against a
   gradient-boosted model, and the better one out of sample is used.
5. **Checked:** to be added with its code (#381): statsmodels OLS reference.
6. **References:**
   - Corsi (2009), *J. Financial Econometrics* 7(2).
   - Fed FEDS 2025-061 (2006–2025): machine learning gave no systematic tail-risk gain over HAR.
     2025 theses found tree models won on some assets.
7. **Evidence:** §26 test A.

### 3.4 Filtered historical simulation
- **The idea:** take past returns divided by their GARCH σ on the day, then multiply by today's σ.
  The past's shapes are kept, scaled to today's mood.
- **Used:** the futures fans.
- **Checked:** coverage on clustered data (`on_clustered_volatility_the_filtered_range_holds_closer_to_ninety`).
- **Reference:** Barone-Adesi, Giannopoulos & Vosper (1999).

---

## 4. Tails

### 4.1 Student t, from kurtosis
- **The idea:** fat tails mean big days happen more often than a bell curve allows.
- **The formula:** a t with ν degrees of freedom has excess kurtosis 6/(ν − 4), so the method of
  moments gives ν = 4 + 6/(excess kurtosis).
- **The guard:** above ν = 200 it is treated as normal, because statrs' t quantile doesn't
  return for huge ν (AGENTS "Gotchas"; one `risk::NORMAL_NU`).
- **Used and checked:** the t VaR/ES in `risk.rs`, against scipy.

### 4.2 The Hill estimator and extreme value theory
- **The idea:** the largest losses follow a power law P(loss > x) ∝ x^{−α}.
- **Hill's estimator** of α comes from the top k order statistics.
- **Above a threshold,** excesses follow a generalised Pareto distribution (Pickands–Balkema–de
  Haan). That gives 99% VaR/ES beyond the data's usual range.
- **Checked:** `tails::fit_at` and `fit_gpd` against scipy.
- **Detail:** PHYSICS-OF-MARKETS §3.

---

## 5. Risk

### 5.1 Value at Risk and expected shortfall
- **VaR at 95%:** the loss exceeded on 5% of days.
- **Expected shortfall:** the average loss on those days.
- **The app gives both kinds:** historical (empirical quantiles) and Student t.
- **Since 0.37 the screen's "bad day"** is the share's own 5th-percentile day, not a normal
  1.645σ, because fat tails make the normal figure too small.
- **Checked:** against scipy.

### 5.2 The VaR backtests (Kupiec, Christoffersen)
- **Kupiec:** were there as many breaches as promised? A likelihood-ratio test of the breach count
  against the binomial.
- **Christoffersen:** do breaches cluster? A test of independence on the breach sequence.
- **Used:** a model earns its place only if it passes both (principle 2).
- **Checked:** against statsmodels values (`validation.rs`).

### 5.3 The drawdown of Brownian motion
- **How the worst fall grows with time depends on the drift:**
  - logarithmically with a positive drift;
  - like √T with none;
  - linearly with a negative one.
- **So an edge doesn't only add return;** it changes how deep the falls get.
- **Used:** the risk levels' "chance of a 10% fall of the account", by seeded Monte Carlo on the
  tested record (`sizing::chance_of_fall`).
- **Reference:** Magdon-Ismail, Atiya, Pratap & Abu-Mostafa (2004), *J. Applied Probability* 41(1).
- **Checked:** the app's ChaCha8 simulation against numpy's 200,000 paths, within 2 points
  (`the_chance_of_a_ten_percent_fall_matches_an_independent_simulation`, #376).

---

## 6. Testing: how the app decides an idea works

### 6.1 Diebold–Mariano
- **The question:** does model A forecast better than model B out of sample?
- **The test:** the mean loss difference divided by its HAC standard error.
- **Used:** every forecast model against historical simulation.
- **Checked:** against statsmodels values.

### 6.2 Clustered standard errors
- **Why:** trades on the same day move together, so 50 trades over 5 days aren't 50 independent
  results.
- **What the app does:** judges by days or months (Petersen 2009, [R95]), e.g. the live intraday
  record hides a rule only after 10 sessions with t ≤ −2.

### 6.3 Placebo random entries
- **The idea:** a rule must beat random entries taken at the same times with the same stop and
  size. That removes "the market went up".
- **Used in:** §2–§26.

### 6.4 The deflated Sharpe ratio
- **The idea:** the best Sharpe out of N tries is compared with the best you'd expect from N
  strategies with no skill.
- **The formula:**
  - DSR = Φ( (SR − SR₀)·√(T − 1) / √(1 − γ₃·SR + (γ₄ − 1)/4·SR²) ), where γ₃ and γ₄ are skew and
    kurtosis.
  - SR₀ = √V·((1 − γ)Φ⁻¹(1 − 1/N) + γΦ⁻¹(1 − 1/(Ne))), with γ the Euler–Mascheroni constant.
- **Used:** the pass bar in §21, §22 and §24 (`setup::deflated_sharpe`).
- **Checked:** against an independent Python implementation to 1e-9
  (`the_deflated_sharpe_matches_an_independent_implementation`, #376).
- **References:** Bailey & López de Prado (2014), *J. Portfolio Management* 40(5); Bailey,
  Borwein, López de Prado & Zhu (2017) for the probability of backtest overfitting.

### 6.5 Leaks: why a backtest must not see the future
- **Look-ahead** (using a price, a result or a headline before it existed) makes any strategy
  look brilliant.
- **The 2026 lesson:** an evaluation found a deliberately leaky strategy at Sharpe 35 that still
  *passed* the deflated Sharpe and PBO ("What survives honest evaluation?", arXiv 2608.27734).
- **So leaks are blocked by construction:** the replay engine (#379) gives a strategy only data
  stamped before its decision. Tests can't be relied on to catch leaks.

### 6.6 The t ≥ 3 bar
- **Why higher than 2:** with hundreds of factors tried across the field, t ≥ 2 lets too many
  false discoveries through, so a new rule needs t ≥ 3 (Harvey, Liu & Zhu 2016).

### 6.7 The self-learner: recursive least squares with forgetting
- **The idea:** a regression that updates itself after each outcome. Each new result counts
  fully, and older ones fade by a factor λ per step, so the model follows a market that changes.
- **The formula:** with input x and outcome y,
  - k = P·x / (λ + xᵀ·P·x);
  - w ← w + k·(y − wᵀx);
  - P ← (P − k·xᵀ·P) / λ.
  - Started at w = 0 and P = δ·I, it is exactly the exponentially weighted ridge regression
    w = (λⁿ·I/δ + Σ λⁿ⁻ⁱ·xᵢxᵢᵀ)⁻¹ · Σ λⁿ⁻ⁱ·xᵢyᵢ.
- **Its failure mode:** when the inputs carry no new information, P grows as λ⁻ⁿ ("wind-up")
  and the next update can be huge. The guard resets P when ‖w‖ or trace(P) passes `BLOW_UP`.
- **Used:** §26-E and §27 (`analysis::learner`).
- **Checked:** against the weighted-ridge closed form solved by numpy, to 1e-9, for λ = 1 and
  λ = 0.995 (`the_learner_and_its_scorecard_match_independent_implementations`).
- **References:** Haykin, *Adaptive Filter Theory* (the RLS algorithm).

### 6.8 Scoring a direction forecast
- **Rates and their intervals:** the hit rate, and P(up | called up) = rises after up calls ÷ up
  calls, each with a Wilson 95% interval:
  - (p̂ + z²/2n ± z·√(p̂(1 − p̂)/n + z²/4n²)) / (1 + z²/n), with z = 1.96.
  - It stays inside [0, 1] and is right for small n, where p̂ ± 1.96·√(p̂(1 − p̂)/n) is not.
- **The bar for a hit rate** is the commoner outcome's share (always guessing it), not 50%.
- **Matthews correlation:** (TP·TN − FP·FN) / √((TP+FP)(TP+FN)(TN+FP)(TN+FN)). It is 0 for
  guessing and 1 for perfect, whatever the base rate.
- **Brier score:** the mean of (p − y)². Its skill is 1 − Brier ÷ the Brier of always forecasting
  the base rate; below 0 means worse than knowing nothing.
- **Log loss:** the mean of −(y·ln p + (1 − y)·ln(1 − p)).
- **ROC AUC:** the chance that a random rise got a higher forecast than a random fall
  (Mann–Whitney, ties counted half). 0.5 is no skill.
- **Information coefficient:** Spearman's correlation of the forecast with the outcome.
- **Out-of-sample R²:** 1 − Σ(y − ŷ)² / Σy², against a forecast of zero (Campbell & Thompson
  2008).
- **Used:** §27 (`analysis::scorecard`).
- **Checked:** Brier, log loss, AUC and MCC against scikit-learn, the Wilson interval against
  statsmodels and Spearman against scipy, to 1e-12
  (`the_learner_and_its_scorecard_match_independent_implementations`).
- **References:**
  - Wilson (1927), *J. American Statistical Association* 22;
  - Brier (1950), *Monthly Weather Review* 78;
  - Matthews (1975), *Biochimica et Biophysica Acta* 405;
  - Campbell & Thompson (2008), *Review of Financial Studies* 21.

### 6.9 Drift: Page's CUSUM
- **The idea:** add up how much worse the model did than a benchmark, one prediction at a
  time, and sound the alarm when the running total passes a limit h. It never goes below zero,
  so a good spell can't bank credit against a later bad one.
- **The formula:** S₀ = 0; Sₜ = max(0, Sₜ₋₁ + dₜ − k), alarm when Sₜ > h. Here dₜ is the model's
  log loss minus the base rate's on prediction t; k and h are fixed from the backtest before the
  live run (§27).
- **Used:** §27's pause.
- **References:** Page (1954), *Biometrika* 41.

---

## 7. Sizing

### 7.1 Fixed-fractional: size from the stop
- **The idea:** decide first how much you'll lose if you're wrong, then buy the number of shares
  that makes the stop cost exactly that.
- **The formula:** shares = (risk share × money) / (entry − stop + costs), and never more than
  the money buys.
- **Used:** `sizing::position`; the planner; the 5-Star card.
- **Checked:** by hand values. The levels set the risk share: 0.25%, 0.5% or 1%.

### 7.2 Kelly, and why the app caps it
1. **Idea:** bet the fraction that makes wealth grow fastest over many bets. More than that grows
   you *more slowly*, and twice that loses money in the long run.
2. **First principles:**
   - A bet won with chance p pays R per 1 risked and loses 1 otherwise. Betting a fraction f of
     wealth, the long-run growth per bet is g(f) = p ln(1 + fR) + (1 − p) ln(1 − f).
   - Set g′(f) = 0: pR/(1 + fR) = (1 − p)/(1 − f), so **f\* = p − (1 − p)/R**.
3. **Assumes:** p and R known exactly. They're estimated, and errors make full Kelly reckless.
   - **Fractional Kelly:** in continuous time, betting c·f\* gives (2c − c²) of the best growth
     with c² of the variance. Half Kelly keeps 75% of the growth for 25% of the variance.
4. **Used:** the levels cap size at ¼, ½ or full Kelly of the **tested** p and R. Sizing bounds
   that widen with the edge's standard error come in #92.
5. **Checked:** by hand values. f\* is one line; its inputs p and R come from tested records.
6. **References:** Kelly (1956); Thorp (2006); MacLean, Thorp & Ziemba (2010), *Quantitative
   Finance* 10(7).

### 7.3 Volatility targeting
- **The idea:** hold more when swings are small and less when they're large, so risk stays
  steady.
- **Used:** the holder rule, with its 30-point band.
- **Evidence:** Harvey, Hoyle, Korgaonkar, Rattray, Sargaison & Van Hemert (2018, *JPM* 45(1)) found
  it cut extremes and drawdowns.

---

## 8. Physics ideas in use
All are explained in [PHYSICS-OF-MARKETS.md](PHYSICS-OF-MARKETS.md), each with its test on NSE:
- **DFA and the diffusion exponent (§2):** does the spread grow like t^H with H = ½?
- **Random matrices (§4):** eigenvalues inside the Marchenko–Pastur band
  λ± = σ²(1 ± √(N/T))² are noise, so clip them before building a portfolio.
- **Entropy (§5):** how far from random a return pattern is.
- **The square-root impact law (§6):** an order of Q shares moves the price about Y·σ·√(Q/V).
  It sets each tier's capacity (§5 of the 0.37 plan).
- **Omori aftershocks (§7):** the rate of large moves after a crash fades like K/(c + t)^p.

## 9. Optimal stopping: when to sell
1. **Idea:** holding has a value and selling has a value. Sell at the first moment selling is worth
   more. That moment is a *boundary* in price and time.
2. **First principles:**
   - An American option is the textbook case: exercise when the price crosses a critical level
     S\*(t). Its value solves a partial differential equation with a free boundary.
   - Barone-Adesi & Whaley (1987, *J. Finance* 42(2)) approximate the early-exercise premium:
     - write the value as the European value plus A·(S/S\*)^q;
     - q solves a quadratic set by the drift, rates and volatility;
     - S\* comes from matching value and slope at the boundary.
   - A held position with a forecast drift, costs and a deadline (the square-off time) has the
     same shape. The boundary says how far below the high the price may fall before selling beats
     holding.
3. **Assumes:** GBM and a known drift. With no tested drift the boundary collapses to "sell at the
   stop or the deadline".
4. **Used:** one of the exits compared in §26 test G and the intraday tests. It's adopted only if
   it beats the plain stop and the trailing stop out of sample.
5. **Checked:** to be added with the exit (#381).

## 10. Costs and capacity
- **Costs are a round trip** (buy and sell together), from `asset.rs`:

  | Market | Round trip |
  |---|---|
  | NSE delivery | 0.25% plus the DP charge |
  | NSE intraday | 0.126% |
  | NSE currency futures | 0.072% |
  | MCX futures | 0.088% |
  | US liquid shares and ETFs | 0.02% |
  | US held for weeks | 0.1% |

  Each is itemised in its doc comment (STT, stamp, exchange and SEBI fees, GST, spread).
- **At institutional size** costs are far lower than academic estimates (Frazzini, Israel &
  Moskowitz 2018, AQR, $1.7 trillion of live trades). Size, value and momentum survive them;
  short-term reversal doesn't.
- **Retail costs are what the app charges.**
- **Capacity:** with the square-root law, the size at which impact eats half the edge is
  Q = V·(edge/(2Yσ))². The planner shows it by tier.
