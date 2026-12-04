# Markets as a physical system

Physicists have studied prices since Bachelier's thesis of 1900. This page takes seven ideas
from physics and, for each, says:
- what the idea is;
- what the app does with it;
- the maths;
- who it comes from;
- the references (`[R#]` in [REFERENCES.md](REFERENCES.md), each DOI checked);
- what NSE's own data shows.

It follows the format of [CHART-TO-QUANT.md](CHART-TO-QUANT.md). The NSE results come from
`cargo run --release -p gm-api --bin physics` (method in METHODOLOGY, "Markets as a physical
system"). Each idea joins the app's "Is the maths real?" list only with an out-of-sample test.

The plan is in [plans/phase-0.19.md](plans/phase-0.19.md) (#263–#268). The app's Guide has a
plain-words summary, "Markets as a physical system".

---

## 1. Brownian motion: is the price a random walk?
1. **The physical idea.** A pollen grain in water is knocked about by molecules: each knock is
   independent, small and random, so its path is a random walk (Brownian motion). Bachelier used
   the same picture for prices five years before Einstein used it for molecules.
2. **What we did.** `analysis/diffusion.rs::brownian_check` (#263). Each instrument's "every number
   behind it" screen shows the three answers.
3. **The maths.** Brownian motion W has independent, normally distributed increments of constant
   variance: W(t+s) − W(t) ~ N(0, s). The three tests are:
   - **independent:** no autocorrelation (Ljung-Box);
   - **bell-shaped:** normal increments (Jarque-Bera);
   - **steady:** constant variance, so no autocorrelation in squared moves (Ljung-Box on r²).
4. **Who.** Bachelier (1900), Einstein (1905), Wiener (the mathematics), Itô (the calculus);
   Mandelbrot (1963), who showed prices are wilder than that.
5. **References.** [R44] Bachelier; [R45] Einstein; [R39] Karatzas & Shreve; [R46] Mandelbrot;
   [R47] Cont 2001 (the "stylised facts").
6. **Result on NSE** (1,185 liquid shares, 2015–2026).
   - Steps are independent for 51% of shares, bell-shaped for none, and steady in size for 13%.
     **No share passes all three.**
   - **In plain words:** the direction of tomorrow's move is close to unpredictable for half of
     them, but the size of moves is not random at all. Big days bunch together, and they are far
     bigger than a bell curve allows.
   - This is why the app's ranges come from each share's own past days, never from a bell curve.

## 2. Diffusion: how the spread grows with time
1. **The physical idea.** A drop of ink spreads in water. For a random walk its width grows like
   √time, so four times as long gives twice the spread.
2. **What we did.** `analysis/diffusion.rs` (#263):
   - the diffusion exponent H, by detrended fluctuation analysis, on moves and on their size;
   - a walk-forward test of √t ranges, which is in the "Is the maths real?" list on every
     instrument.
   - DFA matches the independent `nolds` package to 1e-9 on three real series
     (`dfa_matches_nolds_on_real_returns`).
3. **The maths.**
   - **Spread over time:** for a random walk, Var(Σ_h r) = h·σ², so the h-day range is the 1-day
     range × √h.
   - **DFA:** the profile y(k) = Σ(r − r̄) is cut into windows of n days, a straight line is fitted
     in each, and F(n) is the root-mean-square left over. Then F(n) ∝ n^H: H = 0.5 for a random
     walk, above 0.5 if trends persist, below if they reverse.
   - **The diffusion equation** (Fokker-Planck): ∂p/∂t = ½σ²∂²p/∂x², whose solution is the
     spreading bell curve of the probability mountain.
4. **Who.** Einstein (1905: the diffusion equation for Brownian particles); Hurst (Nile floods,
   1951); Peng et al. (1994: DFA).
5. **References.** [R45] Einstein; [R48] Peng et al. 1994; [R49] Hardstone et al. 2012 (DFA
   practice).
6. **Result on NSE.**
   - **The moves themselves diffuse like a random walk.** Median H is 0.50 (10th to 90th
     percentile 0.46 to 0.56): past trends don't carry on and don't reverse.
   - **Their size remembers.** Median H is 0.66 (0.60 to 0.73): calm and stormy spells last for
     months.
   - **So √t ranges are a little too narrow, more so further out.** Aiming for 90%, they held 88%
     at a week, 86% at a month and 83% at a quarter. The app's ranges replay real stretches of
     days instead of scaling one day by √t, which keeps the storms together.

## 3. Fat tails: how wild the extremes are
1. **The physical idea.** Many systems have no typical size for their biggest events:
   earthquakes, avalanches, city sizes. Their frequencies follow a power law. Prices too:
   Mandelbrot found cotton prices far wilder than a bell curve, and Gopikrishnan, Stanley and
   colleagues found the "inverse cubic law" in US shares (the chance of a move bigger than x falls
   like x^(−3)).
2. **What we did.** `analysis/tails.rs` (#264):
   - the power-law tail of the losses;
   - extreme value theory's 1-in-100 and 1-in-1,000-day losses;
   - a walk-forward check of the 1-in-100 limit, which is in "Is the maths real?".
   - Each instrument's numbers show the worst days in plain percentages.
   - Checked against the `powerlaw` package and scipy's generalised Pareto fit on three real
     series, and on simulated power laws, GPD samples, Student-t and bell-curve days.
3. **The maths.**
   - **Power law:** above x_min, P(loss > x) ∝ x^(−ζ). The exponent comes from maximum likelihood,
     ζ = n / Σ ln(x/x_min), and x_min where the fitted tail is closest to the data
     (Kolmogorov-Smirnov).
   - **Extreme value theory (Pickands-Balkema-de Haan):** beyond a high threshold u, losses follow
     a generalised Pareto distribution. Then
     - the p-quantile is VaR = u + β/ξ·((n/N_u·(1−p))^(−ξ) − 1);
     - the average beyond it is ES = (VaR + β − ξu)/(1 − ξ);
     - ξ > 0 means a power-law tail with ζ = 1/ξ.
   - **The backtest:** each day's 99% limit is set from the two years before it, then Kupiec
     (right rate) and Christoffersen (no bunching) are applied, as for the app's other limits.
4. **Who.** Pareto (incomes), Mandelbrot (1963), Gopikrishnan, Plerou, Amaral, Meyer & Stanley
   (1998–99), Clauset, Shalizi & Newman (2009), Pickands (1975), Balkema & de Haan (1974), McNeil
   & Frey (2000).
5. **References.** [R46] Mandelbrot; [R51] Clauset, Shalizi & Newman; [R52] Gopikrishnan et al.;
   [R53] Pickands; [R54] Balkema & de Haan; [R55] McNeil & Frey.
6. **Result on NSE** (1,185 liquid shares, 2015–2026).
   - **The inverse cubic law holds on NSE too.** Each share's tail exponent has a median of 2.9
     (10th to 90th percentile 2.3 to 3.7). Pooled in units of each share's own swing, ζ = 3.19
     beyond 3.3 swings.
   - **In plain words:** a fall twice as big is about eight times rarer, not hundreds of times
     rarer as a bell curve says. That is why crashes keep "surprising" bell-curve models.
   - **But the formula for the extreme doesn't beat the past's own record.** Set each day from the
     two years before, the 1-in-100-day limit from extreme value theory passed its backtest for
     55% of shares, and replaying the past for 59%. So the app keeps the past's own worst days for
     its limits and shows extreme value theory as a measurement only.

## 4. Random matrices: which correlations are real
1. **The physical idea.** In the 1950s Wigner modelled the energy levels of heavy nuclei as the
   eigenvalues of a random matrix: too complex to compute, so treat it as noise and see what
   survives. Applied to markets: the correlations of many shares measured over a limited time are
   mostly noise, and only what stands out from a random matrix's spectrum is real.
2. **What we did.** `analysis/rmt.rs` (#265): the noise band, the count of real patterns, which
   shares each one holds (inverse participation ratio), and clipping the noise.
   - Explore's NSE view says how NSE's shares move together.
   - Checked on unrelated series, which stay inside the band, and on a planted market and sector,
     which are both found while clipping halves the error on the rest.
3. **The maths.**
   - For N unrelated series over T days, the correlation matrix's eigenvalues fill the
     Marchenko-Pastur band λ± = (1 ± √(N/T))².
   - Eigenvalues above λ+ are signal. Clipping keeps them and replaces the rest by their average,
     which preserves the trace.
   - A lowest-risk ("minimum-variance") mix, w = C⁻¹1/1ᵀC⁻¹1, is the most sensitive test of how
     good C is.
4. **Who.** Wigner, Dyson (random matrices in physics); Marchenko & Pastur (1967); Laloux, Cizeau,
   Bouchaud & Potters, and Plerou, Gopikrishnan, Rosenow, Amaral & Stanley (both 1999, in
   markets); Ledoit & Wolf (shrinkage, the statisticians' answer).
5. **References.** [R56] Marchenko & Pastur; [R57] Laloux et al.; [R58] Plerou et al.;
   [R59] Ledoit & Wolf 2004.
6. **Result on NSE** (the 200 most liquid shares).
   - **Over the last 750 days, only 9 of 200 patterns are above the noise band** (λ+ = 2.30). The
     largest, the whole market moving as one, explains 28% of the variance.
   - **Out of sample** (a year to estimate, the next quarter to hold, 42 windows from 2016), the
     lowest-risk mix's realised risk was 20% a year with raw correlations, 12% with Ledoit-Wolf
     shrinkage and 11% with the noise clipped.
   - **In plain words:** most of what looks like shares "moving together" is chance. Ignoring the
     chance part nearly halves the risk of a portfolio built to be safe.
   - The app's own mixes hold at most ten instruments over five years. There the noise band is
     narrow (N/T ≈ 0.01), so they keep Ledoit-Wolf.

## 5. Statistical mechanics: many traders, one distribution
1. **The physical idea.** A gas has too many molecules to follow, yet its temperature and pressure
   are predictable: statistical mechanics describes the crowd, not the individual. A market is a
   crowd of traders. Jaynes showed the same logic as inference: knowing only an average and a
   spread, the least-committal distribution (maximum entropy) is the bell curve, so anything
   beyond it is structure.
2. **What we did.** `analysis/statmech.rs` (#267). Each instrument's numbers show:
   - how random the order of its moves is (permutation entropy);
   - how far its spread of moves is from a bell curve's of the same size (negentropy).

   `bin/physics` measures the market's "temperature" (each day's spread of returns across shares)
   and "herding" (the share moving with the market), and tests whether temperature forecasts the
   market's swings. Both entropies match independent packages (`ordpy`, scipy) to 1e-9 on three
   real series.
3. **The maths.**
   - **Permutation entropy:** the Shannon entropy of the 3-day up/down patterns, ÷ ln 3!. It is
     1 for no pattern, and exactly 0.967 for a random walk's levels.
   - **Negentropy:** ½ ln(2πeσ²) − H, with H estimated by Vasicek's spacing method. It is 0 for
     a bell curve.
   - **Temperature:** the cross-sectional standard deviation of each day's returns.
4. **Who.** Boltzmann and Gibbs (statistical mechanics); Shannon (entropy as information); Jaynes
   (1957, maximum entropy); Bandt & Pompe (2002); Lillo & Mantegna (2000, the "variety" of a
   market).
5. **References.** [R64] Jaynes 1957; [R50] Bandt & Pompe; [R65] Vasicek 1976; [R66] Lillo &
   Mantegna 2000.
6. **Result on NSE.**
   - **The order of moves is close to fully random.** Permutation entropy is 0.996 to 0.999 on
     the reference series.
   - **The market's temperature averages 2.44% a day,** and on a typical day 65% of liquid shares
     move with the market.
   - **But temperature doesn't help forecast the market's next month.** Added to the market's own
     last month, it made the squared error 2% *worse* over 86 months, out of sample (Diebold-Mariano
     p 0.49). So it is measured and shown, and never used as a forecast.

## 6. Mechanics: inertia, force and impact
1. **The physical idea.**
   - **Inertia:** a moving price keeps moving (momentum).
   - **Force and reaction:** pushing a price costs, because buying moves the price against you, and
     it costs more the harder you push.
   - Physicists found the push follows a square root: a hundred times the order moves the price only
     ten times as far.
2. **What we did.**
   - **Inertia** was already tested: the trend and 12-1 month momentum rules (`signals.rs`) and
     NSE's cross-sectional momentum lean (`screen.rs`). Neither earned a Buy call. Momentum is a
     lean, about 63% likely to be real.
   - **Impact** is new, in `analysis/impact.rs` (#266): the square-root law, Amihud illiquidity,
     and the Corwin-Schultz spread.
   - Plan's orders and the Setup card now say how far each order moves its own price and what that
     costs.
3. **The maths.**
   - **Impact** ≈ Y·σ·√(Q/V): σ is the daily swing, Q the order, V the value traded in a day, and Y
     is of order one (Y = 1 here, the conservative end).
   - **Amihud illiquidity:** the average of |r_t| / value_t.
   - **Corwin-Schultz:** the spread from two days' high-low ranges.
4. **Who.** Newton (the metaphor); Kyle (1985, linear impact); Torre, Grinold & Kahn (the square
   root in practice); Tóth, Lempérière, Deremble, de Lataillade, Kockelkoren & Bouchaud (2011);
   Bouchaud, Bonart, Donier & Gould (2018); Amihud (2002); Corwin & Schultz (2012).
5. **References.** [R60] Tóth et al. 2011; [R61] Bouchaud et al. 2018; [R62] Amihud 2002;
   [R63] Corwin & Schultz 2012; [R34] Jegadeesh & Titman (momentum).
6. **Result on NSE** (1,185 liquid shares, last year).
   - For a typical liquid share, buying ₹1 lakh moves the price about 0.08%, ₹10 lakh about 0.25%,
     and ₹1 crore about 0.77%.
   - Amihud's illiquidity and the high-low spread estimate rank shares alike (Spearman 0.61), so
     the ranking is not an artefact of one formula.
   - **In plain words:** for a saver's order, the push on the price is small next to the 0.25%
     round trip in charges. A ₹1 crore order is a different matter: it pays about 0.8% to the
     market just by being big, and more in a thinly traded share.

## 7. Markets as a physical system: aftershocks, and the limits
1. **The physical idea.**
   - After an earthquake, aftershocks die away as a power of time, n(t) ∝ t^(−p) (Omori, 1894).
   - Lillo & Mantegna found the same after the 1987 crash, and Petersen et al. after thousands of
     smaller shocks.
   - A power law has a long memory. GARCH, the app's volatility model, forgets exponentially, so
     a power-law calming would be something it misses.
2. **What we did.** `analysis/aftershock.rs` (#268):
   - finds the big falls (a day among the worst 1%, one per 63-day episode);
   - averages how much larger than usual each of the next 60 days' moves were;
   - fits both laws on the earlier half of the falls and judges them on the later half.

   It is tested on simulated markets: one that calms as a power law is told apart from one that
   fades exponentially, in both directions.
3. **The maths.**
   - **Excess:** e(t) = mean |r_{s+t}| / mean |r| − 1 over falls s.
   - **Omori:** ln e = a − p ln t. **Exponential:** ln e = a − λt. This is GARCH(1,1)'s shape:
     its expected excess variance decays as (α+β)^t.
   - **Judging:** squared error on the later falls, on the log scale (which stresses the faint
     tail) and on the plain scale (which stresses the first weeks). A law wins only on both.
4. **Who.** Omori (1894); Utsu (the modified Omori law); Lillo & Mantegna (2003); Petersen, Wang,
   Havlin & Stanley (2010); Sornette (crashes as critical points).
5. **References.** [R67] Utsu, Ogata & Matsu'ura 1995 (Omori's formula); [R68] Lillo & Mantegna
   2003; [R69] Petersen et al. 2010; [R70] Johansen, Ledoit & Sornette 2000; [R71] Feigenbaum
   2001.
6. **Result on NSE** (14,902 big falls in 1,185 liquid shares, split at 12 Mar 2021).
   - **After a big fall, moves stay larger than usual for weeks.** The next day's moves are about
     70% larger, and a month later still about 5–10% larger.
   - **The power law fitted on the earlier falls** (p = 0.71) beat exponential fading on the log
     scale (error 110 against 120), but lost on the plain scale (1.16 against 1.01).
   - **Neither shape wins on both.** So GARCH stays, and no aftershock forecast is shown.

### The honest negative: predicting crashes
Johansen, Ledoit & Sornette read a crash as a "critical point". In their model the price
accelerates with log-periodic wiggles before a crash, and fitting those wiggles was said to time
it. Tested on data the fit hadn't seen, the wiggles are not distinguishable from what ordinary
models produce (Feigenbaum 2001), and published predictions have mostly failed. Nothing in the
app is built on it.

### What physics explains, and what it can't
- **It explains the shape of risk.** Fat tails with an exponent near 3, volatility that clusters
  and calms slowly, ranges that widen like √t, correlations that are mostly noise, and impact that
  grows like √size all hold on NSE as they do elsewhere. The app uses them where they beat the
  simpler choice out of sample: clipped correlations (shown, not yet in Mix), impact (in orders),
  and the √t ranges' coverage (scored).
- **It doesn't explain direction.**
  - The order of moves is close to random: permutation entropy is 0.996–0.999.
  - The market's "temperature" doesn't forecast its next month.
  - No physical idea here produced a Buy or Sell call.
- **Why the limits:**
  - **No conservation laws.** Money and attention aren't conserved the way energy is.
  - **People learn.** A pattern that is found and traded on fades (the Lucas critique; Soros's
    reflexivity). Physical laws don't change because someone measured them.
  - **The rules change:** tick sizes, circuit limits, taxes and who trades. A market's
    "constants" are estimates for a period, not laws.
