# Phase 0.12: answers first, then the plan

## Part A: answers to the owner's questions (28 Nov 2026)

### Why we are not doing three things
**1. Nelson's stochastic mechanics.** It rebuilds *quantum* mechanics from Brownian motion: a particle diffuses with an "osmotic" velocity fixed by a wavefunction, and that reproduces Schrödinger's equation.
- Using it on prices needs a market "wavefunction" and "potential" that nothing in market data measures. They would be extra free parameters fitted to the same prices, which is overfitting with physics vocabulary.
- Everything testable in it reduces to a classical diffusion. The classical parts (Langevin / Ornstein–Uhlenbeck, Fokker–Planck, jumps, stochastic volatility) are in the plan, because they can be checked against data.
- I found no published out-of-sample evidence that the quantum versions forecast prices or risk better. The 2026 review of quantum finance found no demonstrated edge either.
- If you still want it, it can be a bounded research test, scored like everything else. It won't be a product feature unless it beats the simple model.

**2. Direction forecasts ("it will go up").** Tested on 25,000+ forecasts over 10 years of the NIFTY 50.
- The best guess was right 53–60 in 100, never better than always saying "up", and its Brier score equalled a coin's.
- Every direction signal we tried failed out of sample after costs: six timing rules, an ML model of eight signals, the opening gap (faded since 2022), Gemini-read news, and intraday momentum.
- Showing a direction would be wrong almost half the time, which is your own complaint ("predictions are wrong most of the time").
- Instead the app shows **chances of profit or loss after costs**, which *are* calibrated (they held about 90 in 100). It keeps testing direction as data accrues; the 1-minute archive is for this.

**3. Visual chart patterns.** You called them astrology, and the evidence is weak.
- Lo, Mamaysky & Wang (2000) found a little information in US stocks from 1962–96. Later work found the profits small. There is no out-of-sample study on NSE.
- Patterns are subjective, so to test one we have to code it as a rule. The coded price rules that patterns try to capture (trend, momentum, reversal, RSI, gap, range) all failed here after costs.
- Adding dozens of pattern definitions multiplies the tests and the false discoveries: the deflated-Sharpe correction exists for exactly this.
- They can be tested the same way (a few days of work) if you want, but they won't be a product feature.

### Has the diversification ever been simulated or backed by data? Honestly: not enough
**What exists ("Your mix"):**
- equal-risk weights (Maillard, Roncalli & Teïletche 2010) on a Ledoit–Wolf covariance of 5 years of returns;
- whole shares;
- the mix's volatility against the holdings alone;
- a normal-approximation bad day.

**What's missing:**
- no Monte Carlo of the portfolio;
- no backtest showing the mix beats equal weights or one index fund;
- no **holding period** (3 days vs 3 years);
- no **costs per holding**;
- the universe is only 66 instruments.

**Simulated just now** (NSE bhavcopy 2016–2026, 20,000 random 3-day holds of ₹10,000, real costs: STT 0.1% each side, stamp duty, exchange fees, GST, and the DP charge of about ₹16 per stock sold):

| ₹10,000 for 3 days in | Costs | Average P&L | Profit in | 9-in-10 range |
|---|---|---|---|---|
| 1 NIFTY 50 stock | ₹38 | −₹20 | 46 of 100 | −₹505 to +₹504 |
| 5 NIFTY 50 stocks | ₹102 | −₹85 | 33 of 100 | −₹426 to +₹253 |
| 10 NIFTY 50 stocks | ₹182 | −₹167 | **17 of 100** | −₹491 to +₹129 |
| NIFTYBEES (1 ETF holding all 50) | ₹38 | −₹32 | 46 of 100 | −₹282 to +₹205 |
| GOLDBEES | ₹38 | −₹31 | 41 of 100 | −₹266 to +₹244 |
| Overnight / liquid fund (~6.5% a year) | ~₹0 | **+₹5** | ~100 of 100 | about +₹5 |

**What the numbers say:**
- For small amounts over short periods, **splitting into many stocks loses money**, because the per-stock charges grow with the number of stocks.
- Diversification for ₹10,000 over 3 days means **one ETF or fund that already holds many stocks**.
- No stock mix showed a reliable 3-day profit after costs. The only near-certain 3-day gain is an overnight or liquid fund (a few rupees).
- The time-bound planner below will say this, with the simulation behind it, and will change its answer as the amount and the period grow. For example, over 3 years equity index funds beat an FD in 65–85 of 100 futures.

**The maths of diversification** (to be shown in the app):
- portfolio risk is √(wᵀΣw); spreading lowers risk only to the extent correlations are below 1 (Markowitz 1952);
- covariance is shrunk because sample estimates are noisy (Ledoit & Wolf 2004);
- equal risk contribution instead of optimised weights, because optimised weights fall apart out of sample. DeMiguel, Garlappi & Uppal (2009) found 14 optimisers failed to beat 1/N;
- outcomes are **simulated**: bootstrap of joint daily returns (keeps correlations and fat tails) over the chosen period, with costs per holding;
- the loss limit is CVaR, the average of the worst 5 in 100 (Rockafellar & Uryasev 2000).

**F&O (options and futures)** stays out of suggestions, on evidence: SEBI's 2024 study found 93% of individual F&O traders lost money from FY22 to FY24 (average loss about ₹2 lakh). The app will show F&O with that reason, not hide it silently.

## Part B: the plan (five PRs, each with the gate, deploy, production smoke and screenshots)

### PR 1 `0.12-desktop-ui`: interactive charts, less on screen, instant loading
**Interactive chart component** (`apps/desktop/src/chart.rs`), drawn on GPUI canvas with gpui-component `plot` scales, with:
- a hover crosshair that reads the value under the mouse;
- drag to pan and scroll or pinch to zoom;
- double-click to reset;
- click to select a bar or point;
- range tabs.

Used for candles, line charts, and the new probability mountain (PR 3).

**Show less by default:**
- Instrument shows the action, the P&L rows (PR 2) and the mountain.
- "Is the maths real?" is collapsed (PR 3).
- Raw statistics and tables appear only on request.
- The web's TradingView widget and the boxed (modular) layout are removed. The web keeps only what the desktop also shows, and the desktop is the main app.

**Instant loading:**
- **Server:** the brief and the Today list are stored on the Railway volume (`/data/brief.json`, `/data/today.json`) and served at once (stale while revalidating).
- **The brief is rebuilt only when its facts change** (hash of actions, flags and news leans), so Gemini is called only then.
- **Desktop:** keeps the last Today, brief and each instrument on disk (`~/Library/Caches/gm-desktop`), shows them instantly with their age ("as of 09:41"), and refreshes in the background.

### PR 2 `0.12-short-term-pnl`: profit and loss after costs at 1 day, 3 days, 1 week, 1 month and 3 months
- `validation.rs` `CHANCE_HORIZONS = [1, 3, 5, 21, 63]`. Each check gains, all walk-forward and tested like `range_held`:
  - profit and loss chances **after costs** (delivery cost plus the DP charge);
  - the worst 1 in 20 in ₹;
  - the net range;
  - `touch_loss`: the chance of being down X% at any point before selling.
- `plain.rs` gives a `pnl` row per period for an amount. The UI shows five interactive rows: hover one for its numbers, click it to open its mountain.

### PR 3 `0.12-quant-scoreboard-stochastic`: "Is the maths real?" and the stochastic models, judged on risk
**Scoreboard** (`plain::scoreboard`): one line per claim (ranges, direction, chance of a gain, volatility models, timing rules, holder rule, news, each stochastic model), each with:
- ✔ Real / ✘ Not real / – too little data;
- the test and its number.

**Models** (`analysis/stochastic_models.rs`, seeded, fitted with the existing Nelder–Mead):
- Merton jump-diffusion;
- Heston stochastic volatility;
- Ornstein–Uhlenbeck residual (pull-back and half-life);
- Itô volatility drag (μ − σ²/2 in one sentence);
- first-passage (barrier) loss chances;
- **Fokker–Planck** solved on a grid (Crank–Nicolson) for the exact outcome density.

Each is scored walk-forward at 1/3/5/21/63 days against past stretches (pinball loss, coverage, Diebold–Mariano). A model leads only if it wins.

**Order:** research first (`scripts/research/stochastic_check.py`, tables to METHODOLOGY.md); reference values in `reference.json` (scipy); Fokker–Planck checked against the closed-form lognormal.

### PR 4 `0.12-universe`: every NSE/BSE stock, ETF and fund, with suggestions and reasons
**Data, official and free:**
- **NSE and BSE bhavcopy** every evening (about 2,200 NSE equities and 250 ETFs; BSE for listings only on BSE);
- **AMFI's daily NAV file** and NAV history for mutual funds (about 1,500 schemes, with category, and exit loads from scheme data);
- 10-year history built once from the archives (the fetcher exists: `scripts/research/fetch_bhavcopy.py`, extended to keep every symbol).

**Screen**, nightly and pure (`analysis/screen.rs`):
- liquidity (median traded value; impact cost from the square-root law);
- history length;
- volatility and its ratio;
- bad-print and split checks;
- long-run chance against an FD;
- costs per holding.

**Suggestions, each with its reason:**
- **Avoid:** illiquid (costly to exit), under 2 years of history, extreme volatility, persistent data problems, F&O (SEBI study).
- **Consider:** what passes the screen, ranked by the evidence for the chosen period. Broad index funds and ETFs lead for long horizons. Single stocks are ranked only if a factor tested across the **whole** universe passes walk-forward with deflated Sharpe ≥ 0.95. A research step comes first: within the NIFTY 50, momentum and low volatility failed, and the broader universe is untested.

**UI:** search the whole universe; Today and the brief suggest from it, not from 66 fixed names.

### PR 5 `0.12-goal-planner`: time-bound diversification across everything
**Input:** amount, period (1 day … 3+ years) and maximum acceptable loss.

**Method:**
- candidates from the PR 4 screen (stocks, ETFs, funds, gold, liquid and overnight funds, FD as a reference);
- a **Monte Carlo of the whole portfolio**: block bootstrap of joint daily returns over the period, 10,000 futures, with each holding's real costs (STT, stamp, DP, expense ratio, exit load) and whole units;
- choose weights (equal-risk on the shortlist, plus a cash-like fund) that maximise the chance of beating an overnight fund **after costs** with CVaR within the loss limit;
- compare against simple choices: one index ETF, 1/N, FD.

**Output:**
- what to buy, in units;
- the probability mountain of the portfolio's ₹ result;
- the chance of profit;
- the worst 1 in 20;
- the costs;
- a line such as "for 3 days, the best expected result is an overnight fund (+₹5); stocks gave a profit 46 times in 100 and cost ₹38".

**Tested:** walk-forward replay of the planner's own picks on 2019–2026 against those simple choices.

## Order and checkpoints
1. PR 1 (UI and caching), then PR 2 (P&L): visible improvements first.
2. PR 3 research tables, then report to the owner before any model leads.
3. PR 4 data and screen (the 10-year all-symbol fetch is about 40 minutes per exchange).
4. PR 5.

## Not doing (reasons in Part A)
- Nelson's quantum stochastic mechanics as a feature (a bounded research test only if the owner asks);
- direction forecasts;
- visual chart patterns;
- F&O suggestions;
- placing orders.

## Verification
- **Unit tests:**
  - net ranges hold 90 ± 3 on i.i.d. data, and `touch_loss` matches the reflection-principle formula;
  - Merton and Heston recover simulated parameters;
  - Fokker–Planck matches the lognormal within 1%;
  - the planner never exceeds the amount, always includes costs, and picks a cash-like fund when expected returns are zero;
  - the screen's rules.
- **Gate:** `scripts/check.sh` (including the desktop app) and CI on Ubuntu and macOS.
- **Smoke:** production smoke covers five P&L periods, the scoreboard, the cached brief served in under 1 s, a universe search returning non-NIFTY names, and a planner answer for ₹10,000 / 3 days.
- **Screenshots:** desktop screenshots against production, including hover and zoom states, driven by simulated mouse events in GPUI test-support.
- **Monday during NSE hours:** check the live close range, the 1-day P&L moving with the price, and the brief refresh only on changes.
