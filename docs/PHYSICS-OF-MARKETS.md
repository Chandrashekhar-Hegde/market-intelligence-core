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

The plan is in [plans/phase-0.19.md](plans/phase-0.19.md). Topics are added as they are built
(#263–#268).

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

## 4. Random matrices
To come (#265): which correlations between NSE shares are real (Marchenko-Pastur).

## 5. Statistical mechanics
To come (#267): maximum entropy, the market's "temperature" and herding.

## 6. Mechanics
To come (#266): inertia (momentum, already tested) and market impact (the square-root law).

## 7. Markets as a physical system
To come (#268): aftershocks after crashes (Omori's law), and what physics can't explain.
