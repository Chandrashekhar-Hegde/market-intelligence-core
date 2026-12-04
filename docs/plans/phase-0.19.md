# Plan: markets as a physical system (0.19): seven topics, measured and explained

## Context
The owner asked for a plan on seven topics: mechanics, Brownian motion, diffusion, statistical
mechanics, fat tails, random matrices, and markets as a physical system. Answer to the scope
question: **both**. Each topic becomes
1. a measurement in the app, run on each instrument and on NSE as a whole, scored like the rest
   ("Is the maths real?") and calls nothing unless it earns its place (principle 1);
2. an explainer, `docs/PHYSICS-OF-MARKETS.md`, in the six-heading format of CHART-TO-QUANT, plus
   a Guide section in plain words.

**What already exists (reused, not rebuilt):**
- **Brownian motion and jumps:** GBM, bootstrap and Merton jump-diffusion
  (`analysis/montecarlo.rs`, `stochastic_models.rs`); Itô drag (`plain.rs:431`); the
  two-barrier formula (`sizing.rs::target_first`); `setup::no_edge_win`.
- **Randomness tests:** Ljung-Box, Lo-MacKinlay variance ratio and ADF (`predictability.rs`);
  OU half-life (`multi.rs:443`).
- **Fat tails:** kurtosis, Jarque-Bera, Hill tail index (`distribution.rs:59`); GARCH-t
  (`volatility.rs`); Student-t VaR/ES (`risk.rs`).
- **Correlations:** correlation matrix, Ledoit-Wolf, Jacobi eigen-decomposition and PCA
  (`multi.rs:253-360`).
- **The judging machinery:** walk-forward scoring, Diebold-Mariano, Kupiec and Christoffersen
  (`validation.rs`); the scoreboard (`plain::scoreboard`, `Claim/Verdict`).
- **Data:**
  - the NSE store, 520 days × every listing (`exchange.rs`, with `ohlcv()` split-adjusted);
  - the study's NSE cache since 2015 (`target/five_star/days`);
  - Yahoo's 10 years on any symbol.
- **References:** R38 Feller, R39 Karatzas & Shreve, R44 Bachelier, R16/R40 GARCH.

**Missing everywhere:** random-matrix theory, statistical mechanics, entropy, Hurst/DFA, extreme
value theory, power-law fitting, price impact, aftershock (Omori) laws, and the econophysics
literature (Mandelbrot, Mantegna-Stanley, Bouchaud, Laloux/Plerou, Gabaix, Sornette).

## Rules every topic follows
- **Rust only.** Each new estimator is checked two ways (Testing rules):
  - against an independent implementation, via `scripts/gen_reference.py`, which adds the
    `powerlaw` package, scipy's `genpareto` and `nolds` (DFA) to `reference.json`;
  - on simulated data where the truth is known.
- **Constants and references.** Every constant is cited or fitted, in CONSTANTS.md. References are
  added to REFERENCES.md only once their DOI resolves (doi.org/Crossref), as in 0.16.
- **One NSE-wide study binary**, `crates/gm-api/src/bin/physics.rs`, like `five_star.rs`. It writes
  `physics.json`, which the app quotes. It also produces the "result on NSE" section of each
  topic.
- **Wording.** Plain words on screen; physics names only under "How this is worked out". A claim
  joins the scoreboard only when it has a pass/fail test.

## The seven topics: what is measured, shown and claimed

### 1. Brownian motion: is the price a random walk?
- **Already there:** the walk, drag and barrier maths.
- **New, `analysis/brownian.rs`:** a single "Brownian check" combining
  - independence of increments (Ljung-Box, reused);
  - Gaussian increments (JB, reused);
  - constant diffusion: volatility clustering, from Ljung-Box on squared returns.
- **Shown** on Instrument as three plain yes/no lines: "moves are independent day to day",
  "moves are bell-shaped", "the size of moves is steady". Each answer reads off a test that
  already exists.
- **NSE study:** the share of liquid NSE stocks failing each part. Literature: almost all fail
  "steady" (Mandelbrot 1963; Cont 2001, stylised facts).

### 2. Diffusion: how spread grows with time
- **New, `analysis/diffusion.rs`:**
  - **the diffusion exponent H** from the scaling of variance with horizon, and DFA (Peng et al.
    1994), on returns and on absolute returns. H = 0.5 is Brownian; the absolute returns show
    long memory, H > 0.5;
  - **√t check:** the empirical 1/5/21/63-day quantile widths against the 1-day width × √t.
- **Tests:**
  - simulated i.i.d. gives H ≈ 0.5;
  - fractional Gaussian noise with known H is recovered;
  - DFA matches `nolds`.
- **Shown:** "How the range widens with time: like √t (a random walk) / faster / slower", with
  H.
- **Scoreboard claim:** "Ranges scale like a random walk": the √t widths held their 90% coverage
  out of sample, with the existing `held_z`.
- **Fokker-Planck:** the probability mountain drawn across periods (one evolving density),
  reusing `plain::mountain_of`. It is a drawing, not a new forecast (METHODOLOGY:803).

### 3. Fat tails: how wild the extremes are
- **Power-law tail:** Clauset-Shalizi-Newman (2009) maximum likelihood, with x_min chosen by KS
  and a bootstrap goodness-of-fit p-value. It replaces the fixed-k Hill (Hill is kept as a
  cross-check).
- **Extreme value theory:** peaks over threshold with a generalised Pareto fit
  (Pickands-Balkema-de Haan), giving 99% and 99.5% VaR/ES.
- **New VaR model `evt_pot`** in `validation.rs` and `risk.rs`, judged like the others (Kupiec and
  Christoffersen at 99%; Diebold-Mariano). It earns its place only if it beats historical
  simulation.
- **NSE study:** the "inverse cubic law" (α ≈ 3, Gopikrishnan et al. 1998) on NSE's
  cross-section: the distribution of α across liquid stocks, and α of normalised returns pooled.
- **Shown:** "A 1-in-1,000-day loss is about X%" and "tails like a power law with exponent α".
- **Scoreboard claim:** "The extreme-loss model holds at 99%."

### 4. Random matrices: which correlations are real
- **New, `analysis/rmt.rs`:**
  - Marchenko-Pastur bounds λ± = (1 ± √(N/T))² for the correlation of N stocks over T days;
  - eigenvalues above λ+ are signal (the market mode, sectors), and the rest noise;
  - eigenvalue clipping (Laloux et al. 1999/2000; Bouchaud & Potters) gives a cleaned matrix;
  - the inverse participation ratio shows which stocks each real factor holds.
- **Tests:**
  - pure-noise matrices stay inside λ± at the right rate;
  - a planted factor model recovers its factors.
- **NSE study (the NSE store, N ≈ 500 liquid stocks):**
  - how many factors are real, and the market mode's share;
  - sector content via names;
  - out-of-sample minimum-variance risk with raw, Ledoit-Wolf and RMT-clipped covariance.
- **Used** in Mix, pasted holdings and Compare only if the clipped covariance wins out of sample.
- **Shown in Explore:** a "Market structure" view: "Of 500 stocks' correlations, only K patterns
  are real; the biggest moves them all together (X% of the variance)."

### 5. Statistical mechanics: many traders, one distribution
- **New, `analysis/statmech.rs`:**
  - **Maximum entropy:** given only the mean and variance, the Gaussian is the max-entropy law. The
    measured gap (KL divergence from that Gaussian to the empirical distribution) is how much
    structure the data has beyond "temperature" (volatility).
  - **Permutation entropy** (Bandt & Pompe 2002) as a test of order in the moves; 1.0 is fully
    random. Checked on simulated i.i.d. (≈ 1) and AR(1) (< 1).
  - **The cross-section as an ensemble:** each day's dispersion of returns across NSE stocks,
    as the market's "temperature", and the share moving with the index ("herding", Lillo &
    Mantegna 2000).
    - **Tested** as a predictor of next-month market volatility, out of sample.
    - **Shown** only if it earns its place. Otherwise listed as "measured, no edge".
- **NSE study:** the temperature series 2015–26 and its link to forward volatility.

### 6. Mechanics: inertia, force and impact
- **Inertia:** momentum and reversal are already tested (`signals.rs`, `screen::momentum_12_1`).
  They are reframed as velocity persistence in the doc. No new call.
- **Market impact (new, `analysis/impact.rs`):**
  - the square-root law, impact ≈ Y·σ·√(Q/V) (Tóth et al. 2011; Bouchaud, Bonart, Donier &
    Gould 2018), with Y from the literature (cited) and σ and V from the instrument's own data;
  - the Amihud (2002) illiquidity measure from the NSE store.
- **Shown** where money is placed:
  - Plan orders and the Setup card: "Buying ₹X moves this price by about Y%; it adds Z to costs";
  - Explore's liquidity column.
- **Tested:**
  - the formula, by hand;
  - Amihud ranks across NSE against the bid-ask proxy (Corwin-Schultz from high/low) as a sanity
    check.
- **NSE study:** impact of ₹1 lakh / ₹10 lakh / ₹1 crore orders across liquid stocks.

### 7. Markets as a physical system: the synthesis, and the limits
- **Aftershocks (new, `analysis/aftershock.rs`):**
  - the Omori law after big falls: excess volatility decays like t^(−p) (Lillo & Mantegna 2003;
    Petersen et al. 2010);
  - fitted on NIFTY and the NSE cross-section, and tested out of sample as a post-crash
    volatility forecast against GARCH.
  - Kept only if it earns its place.
- **Criticality, the honest negative:** log-periodic crash prediction (Sornette) is listed under
  "tested ideas that failed", with its failed out-of-sample record from the literature. No
  feature is built on it.
- **The doc's closing chapter** on what physics explains and what it can't:
  - no conservation laws;
  - agents learn and the laws shift (Lucas critique, reflexivity);
  - models that worked stop working once traded on.

## Documentation
- **`docs/PHYSICS-OF-MARKETS.md`.** One entry per topic, with CHART-TO-QUANT's six headings:
  1. the physical idea;
  2. what we did (code, test, PR);
  3. the maths (Langevin and Fokker-Planck, the Itô form, power laws, EVT, Marchenko-Pastur,
     max-ent, square-root impact, Omori);
  4. who (Bachelier, Einstein, Wiener, Itô, Kolmogorov, Mandelbrot, Mantegna & Stanley,
     Bouchaud, Laloux/Plerou, Gabaix, Farmer, Sornette);
  5. references with checked DOIs (R45 onward; 2021+ work first where it exists);
  6. the NSE result in plain words.
- **Guide:** a "Markets as a physical system" section in plain words.
- **Kept in step:** METHODOLOGY (each statistic), CONSTANTS, RESEARCH (findings), AGENTS repo
  map, STATUS, HISTORY, ROADMAP and the board (milestone 0.19, one issue per topic).

## Order (one PR per item; each shipped, deployed and smoke-tested before the next)
1. **Plan doc, issues and the doc skeleton**, plus `bin/physics.rs` scaffolding and the
   `gen_reference.py` additions.
2. **Brownian check and diffusion** (topics 1 and 2): they share the scaling maths.
3. **Fat tails:** power law, EVT, and the `evt_pot` VaR model.
4. **Random matrices:** MP cleaning, market structure, and use in Mix if it wins.
5. **Mechanics:** impact in orders and liquidity.
6. **Statistical mechanics:** entropy, temperature and herding.
7. **Aftershocks and the synthesis chapter, with the Guide section.**

## Verification
- **Each estimator:**
  - matches `reference.json` from the independent Python run within set tolerances;
  - recovers known parameters on simulated data;
  - deterministic with a seed.
- **Each claim:** an out-of-sample test with the existing machinery (DM, Kupiec/Christoffersen,
  `held_z`). The scoreboard shows Real, Not real or Too little data honestly.
- **`bin/physics.rs`** runs on the NSE cache. Its tables, dated, go in METHODOLOGY and the doc.
- **The app:** tests (wording guard, tokens), web screenshots of each new section, then
  `audit_live` and the production smoke test after each deploy.
