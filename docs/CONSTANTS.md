# Every number in the analysis, and where it comes from

The owner asked for no unexplained hardcoded numbers (27 Nov 2026). Each constant has a kind:

| Kind | Meaning |
|---|---|
| **Fitted** | Estimated from data by the app, or once by us with the method and date given |
| **Literature** | A published parameter, kept fixed on purpose: choosing it from the same data would overfit |
| **Convention** | A standard statistical choice |
| **Market fact** | A rule or price of the market, with source and date; check it when the rule changes |
| **Judgement** | Our choice, not yet measured. The plan to replace it is given |
| **Product** | What the app shows, not a claim about markets |
| **Engineering** | Speed, limits and caching, with no effect on the numbers |

`gm-domain`'s test `every_constant_is_registered` fails if a `const` there is missing below, and
`gm-api`'s `every_numeric_constant_is_registered_with_its_file` does the same for the server and its studies (#173).

## Data quality (`quality.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `OUTLIER_ROBUST_Z` | 8 | Convention | P(\|Z\| > 8) ≈ 1e-15 under a normal, ≈ 0.4% under t(3): an outlier worth a look |
| `MAD_TO_SIGMA` | 1.4826 | Convention | Consistent scale of the median absolute deviation under normality |
| `STALE_CALENDAR_DAYS` | 5 | Market fact | A weekend plus a two-day exchange holiday |
| `OHLC_TOLERANCE` | 1e-6 | Engineering | Vendors round prices to the tick |
| `BAD_PRINT_JUMP` | ln 2 | Market fact | A halving or doubling in a day is beyond every exchange band read (NSE: 20%) |
| `BAD_PRINT_MAX_RUN` | 5 | Fitted | The longest vendor bad-print runs seen in Yahoo data: 2 days (GOLDBEES 2019, MON100 2021); 5 leaves room |
| `SPLIT_RATIOS` | 1:2, 1:3, 1:4, 1:5, 1:10 splits, 1:2 bonus, reverse | Market fact | The share-split and bonus ratios Indian and US companies use |
| `SPLIT_TOLERANCE` | 0.03 (log) | Judgement | A normal day's move on top of the split ratio |
| `SPLIT_MIN_JUMP` | 0.37 (log) | Market fact | Beyond NSE's 20% daily band; a 1:2 bonus (2/3) still qualifies |

## Distribution, volatility, risk, forecasts
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `MIN_RETURNS` | 60 | Convention | Below about three months, moments and tests mean little |
| `EWMA_LAMBDA` | 0.94 | Literature | RiskMetrics (J.P. Morgan/Reuters 1996), daily data |
| `SCALE` | 100 | Engineering | GARCH is fitted on percentage returns for numerical stability |
| `TERM_HORIZONS` | 1, 5, 21, 63 | Product | A day, a week, a month, a quarter |
| `LEVELS` | 95%, 99% | Convention | Basel and industry VaR/ES levels |
| `NORMAL_NU` | 200 | Engineering | Above this, t ≈ normal; statrs' t quantile hangs for huge ν |
| `DEFAULT_HORIZONS`, `CHANCE_HORIZONS` | 5, 21, 63 | Product | A week, a month, three months |
| `HORIZONS` (rules) | 1, 2, 3, 5, 10, 21, 63 | Product | Holding periods traders use, from a day to a quarter (short ones added 28 Nov 2026) |
| `DEFAULT_PATHS` | 2,000 | Engineering | Quantile error under 1 point at the 5/95% levels |
| `MAX_PATHS` | 20,000 | Engineering | Request limit |
| `PATHS` (long run) | 2,000 | Engineering | As above |
| `QUANTILES` (montecarlo) | 5, 25, 50, 75, 95% | Product | The 50% and 90% bands drawn |
| `SAMPLE_PATHS` | 30 | Product | Paths drawn faintly behind the fan |
| `YEARS` | 1, 3, 5 | Product | Holding periods compared with a fixed deposit |
| `REALISTIC` (`planner.rs`) | 5% | Judgement | A profit goal no choice reaches in at least 5% of futures is called unrealistic for the period |
| `GOAL_HORIZONS` (`goal.rs`) | 1, 3, 5, 21, 63 sessions | Product | Profit goals are asked about the same periods as the profit-or-loss ranges |
| `BAD_Q`, `GOOD_Q` (`montecarlo.rs`) | 0.1, 0.9 | Convention | The tracks the highlighted "bad" and "good" futures follow: 10% of futures end below / above them |
| `END_BAND` (`montecarlo.rs`) | 2.5 percentiles | Convention | A highlighted future must end within this of its quantile, so its label ("10% ended higher") is true of it |
| `Z95` (`montecarlo.rs`) | 1.959964 | Math | Two-sided 95% normal quantile, for the simulation's margin of error on a chance (`chance_error`: Z95 · √(0.25/n)) |

## Validation (`validation.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `WARMUP` | 500 | Convention | About two years before the first out-of-sample forecast |
| `GARCH_REFIT_EVERY` | 63 | Convention | "Refit quarterly, filter daily" practice |
| `HISTORICAL_WINDOW` | 500 | Convention | Two-year historical-simulation window |
| `QUANTILES` (validation) | 1, 5, 25, 50, 75, 95, 99% | Convention | Pinball grid; 1% and 5% double as VaR levels |

| `RANGE_PERCENTILES` | 5, 25, 50, 75, 95 | Convention | The usual 90% interval plus the middle half. The 5–95 band built from past stretches held 90% at 1 week, 89 at 1 month and 86 at 3 months on the NIFTY 50 (walk-forward, `scripts/research/range_check.py`) |

## Plain words (`plain.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `RETEST_SESSIONS` (gm-api `bin/holder_band.rs`, 0.34) | 120 NSE sessions | Judgement | The holder band's retest decides only after about six months of days it never saw |
| `LEAD_ALARM_AFTER`, `LEAD_ALARM_SHARE` (gm-api `lib.rs`, 0.37) | 10 leads, 50% | Judgement | "Is it working?" warns when, after 10 model leads in a day, under half passed the figure checks (docs/FAILURES.md 3b) |
| `LIVE_MIN_SESSIONS` (gm-api `intraday.rs`, 0.34) | 10 sessions | Judgement | A live intraday record is judged "lost reliably" (t ≤ −2 over sessions) only after this many sessions; trades on one day move together (Petersen 2009) |
| `HOLD_BAND` | 30 points of exposure | Estimated | The holder rule's no-trade band: `bin/holder_band` on 1,361 NSE shares 2016–26, chosen by a rule written beforehand (`docs/plans/phase-0.33.md`) |
| `KEEP_ABOVE` | 70% | Derived | 1 − `HOLD_BAND`: a smaller cut is inside the band, so "keep" |
| `STORM_ABOVE` | 95% | Judgement | The lean's swings vote: stormy when volatility is about 5% above its usual (the value the lean was tested with) |
| `JUMP_DIFFUSION_FROM` | 63 sessions | Fitted (research) | From 3 months the Merton jump-diffusion gives the range: held 89 vs 85% for past stretches on the NIFTY 50, equal pinball loss (`stochastic_check.py`) |
| `REFIT_EVERY` | 250 sessions | Convention | Refit the jump-diffusion yearly in its walk-forward test |
| `DAILY_JUMPS`, `FIT_DAYS` | 5, 750 | Convention | Jump terms in a day's likelihood; fit on about 3 years, as in the research |
| `TOO_NARROW_Z` | 2.326 | Convention | One-sided 5% binomial test of a range's hit rate, Bonferroni-corrected for the five periods |
| `NEWS_EVIDENCE`, `STOCHASTIC_EVIDENCE` | text | Fitted (research) | Results of `news_next_day.py` and `stochastic_check.py` quoted in the scoreboard |
| `DP_CHARGE` | ₹15.93 per stock sold | Market fact | Depository charge: ₹13.5 + 18% GST at the largest discount broker (Nov 2026); per stock per day sold |
| `SHORT_TERM_EVIDENCE` | text | Fitted (research) | The short-term answer's evidence: `scripts/research/quant_study.py` and `news_next_day.py` on 10 years of NSE bhavcopy (28 Nov 2026) |

## Trading rules (`signals.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `W` (trend) | 200 | Literature | Faber (2007): 200-day average |
| `LOOKBACK`, `SKIP` | 252, 21 | Literature | Jegadeesh & Titman (1993): 12-1 month momentum |
| `W` (reversal) | 5 | Literature | Lehmann (1990): weekly reversal |
| `W` (volume) | 20 | Literature | Gervais, Kaniel & Mingelgrin (2001): volume against the recent month |
| RSI 14 at 30/70 | 14, 30, 70 | Literature | Wilder (1978) |
| `RANK_WINDOW` | 252 | Convention | "Unusual" against the previous trading year |
| `ROUND_TRIP_COST` | 0.25% | Market fact | STT 0.1% each side, stamp duty 0.015%, exchange and SEBI fees, GST, spread allowance (zero-brokerage delivery, 2026). Per-stock spreads from daily ranges are a planned refinement |
| `MIN_INDEPENDENT` | 30 | Convention | Normal approximation to the binomial needs n ≳ 30 |
| `FAMILY_ALPHA` | 5% | Convention | Holm family-wise error rate (strict test) |
| `CALL_PROB` | 80% | Judgement (owner decision, 27 Nov 2026) | The chance of beating costs a call needs |

## News (`news_reader.rs`, `news.rs`, `macro_news.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `NON_VOTING` | general, price_move | Convention | Price reports and chatter describe, not explain |
| `fit_bar` (was `FIT_T` 1.96) | Student t 97.5% at n − 1 (2.045 at n = 30) | Convention | Two-sided 5% on a t-statistic, as a t (0.37, #375: the normal 1.96 was too lenient for small samples) |
| `MIN_FIT_EVENTS`, `MIN_EVENTS` | 30 | Convention | As `MIN_INDEPENDENT` |
| `MATERIALITY_WEIGHT` | 0.25/0.5/1 | Judgement, **superseded** | Used only until the calibration fit is authoritative (30+ events in any kind). On 3 years of backfill no kind of news moved prices after it was published, so news no longer votes |
| `STRONG_SCORE` | 0.9 | Judgement, **superseded** | As above; the fitted vote compares the expected move with `ROUND_TRIP_COST` |
| `HALF_LIFE_HOURS` | 48 | Judgement | Fade of a story's weight. Only matters if a kind of news earns a weight; then fit it from the 1/2/5/10-session decay |
| `STORY_WEIGHT`, `LEAN_SCORE` | 0.5, 0.25 | Judgement | Desk leans (shown as pointers, never calls). To be fitted on market events once 30+ per asset |

## Track record (`track_record.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `REBALANCE` | 5 sessions | Convention | Weekly rebalancing keeps trading costs low (daily changes cost more than they save) |
| `WARM_UP` | 250 sessions | Convention | A year of history before "normal volatility" is known |
| `DEPOSIT_RATE` | 7% | Market fact | What un-invested money earns in the replay; the page's FD default |

## Comparison (`multi.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `MIN_SYMBOLS`, `MAX_SYMBOLS` | 2, 10 | Product | |
| `MIN_COMMON_DAYS` | 120 | Convention | About six months in common before correlations are shown |
| `ROLLING_WINDOW` | 63 | Product | Three-month rolling correlation |

## Screen (`screen.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `MIN_TRADED_VALUE` | ₹1 crore a day (median, past year) | Judgement / market practice | Below it, selling moves the price against you; the usual liquidity floor in Indian index rules |
| `MIN_DAYS` | 500 trading days | Convention | About two years: enough to judge swings |
| `MOMENTUM_TOP`, `MOMENTUM_EVIDENCE` | 30 stocks, text | Fitted (research) | The momentum lean as tested in `universe_study.py`: top 30 by 12-1 month return among liquid stocks; +0.67%/month vs the market after costs, deflated 63% |
| `BAD_DAY_MIN_RETURNS` | 100 daily returns | Convention | Five days in the worst-5% tail before the screen quotes a "bad day"; recent listings gave a meaningless, even negative, figure (0.37) |
| `MAX_VOL` | 60% a year | Judgement | A bad day (the worst 5%) then costs about 6% of the holding, over three times the NIFTY 50's |

## Regime (`regime.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `MA_DAYS` | 200 sessions | Convention | The usual 200-day average; the trend feature is the log distance from it |
| `FEATURE_DAYS` | 21 sessions | Convention | A trading month, for the return and downside-deviation features (as in Shu, Yu & Mulvey 2024 [R3]) |
| `LAMBDAS` | 1, 4, 16, 64 | Fitted (validation) | Jump penalties tried; one is chosen per instrument on the first half of the walk-forward (time-series CV, as in [R3]) |
| `ONLINE_DAYS` | 250 sessions | Convention | Trailing window behind each online label (Nystrup et al. 2020 [R2] online inference); a year |
| `FIT_ITERS` | 25 | Numerical | Label/centre alternations; converges in a few on real data |
| `REFIT_EVERY` | 250 sessions | Convention | Refit once a year in the walk-forward (as the jump-diffusion) |
| `MIN_SAME` | 20 windows | Judgement | Below this, a regime forecast falls back to the plain one (too few windows to estimate a share) |
| `FAMILY_ALPHA` | 0.05 | Convention | Holm family-wise error across the periods tested |
| `BLOCKS` (test) | 20 | Test fixture | Years of planted regimes in the unit test |

## Filtered historical simulation (`filtered.rs`, `montecarlo.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `PATHS` (filtered) | 400 per date | Numerical | Enough for the 5%/95% quantile per date; the test counts hundreds of dates |
| `REFIT_EVERY` (filtered) | 250 sessions | Convention | GARCH refitted once a year in the walk-forward |
| `TOO_NARROW_Z` (filtered) | 2.326 | Convention | One-sided 1%: a range held too rarely fails, as in `plain` |
| `SEED` | fixed | Determinism | The walk-forward gives the same result on the same data (Principle 5) |
| `LIKELY_SHARE` | 0.2 | Judgement | The "most likely area" is the narrowest price range holding a fifth of the endings (a highest-density interval) |

## Event study (`event_study.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `ESTIMATION` | days [−250, −30] | Convention (cited) | MacKinlay (1997): about a year before, ending a month before so the run-up doesn't bias α, β |
| `WINDOWS` | [−1, +1], [0, +5], [0, +20] | Convention (cited) | The announcement days, the next week and the next month (MacKinlay 1997) |

## NSE cross-check (`quality.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `CROSS_CHECK_SESSIONS` | 20 sessions | Convention | The last trading month (#45) |
| `CROSS_CHECK_TICK`, `CROSS_CHECK_REL` | ₹0.05 or 0.1%, whichever is larger | Market rule / judgement | One NSE tick; 0.1% allows the vendor's rounding |

## Brownian motion and diffusion (`diffusion.rs`, 0.19)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `DFA_SCALES` | 10, 14, …, 160 days | Convention | About ×√2 apart (equal weight on a log scale), at least 4 points per window and no scale above a tenth of the series (Hardstone et al. 2012, [R49]); a scale is used only when it fits ten windows |
| `WINDOW` | 500 days | Convention | History behind each walk-forward √t range: two years, as the validation's warm-up |
| `SQRT_T_HORIZONS` | 5, 21, 63 days | Convention | A week, a month and a quarter, the app's own periods |
| `BROWNIAN_ALPHA` | 5% | Convention | Significance of the Brownian check's yes/no answers, as the tests it reads |

## The lean (`lean.rs`, 0.20)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `TREND_DAYS` | 200 days | Literature | The 200-day average of Brock, Lakonishok & LeBaron 1992 [R41], as signals' `trend_200d` |
| `MOMENTUM_DAYS` | 252 days | Literature | A year's look-back (Jegadeesh & Titman 1993 [R34]; Moskowitz, Ooi & Pedersen 2012 [R4]), as `momentum_12_1` |
| `SKIP_DAYS` | 21 days | Literature | The skipped last month, which reverses (Jegadeesh & Titman 1993 [R34]) |
| `HORIZON` | 21 days | Convention | A month: the shortest horizon at which momentum is documented to pay [R4], and the record's look-ahead |
| `USUAL_DAYS` | 750 days | Convention | Three years of moves as "usual", matching the 3-year horizon of the long-run answer |
| `MIN_MONTHS` | 10 months | Convention | A record from fewer separate months has a 95% range wider than about ±28 points; rarer mixes fall back to days with the same trend and momentum |
| `SHOCK_DAYS` | 21 days | Data | After a big fall, NSE's moves stay larger for about a month (0.19 aftershock study: +5–10% still at a month) |

## Exposure to market-news assets (`exposure.rs`, 0.21)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `EXPOSURE_DAYS` | 500 days | Convention | About two years of sessions: long enough for a stable beta, short enough to follow a business that changes |
| `EXPOSURE_T` | 2.0 | Convention | The usual two-sided 5% test: a share counts as tied to copper, crude or banks only when its beta beyond the market is clearly not zero |
| `MIN_TIE_BETA` | 0.5 | Judgement, uncalibrated | Market news reaches a share only through an asset it moves at least half as much as, beyond its market. Summing small cross-sector betas (−0.1 to −0.3) let one headline about carmakers change 471 shares on 5 Dec 2026 |
| `MIN_EXPOSURE_DAYS` | 120 days | Convention | About six months: fewer days give betas too noisy to act on |
| News-driven change threshold | 1 typical day | Judgement, uncalibrated | Today's moves in the assets a share is tied to change its action only when β × the move reaches one typical daily move of that share; scored in `news_flips.jsonl` (0.21) |

## Aftershocks (`aftershock.rs`, 0.19)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `SHOCK_Q` | 1% | Convention | A "big fall" is a 1-in-100-day loss, the same tail as the app's 99% VaR; Petersen et al. 2010 [R69] condition on similar extreme moves |
| `HORIZON` | 60 days | Convention | About three months, the longest horizon the app forecasts; Lillo & Mantegna 2003 [R68] follow the relaxation over a similar span |
| `GAP` | 63 days | Convention | One quarter: falls closer together are one episode, so each episode's aftershocks are counted once |

## Statistical mechanics (`statmech.rs`, 0.19)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `PE_ORDER` | 3 days | Literature | Bandt & Pompe 2002 [R50] recommend orders 3–7 with n ≫ order!; 3 gives 6 patterns, which ten years fill hundreds of times over |

## Market impact (`impact.rs`, 0.19)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `IMPACT_Y` | 1 | Literature | Y in the square-root law is "of order one" across markets (Tóth et al. 2011 [R60]; Bouchaud et al. 2018 [R61], about 0.5–1); the top of the range, so impact is not understated |

## Fat tails (`tails.rs`, 0.19)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `THRESHOLD_Q` | 95% | Convention | Losses beyond the worst 5% of days are treated as extreme. McNeil & Frey 2000 [R55] use about the worst 10% of a 1,000-day window; 5% of ten years keeps about 125 points |
| `WINDOW` (tails) | 500 days | Convention | History behind each walk-forward 99% limit, as the validation's warm-up |
| `REFIT` | 21 days | Numerical | The extreme value fit is renewed monthly in the backtest |
| `MIN_TAIL` | 50 points | Literature | Clauset, Shalizi & Newman 2009 [R51]: fewer points above x_min give unreliable exponents |

## Asset classes and costs (`asset.rs`, 0.18)
Charges from a discount broker's published schedule (zerodha.com/charges, read 3 Dec 2026). Each
round trip is buy plus sell; GST is 18% on brokerage, exchange and SEBI fees.

| Constant | Value | Kind | Basis |
|---|---|---|---|
| `US_EQUITY_INTRADAY` (`asset.rs`, 0.37) | 0.02% a round trip | Market fact | Liquid US shares and ETFs: commission-free broker, SEC and FINRA fees, a cent's spread (was typed in five places, #375) |
| `US_EQUITY_SWING` (`asset.rs`) | 0.1% a round trip | Judgement | A wider spread allowance for US shares held for weeks, as §24 used |
| `Z_975` (`numeric.rs`, 0.37) | 1.959963984540054 | Convention | Φ⁻¹(0.975), the two-sided 95% z; one copy for the Wilson interval and the Monte Carlo error (#375) |
| `NSE_SESSIONS_A_YEAR` (`asset.rs`, 0.37) | 248 | Fitted | Measured from NSE's daily files: 247.8 sessions a year, 2016–2025 (#375; was 252, the US calendar) |
| `US_SESSIONS_A_YEAR` (`asset.rs`) | 252 | Market fact | NYSE and NASDAQ trading calendar |
| `FX_SESSIONS_A_YEAR` (`asset.rs`) | 260 | Market fact | Yahoo has a currency bar every weekday (52 × 5) |
| `EQUITY_DELIVERY` | 0.25% + ₹15.93 | Market fact | NSE delivery round trip (`ROUND_TRIP_COST`) and the DP charge (`DP_CHARGE`). Shares, ETFs, and gold and silver held through ETFs. The schedule now shows DP ₹15.34; `DP_CHARGE` still uses the earlier ₹15.93 |
| `EQUITY_INTRADAY` | 0.126% | Market fact | NSE intraday equity round trip (0.23, Plan's day trade): brokerage 0.03% a side (capped at ₹20 an order), STT 0.025% on the sell, exchange 0.00297% a side (NSE uniform charge from 1 Oct 2024), SEBI ₹10/crore a side, stamp 0.003% on the buy, GST 18% on brokerage, exchange and SEBI fees, a 0.02% spread allowance; no DP charge. 0.06 + 0.025 + 0.00594 + 0.0002 + 0.003 + 18% × 0.06614 + 0.02 = 0.126% |
| `FAN_POINTS` | 60 | Display | The most days a Plan fan is drawn at (0.23); the same futures as the outcome, so its last point is the outcome |
| `CURRENCY_FUTURES` | 0.072% | Market fact | NSE currency futures: brokerage 0.03% a side (capped at ₹20 an order), exchange 0.00035% a side, SEBI ₹10/crore a side, stamp 0.0001% on the buy, GST; no STT. 0.06 + 0.0007 + 0.0002 + 0.0001 + 18% × 0.0609 = 0.072% |
| `MCX_FUTURES` | 0.088% | Market fact | MCX non-agri futures: brokerage 0.03% a side, CTT 0.01% on the sell, exchange 0.0021% a side, SEBI ₹10/crore a side, stamp 0.002% on the buy, GST. 0.06 + 0.01 + 0.0042 + 0.0002 + 0.002 + 18% × 0.0644 = 0.088% |
| `INDIAN_PAIRS` | 7 pairs | Regulation | The pairs on NSE and BSE currency derivatives: USD, EUR, GBP and JPY against INR, and EUR-USD, GBP-USD, USD-JPY. RBI lets residents deal in forex only with authorised persons and on RBI-authorised platforms or recognised exchanges (RBI Alert List, updated 19 Nov 2025) |
| `METALS`, `ENERGY` | futures codes | Convention | Yahoo's `=F` codes: COMEX/NYMEX gold, micro gold, silver, platinum, palladium, copper, aluminium; NYMEX WTI, ICE Brent, natural gas, RBOB petrol, heating oil |
| `LIVE_WITHIN_SECS` (`gm-api`) | 60 s | Measured | NSE and crypto ticks arrive every 1–3 s (25 Nov 2026); a minute without one while the market is open means a delayed feed or no trading |

## Planner (`planner.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `PATHS` | 10,000 | Convention | Futures simulated per option |
| `BLOCK` | 5 days | Convention | Bootstrap blocks of a week keep day-to-day dependence (Politis & Romano 1994) |
| `DAYS_A_YEAR` | 250 | Market fact | Trading days a year, for a cash-like fund's accrual |
| `STOP_MIN` | 0.3% | Fitted | The tightest stop-loss tried: about a third of a quiet NIFTY day's move (0.8% a day, 2024–26, the app's own analysis); tighter only sells on noise |
| `STOP_MAX` | 50% | Convention | The widest stop tried: half the price; wider is no stop |
| `STOP_STEPS` | 8 | Numerical | Halvings of the 0.3–50% range: the stop to 0.2 points, each step on all 10,000 futures |

## Day trade (`day_trade.rs`, 0.24)
| Name | Value | Kind | Source |
|---|---|---|---|
| `GAP` | 2% | Estimated | `bin/day_trade`: of the opening-gap sizes tried (1%, 2%), the buy kept a profit at 09:20 on Yahoo's 5-minute bars only from 2% (METHODOLOGY, "Day trades") |
| `STOP` | 1% | Estimated | `bin/day_trade`: of no stop, 1% and 2%, the 1% stop had the highest t at 09:20 (0.9 against 0.5 and 0.8) |
| `OPEN_MINUTE` | 09:15 | Market fact | NSE's continuous session opens at 09:15 IST |
| `ENTRY_MINUTE` | 09:20 | Estimated | The earliest entry tested at a price you could get (5-minute bars); the official open is the skewed pre-open auction price |
| `EXIT_MINUTE` | 15:20 | Market fact | Brokers square off intraday (MIS) positions from about 15:20 IST |
| `BREADTH`, `BREADTH_GAP` | 30%, 1% | Estimated | A market-wide gap-down: 30% of the scanned shares opened 1% or more lower. On 2 years of hourly bars, 2% gap-downs on such days made +0.85% a trade at the first trade with the stop (24 days, t 1.6); on their own they kept falling (−0.10% by 10:15, t −5.3) (`bin/day_trade intraday 1h`) |
| `UNIVERSE` | 150 | Display | The most traded NSE shares scanned at 09:21: one Yahoo request each, paced 4 at a time |

## Chart tools (`indicators.rs`, 0.24)
Drawing tools on the price chart, never a call. Standard parameters, as charting packages use them.
| Name | Value | Kind | Source |
|---|---|---|---|
| `RSI_PERIOD` | 14 | Convention | Wilder (1978), *New Concepts in Technical Trading Systems* |
| `MACD_FAST`, `MACD_SLOW`, `MACD_SIGNAL` | 12, 26, 9 | Convention | Gerald Appel's MACD as charting packages set it |
| `BOLLINGER_DAYS`, `BOLLINGER_K` | 20, 2 | Convention | Bollinger (2001), *Bollinger on Bollinger Bands* |
| `SWING_SIDE` | 5 | Display | A swing high or low is the extreme of 5 bars each side: about a week on daily bars |
| `ATR_PERIOD` | 14 | Convention | Wilder's average true range |
| `CONSOLIDATION_MIN` | 5 | Display | At least a trading week of tight bars |
| `CONSOLIDATION_ATR` | 1.5 | Estimated | A random walk's 5-bar range is about 2.7 ATR (√5 × 1.2), so 1.5 is tight; a steady trend of half an ATR a day breaks it (test) |

## Multi-timeframe structure (`structure.rs`, `bin/structure`, 0.30)
Fixed in CHART-TO-QUANT §21 before the test ran.

| Name | Value | Kind | Source |
|---|---|---|---|
| `SIDE` | 2 bars either side | Convention | The common fractal swing (a high above the 2 bars on each side) |
| `TOUCH_BARS` | 24 lower-timeframe bars | Convention | A zone touch stays "recent" for about a day of hours or two hours of 5-minute bars |
| `ZONES` | 3 per side | Convention | The newest live supply and demand zones; older ones are usually far from price |
| `BUY_NOW_EDGE` | +0.84% a month, t 2.9 | Estimated | Buy now against the average NSE share, 2016–26 (`bin/lean_study`); quoted in the lean's headline |
| `AVOID_EDGE` | −1.00% a month, t −5.6 | Estimated | Avoid against the average NSE share, 2016–26 (`bin/lean_study`); quoted in the lean's headline |
| `T_MIN` (gm-api `bin/claims`, 0.33) | 2.0 | Convention | Two standard errors over months: below it a quoted record is no longer evidence, and the weekly `validate` run turns red |
| `DRIFT` (gm-api `bin/claims`) | 0.25 points a month | Judgement | Re-run further than this from `BUY_NOW_EDGE` or `AVOID_EDGE` means the app's number is out of date; about a third of Buy now's standard error |
| `MAX_AGE_DAYS` (gm-api `bin/claims`) | 10 calendar days | Market fact | A long weekend plus NSE's longest holiday run; older means the daily files stopped arriving |
| `NO_SPREAD` (gm-api `bin/lean_study`) | 1e-9 | Engineering | Below it a group's monthly gaps are float rounding (the benchmark row), so no t is reported |
| `RECENT_MONTHS` (gm-api `bin/lean_study`) | 36 month starts | Product | Shown beside the two halves so a fading record is visible; not judged on alone |
| `TREND_EMA` | 200 bars | Convention | §22's trend filter: longs above the 200-bar EMA, shorts below; fixed before testing |
| `STOP_ATR` | 1.5 ATRs | Convention | §22's stop distance from the entry (ATR(14), Wilder 1978); fixed before testing |
| `GAP` | 1% | Convention | §22's smallest opening gap the gap fade trades; fixed before testing |
| Targets | 1:2, 1:3, 1:4 | Cited | The trader's own (feedback of 12 Dec 2026); each tested apart |
| Time limit | 5 days (daily→1h); the session (intraday pairs) | Convention | A swing trade's horizon; intraday trades are out by the close |

## Intraday signals (`intraday.rs`, `bin/intraday`, 0.29)
| Name | Value | Kind | Source |
|---|---|---|---|
| Opening range | 15 and 30 minutes | Cited | Crabel (1990) [R76]; both tried, both reported |
| VWAP trend point | 90 minutes in | Convention | Long enough for the day's average to settle |
| `EXIT_BEFORE` (gm-api) | 15 minutes before the close | Convention | NSE squares off intraday positions from 15:15–15:20 |
| US round trip | 0.02% | Convention | Commission-free brokers, SEC and FINRA fees, a cent's spread on liquid shares |
| `T_PASS` (`bin/intraday`) | 3 | Convention | 18 tries (3 rules × 2 sides × 3 markets), as in `bin/day_trade` |
| `TOP` (gm-api) | 30 shares a market | Convention | The most traded, so stops and exits fill; 67 requests every 5 minutes |

## Penny shares with potential (`potential.rs`, 0.29)
Written in CHART-TO-QUANT §15 step 8 before the test was run.

| Name | Value | Kind | Source |
|---|---|---|---|
| `PENNY_INR` | ₹50 | Convention | A common Indian line for penny shares; the 0.25 study reported ₹10, ₹20 and ₹50 bands |
| `PENNY_USD` | $5 | Cited | The SEC's general penny-stock price line, Exchange Act Rule 3a51-1 (exchange-listed shares are exempt from the legal definition; used here as the price line) |
| `MIN_TRADED_INR` | ₹10 lakh a day | Convention | As in the 0.25 study: enough to buy and sell ₹10,000s without moving the price much |
| `MIN_TRADED_USD` | $100,000 a day | Convention | The same idea in the US |
| `SALES_GROWTH` | 20% | Convention | Sales clearly growing; a reason, not a tested edge |
| `MAX_DEBT_TO_EQUITY` | 1 | Convention | Debt no more than what the owners have in |
| `MIN_PRICE_INR` | ₹5.20 | Estimated | The 0.25 study's safer list (the bottom fifth of penny prices was 52% wiped out) |
| `MIN_PRICE_USD` | $1 | Cited | NYSE and NASDAQ continued-listing minimum bid price |
| `MAX_SWING` | 62% a year | Estimated | The 0.25 study's safer list |
| `MAX_FALL` | 76% under the 2-year high | Estimated | The 0.25 study's safer list |

## Possible multibaggers (`bin/potential`, 0.28)
The penny view and `penny.rs` were removed in 0.28; their study stays in `bin/multibagger`.
The rule below was fixed before the test was run. Leaving out banks, lenders and investment companies was added after the first run (their free cash flow means nothing); both runs are reported in CHART-TO-QUANT §15.

| Name | Value | Kind | Source |
|---|---|---|---|
| `SMALL_INR`, `SMALL_USD` | ₹5,000 crore; $2 billion | Convention | Well inside India's small caps (AMFI counts companies ranked 251st and below by worth as small); $2 billion is the usual US small-cap ceiling |
| `FCF_YIELD` | 5% | Cited | Yartseva (2025): free-cash-flow yield was the strongest of the business numbers for 10-baggers |
| `MAX_PB` | 3 | Cited | Yartseva (2025): cheap on book value (high book-to-market) |
| `GROWTH` | 15% a year | Convention | Sales and profit both growing; Yartseva found growth with profitability, not growth alone |
| `MAX_DE` | 0.5 | Convention | Debt at most half of equity, so a bad year doesn't sink it |
| `START` | 1 Jul 2024 | Data | Yahoo's statements reach back about four years: the first start with two published years |
| `PUBLISHED_DAYS` | 90 | Convention | A year's results counted only 90 days after it ended (Indian results come within 60 days, US annual reports within 60–90) |

## The company side (`company_view.rs`, 0.26)
| Name | Value | Kind | Source |
|---|---|---|---|
| `GROWTH_REASON` | 30% | Convention | Profit up or down 30% on a year is named as a reason; a reason, not a tested edge |
| `HIGH_DEBT` | 1.5× equity | Convention | A common lender's comfort line for non-financial companies; a red flag, not a tested edge |
| `DEBT_JUMP`, `DEBT_MATTERS` | 30%, 0.5× equity | Convention | Debt up 30% on a year is a red flag when debt is already half of equity or more; from a smaller base it is noted, not flagged. Not a tested edge |

## Today's close odds (`close_range.rs`, 0.26)
| Name | Value | Kind | Source |
|---|---|---|---|
| `CLOSE_ODDS_SPREAD` | 0.61 | Estimated | `bin/close_odds`: fitted by the Brier score on 300 NSE shares' 5-minute bars before 21 Oct 2026; on the sessions after, the chance was calibrated (said 70–80%, 74.4% closed up; said 20–30%, 27.1%) and beat a coin (Brier 0.25) and "stays as now" at 10:00, 12:00 and 14:00 |

## Sell now (`lean.rs`, 0.26)
| Name | Value | Kind | Source |
|---|---|---|---|
| `URGENT_DAYS` | 2 usual days | Estimated | `bin/lean_study`: a one-session fall of 2+ usual days under the 200-day average lagged the average NSE share by 1.24% over 5 sessions (t −6.7) and 2.10% over 21 (t −4.5), in both 2016–20 and 2021–26 |
| `TRAIL`, `TRAIL_DAYS` | 10%, 21 sessions | Estimated | `bin/lean_study`: 10% or more under the highest close of the last 21 sessions lagged the average share by 0.64% over 21 sessions (t −4.0), in both halves |

## The business against its industry (`business.rs`, 0.27)
| Name | Value | Kind | Source |
|---|---|---|---|
| `MIN_PEERS` | 5 companies | Convention | Fewer in an industry and its median is too thin to compare with |
| `MARGIN_GAP` | 5 points | Convention | An EBITDA margin or return on equity this far from the industry median is named; a reason, not a tested edge |
| `GROWTH_GAP` | 10 points | Convention | Sales growth this far from the industry's is named as demand rising or losing ground; a reason, not a tested edge |
| `PRICEY`, `CHEAP` | 2×, 0.7× the industry's EV/EBITDA | Convention | Priced at twice its peers' multiple or more, "much is already in the price"; at 0.7× or less, "cheaper than its peers"; reasons, not a tested edge |

## Corporate actions in NSE's files (`quality.rs`, 0.27)
| Name | Value | Kind | Source |
|---|---|---|---|
| `MAX_REAL_MOVE` | 0.405 (about +50% or −33% a day) | Convention | NSE's price bands cap most shares at 20% a day; shares with derivatives widen their band 10% at a time. A bigger move in the daily files is a split, bonus or consolidation whose previous close wasn't adjusted (about 1,100 days since 2015), or a bad print |

## The most probable value (`plain.rs`, 0.27)
| Name | Value | Kind | Source |
|---|---|---|---|
| `COIN_TOSS_LOW` | 45% | Convention | A few days' trade with under this chance of a profit after costs is "not worth it"; from it up, "a coin toss": no short-term rule passed on NSE (`bin/day_trade`, `bin/chart_vs_maths`) |
| `PEAK_GRID` | 200 points | Numerical | Where the kernel density of a result is read to find its peak; the bandwidth is Silverman's rule of thumb (Silverman 1986, *Density Estimation*, eq. 3.31: 0.9 · min(sd, IQR/1.34) · n^(−1/5)) |

## Chart signals (`indicators.rs`, 0.26)
| Name | Value | Kind | Source |
|---|---|---|---|
| `RSI_LOW`, `RSI_HIGH` | 30, 70 | Convention | Wilder (1978)'s oversold and overbought levels; scored on NSE in `bin/chart_vs_maths` |
| `BREAKOUT_DAYS` | 20 | Convention | Donchian's 20-day breakout; also the window for usual volume |
| `VOLUME_SURGE` | 3× | Convention | A common "volume spike" reading; the one signal that held up on NSE (as sell) in `bin/chart_vs_maths` |
| `HIGH_DAYS` | 252 | Convention | About a year of NSE sessions, for a 52-week high |
| `SIGNAL_AVERAGES` | 5, 10, 20, 50, 200 | Convention | The averages chart users watch (0.24's chart tools) |
| `AVERAGE_PAIRS` | 5/20, 20/50, 50/200 | Convention | The average crosses chart users watch; 50/200 is the golden and death cross |
| `CHART_SIGNALS` | 29 signals | Convention | The list of chart signals scored on NSE (`bin/chart_vs_maths`, CHART-TO-QUANT §16) |

## Mix (`mix.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `ERC_ITERATIONS` | 500 | Numerical | Fixed-point equal-risk iteration (Chaves, Hsu, Li & Shakernia 2012) converges in tens; a test checks contributions equal within 1% |

## Warnings (`warnings.rs`, #174)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `LOOKBACK` | 60 sessions | Convention | About three months of the listing's own days: recent enough to be its current normal |
| `MIN_HISTORY` | 40 days | Convention | Enough points for a stable median and MAD |
| `ALERT_Z` | 4 robust σ | Convention | Once in ~15,000 days under a normal; fat tails make it commoner, and the study measures what follows |
| `MAD_TO_SIGMA` | 1.4826 | Convention | Consistent scale of the MAD under normality |
| `LOW_DELIVERY_SHARE` | 0.5 | Convention | Delivery under half its own usual level on a volume spike: most volume bought and sold within the day |
| `PRICE_BANDS` | 2%, 5%, 10%, 20% | Market fact | NSE's daily price bands for shares outside the derivatives segment |
| `BAND_SLACK` | 0.25 percentage points | Convention | Closing on a band after tick rounding |
| `AHEAD` | 5 sessions | Convention | "Smoke before fire": a week ahead (the #174 scope: 1–5 days) |
| `BIG_MOVE_SIGMA` | 2 | Convention | A big move: beyond 2σ of the listing's usual (robust) swing over the week, market-adjusted |
| `MIN_FIRINGS` | 30 | Convention | Fewer firings in the test half can't establish a rate |
| `FAMILY_ALPHA` | 0.05 | Convention | Holm (1979) across the six detectors |
| `ALL` (`Detector::ALL`) | the six detectors | Definition | The list the study runs over |

## The partner's 5-Star Setup (`setup.rs`, #229)
Each rule is the book's (R. Magajikondi, *The Power of One Setup*), turned into a number before any
test; docs/CHART-TO-QUANT.md gives the page. Where the book gives a range we take its middle, and the
study reports how much each choice matters.
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `TREND_FAST`, `TREND_SLOW` | 50, 200 sessions | Partner's rule | "Above the 50 and 200 EMA" |
| `BASE_MIN`, `BASE_MAX` | 80, 170 sessions | Partner's rule | A 4–8 month base, at about 21 sessions a month |
| `MAX_DEPTH` | 25% | Judgement | The book says "shallow" without a number; 25% is the common chart-trader limit. The study also runs 15% and 35% |
| `RIGHT_SIDE` | 10 sessions | Judgement | "The right side": the last two weeks of the base |
| `TIGHT_RATIO` | 1.0 | Fitted (by frequency, not returns) | "Tight, smaller candles". The first guess, 0.6 of the base's daily range, held for 10 of 2,888 NSE breakouts (2016–26): at a breakout the last two weeks are usually wider than the base (median 1.12). 1.0 keeps the tightest third; the study also reports the tightest tenth (0.84) and no tightness rule |
| `MOTHER_BODY`, `BODY_AVG` | 1.5×, 50 sessions | Judgement | "A big mother candle": a body well above the usual |
| `TOUCH_BAND`, `TOUCH_GAP` | 1%, 10 sessions | Judgement | Separate touches of the same resistance |
| `MAX_STOP` | 4% | Partner's rule | The book's widest stop |
| `BREAKEVEN_AT` | 3.5% | Partner's rule | "Breakeven after +3–4%" (the middle) |
| `PARTIAL_R` | 3 | Partner's rule | "Sell half at 1:3" |
| `TRAIL` | 10 sessions | Partner's rule | The book trails on the 10 EMA; the call on the 10 MA |
| `QUICK_GAIN`, `QUICK_DAYS` | 10%, 2 sessions | Partner's rule | The call: "book +10% in 1–2 days" |
| `MAX_HOLD` | 250 sessions | Convention | A trade still open after a year is valued at that close |
| `COST` | 0.25% a round trip | Market fact | NSE delivery: STT, stamp duty, exchange and SEBI fees, GST, DP charge, spread (as `plain.rs`) |
| `EULER_GAMMA` | 0.5772… | Convention | Euler–Mascheroni constant, in the expected maximum of normals (Bailey & López de Prado 2014) |
| `WATCH_NEAR` (`gm-api` `exchange.rs`, #231) | 5% | Partner's rule | The 5-Star watch lists stocks within 5% under the base's high: the book's "close to resistance" |

## Sizing (`sizing.rs`, #230)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `RISK_NORMAL` | 0.6% of capital | Partner's rule | The book's normal risk per trade (the call said 2–4%; the written rule is kept, and the user can change it) |
| `RISK_AFTER_LOSSES` | 0.3% | Partner's rule | The book: halve risk after consecutive losses |
| `RISK_BAD_MARKET` | 0.25% | Partner's rule | The book: NIFTY under its 10 EMA |
| `LOSSES_IN_A_ROW` | 2 | Judgement | "Consecutive losses": two in a row |
| `ACCOUNT_FALL` | 10% | Product | A fall of the account worth a warning |
| `STREAK_PATHS` | 10,000 | Engineering | Simulation error under ±1 point at 95% |

## The self-learner and its scorecard (`learner.rs`, `scorecard.rs`, §27)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `PRIOR` | 1e4 | Convention | RLS's diffuse start, P₀ = 1e4·I, as §26-E ran: ridge with penalty 1e-4, negligible against 30-minute returns' scale |
| `BLOW_UP` | 1e6 | Judgement | §27's guard, fixed before the run: ‖w‖ or trace(P) past this means wind-up (P grows as λ⁻ⁿ without new information); 25× trace(P₀) |
| `ERRORS_KEPT` | 500 | Judgement | P(up)'s scale: the RMS of the last 500 errors, about 50 sessions of one share (§27, fixed before the run) |
| `ERRORS_MIN` | 30 | Convention | No P(up) from fewer than 30 errors (§27) |
| `RELIABILITY_BINS` | 10 | Convention | Deciles of the forecast probability (§27) |
| `LOG_LOSS_EPS` | 1e-15 | Convention | Probabilities clipped to [ε, 1 − ε] for log loss, as scikit-learn does |
| `SESSIONS_TO_JUDGE` | 20 | Judgement | The live hit-rate rule pauses the learner only after 20 sessions (§27, fixed before the run) |
| `SESSIONS_TO_RESUME` | 10 | Judgement | A paused learner resumes only 10 sessions after its CUSUM clears (§27) |
| `PLACEBO_DRAWS` | 200 | Engineering | Placebo p to about ±0.04 (95%) at p 0.1; seeded |

## Legacy and numerical
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `A`, `B`, `C`, `D` (`stochastic.rs`) | coefficients | Literature | Acklam's rational approximation to the normal quantile |

## The evaluation kit (`evaluate.rs`, 0.38, #380)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `FAMILY_ALPHA` | 0.05 | Convention | The false-finding rate allowed across every try in the ledger; Bonferroni and Holm divide it among them (Holm 1979; Harvey, Liu & Zhu 2016) |

## The replay engine and the risk levels (`replay.rs`, 0.38, #379)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `SAFE` | risk 0.25% a trade; stop for the day at −0.75%; at most 1× | Judgement | The owner's numbers (21 Dec 2026, docs/plans/phase-0.37.md §7). Each level's tested chance of a 10% account fall is shown beside it, so the numbers are judged by their result |
| `MEDIUM` | 0.5%; −1.5%; at most 2× | Judgement | As above |
| `AGGRESSIVE` | 1%; −3%; at most 5× | Judgement; market fact | As above; 5× is SEBI's intraday ceiling (margin at least 20% of the position) |

## Outside the domain crate
| Number | Value | Kind | Where and basis |
|---|---|---|---|
| `LIVE_MAX`, `LIVE_WATCH` (`lib.rs`) | 50 symbols, 2 min | Judgement | A page of Explore per `/live` request; a symbol stays on the stream 2 minutes after it was last asked for |
| `SHORT_DAYS` (gm-api `plan.rs`, 0.29) | 21 trading days | Convention | Under a month, the period line compares trading costs with the NIFTY ETF's typical result |
| Default loss limit (app `settings.rs`, 0.29) | 10% of the amount (₹1,000 on ₹10,000) | Evidence | At 5%, `bin/replay_plan` picked cash 76–100% of the time at every period; at 15% shares were picked. 10% sits between, and the % is shown beside the box |
| `STOCKS_FROM_DAYS` (gm-api `plan.rs`) | 126 trading days | Evidence | No tested method picks single stocks over days or weeks (0.6); the momentum lean was tested on month-long holds over years (#175) |
| `MAX_CHARGE_SHARE` (gm-api `plan.rs`) | 0.5% of the amount | Judgement | The DP charges on selling (₹15.93 each) stay within this, which sets how many stocks an amount holds (₹10k: 3, ₹1 lakh: 10) |
| `KEEP_DAYS`, `PACE` (`exchange.rs`) | 520 trading days, 0.7 s | Convention | Two years of NSE daily files kept on the volume; a polite pause between archive requests |
| `REFRESH`, `RETRY` (`funds.rs`) | 6 h, 10 min | Convention | AMFI publishes NAVs late evening; retry soon after a failure |
| `FULL_DAY` (`gm-integrations` `amfi.rs`, 0.33) | 5,000 NAVs | Market fact | A business day's AMFI history file lists over 10,000 plans; a weekend's lists only daily-priced funds (616 on 14 Nov 2026), so past NAVs read back to a full day |
| `HISTORY`, `EQUITY_GROWTH` (`plan.rs`) | 500 trading days, 11.5% a year | Convention; fitted | The planner draws from the last two years of shared days; every market holding is given NIFTY 50's ten-year average growth (the app's own analysis, ±5%) instead of its own recent run, which can't be told apart from luck or selection |
| `INDICES`, `FACTORS` (`funds.rs`) | names | Market fact | Indices Indian index funds follow, and their factor versions (a different index) |
| `DAILY_LIMIT_BACKOFF` (`llm.rs`) | 30 min | Judgement | After a "requests per day" refusal, ask again twice an hour instead of on every batch |
| `FUTURES_MAX_DAYS`, `CHART_POINTS` (`gm-api` `lib.rs`) | 1,250 sessions, 250 points | Product; engineering | The futures chart reaches five years; a drawn fan needs no more points than a chart has pixels to spare |
| Planner seed (`plan.rs`) | from the data | Convention | Period, picks, last shared trading day and amount (`data_seed`): a fresh draw each day, the same answer within one |
| `NSE_MATCHES` (`lib.rs`), `MAX_HITS` (`openfigi.rs`) | 15, 25 | Product | How many listings a backup search returns |
| OpenFIGI exchange codes (`openfigi.rs`) | IS→.NS, IB→.BO, US, LN→.L, JT→.T, HK→.HK, … | Market fact | Bloomberg's exchange codes for the exchanges the app charts, mapped to Yahoo suffixes |
| Home cards (`home.rs` `CARDS`), `RECENT` (`settings.rs`), `HEADLINES` | NIFTY 50, Sensex, Bank Nifty, USD/INR, Gold BeES, Bitcoin, S&P 500; 8; 5 | Product | What an Indian investor checks first; instruments and headlines kept on the home |
| `BATCH` (`llm.rs`) | 25 headlines | Judgement | One request reads up to 25; the background queue fills batches across callers |
| `PACE`, `BATCHES_PER_KEY` (`llm.rs`) | 240 background batches a day per key: 6 min with one key, 3 min with two, 2 min with three | Fitted (quota) | About half of a free Gemini key's ~500 requests a day, leaving room for the brief and retries. A 5 s pace spent two keys by 12:09 IST on 30 Nov 2026 |
| `MIN_SPLIT` (`llm.rs`) | 4 headlines | Judgement | A miscounted reply is split down to this, then left to the built-in reader, so one awkward headline costs a few calls |
| Fixed-deposit default | 7% | Market fact | `DEPOSIT_RATE` (the `/analyze` default for `fd`): a typical big-bank 1–3 year FD (Nov 2026) |
| LRS limit, TCS | $250,000 a year; 20% above ₹10 lakh (from 1 Apr 2026) | Market fact | Today page; from secondary sources (Business Today, INDmoney), check the latest notification |
| Long-run tiers | 80, 60, 45% | Judgement | Wording of the long-run answer: 80 is the owner's bar for a firm statement |
| Single-stock growth | home index's | Fitted | Across the NIFTY 50 (2016–2026), the spread of 10-year mean returns is smaller than sampling noise (τ̂ = 0) |
| Panel correlation ρ̄ | measured daily (0.25 on 27 Nov 2026) | Fitted | Design effect for the rule priors |
| Model reader pacing | 5 s, batches of 25 | Engineering | Free-tier limits |
| `CLOSE_PROFILE` (`close_range.rs`, ported from the web app) | share of variance left and 90% band per half hour | Fitted | 50 NIFTY 50 stocks × 60 days of 5-minute bars (31 Aug–27 Nov 2026); held 88.8% out of sample. Refit when the kept 1-minute bars cover a year |
| `SESSION_MINUTES`, `OC_DAYS`, `MIN_OC_DAYS` (`close_range.rs`) | 375 minutes; 250 and 60 sessions | Market fact; convention | NSE's 09:15–15:30 session; a year of open-to-close moves, and no range from under about three months |
| Cache times, timeouts, parallelism | various | Engineering | `gm-integrations` (gm-api's are each listed below, #173) |

## The API server and its studies (`gm-api`, #173)
Every numeric constant in `gm-api`, the studies under `bin/` included. The test
`constants_register::every_numeric_constant_is_registered_with_its_file` fails when one is missing.
A row counts only when it names both the constant and its file: several files reuse a name with
another value. Rows elsewhere in this register that name the file count too.

| Constant | Value (as written in the code) | Kind | Basis |
|---|---|---|---|
| `SEED` (gm-api `bin/audit_live`) | 42 | Convention | The same seed as production, so a recomputed Monte Carlo is byte-identical (principle 5) |
| `TOLERANCE` (gm-api `bin/audit_live`) | 1e-9 | Judgement | Same code, same inputs: numbers must agree to rounding (JSON keeps every f64 exactly, so any real difference is far bigger than this) |
| `PACE` (gm-api `bin/backfill_news`) | (3) | Engineering | A polite pause between archive searches |
| `BACKOFF` (gm-api `bin/backfill_news`) | (60) | Engineering | Wait after a refusal before asking again |
| `READ_BATCH` (gm-api `bin/backfill_news`) | 15 | Engineering | Smaller batches than live reading (`BATCH` 25): a long reply is more often cut short |
| `HOLDS` (gm-api `bin/chart_vs_maths`) | [1, 5, 21] | Convention | A day, a week and a month of trading days |
| `LIQUID_DAYS` (gm-api `bin/chart_vs_maths`) | 20 | Convention | Liquidity judged on the last 20 sessions, as the screen does |
| `SPLIT` (gm-api `bin/chart_vs_maths`) | (2021, 1, 1) | Judgement | The second half of the decade starts here |
| `UP` (gm-api `bin/daily_target`) | 0.10 | Product | The owner's +10% a day, tested as stated (CHART-TO-QUANT §23) |
| `DOWNS` (gm-api `bin/daily_target`) | [0.05, 0.10] | Product | The stops tried with it: stop the day at −5% or −10% (§23) |
| `LEVERAGE` (gm-api `bin/daily_target`) | [1.0, 2.0, 5.0] | Market fact | None, 2× and 5×: the most Indian brokers allow intraday (§23) |
| `START` (gm-api `bin/daily_target`) | 100_000.0 | Product | ₹1 lakh, the amount the results are told in |
| `YEAR` (gm-api `bin/daily_target`) | 250 | Convention | Trading days in a year |
| `DRAWS` (gm-api `bin/daily_target`) | 2_000 | Engineering | Bootstrap years drawn; the halving share is stable to about 1 point at this count |
| `IST` (gm-api `bin/daily_target`) | 19_800 | Convention | India's offset from UTC, 5 h 30 min, in seconds |
| `OPEN` (gm-api `bin/daily_target`) | 9 * 3600 + 15 * 60 | Market fact | NSE opens at 09:15 IST |
| `MIN_VALUE` (gm-api `bin/day_trade`) | 1e8 | Judgement | ₹10 crore traded a day: a day trade must get in and out at the price seen |
| `MIN_PRICE` (gm-api `bin/day_trade`) | 50.0 | Judgement | Above ₹50, where one tick is a small part of the price |
| `COST` (gm-api `bin/day_trade`) | 0.00126 | Market fact | `EQUITY_INTRADAY`: 0.126% a round trip on NSE intraday, no DP charge (CHART-TO-QUANT §19) |
| `STOPS` (gm-api `bin/day_trade`) | [None, Some(0.01), Some(0.02)] | Convention | No stop, 1% and 2% from the entry |
| `TOP` (gm-api `bin/day_trade`) | 300 | Engineering | The most traded shares fetched for the 5-minute check: Yahoo serves 60 sessions each |
| `FIRST_DAY` (gm-api `bin/five_star`) | (2015, 1, 1) | Market fact | Enough history before 2016 for the 200-day trend and a 170-session base |
| `MIN_VALUE` (gm-api `bin/five_star`) | 1e7 | Judgement | Liquid enough to trade at the open: ₹1 crore traded a day over the last 20 sessions |
| `RANDOM_PER_TRADE` (gm-api `bin/five_star`) | 20 | Convention | Random entries per real trade for the placebo: enough to fix its mean to a few basis points |
| `BANDS` (gm-api `bin/holder_band`) | [0.0, 0.05, 0.10, 0.20, 0.30] | Judgement | The bands compared, chosen before the run (`docs/plans/phase-0.33.md`) |
| `CASH` (gm-api `bin/holder_band`) | 0.07 | Market fact | `DEPOSIT_RATE`: what money out of the market earns (a big-bank FD, Nov 2026) |
| `MIN_VALUE` (gm-api `bin/holder_band`) | 1e7 | Judgement | The screen's liquidity bar: ₹1 crore traded on a typical day |
| `MIN_DAYS` (gm-api `bin/holder_band`) | 500 | Convention | About two years before a share is replayed |
| `T_PASS` (gm-api `bin/indicators`) | 3.0 | Convention | t ≥ 3 for a rule chosen among many (Harvey, Liu & Zhu 2016) |
| `YAHOO_VARIANTS` (gm-api `bin/indicators`) | 270 | Judgement | Variants the Yahoo run tried (13 Dec 2026), counted again when the Upstox run is deflated |
| `IST` (`learner.rs`, used by gm-api `bin/s26`) | 19,800 s | Market fact | India Standard Time is UTC+5:30, for minutes of the NSE day |
| `FROM` (gm-api `bin/s26`) | 615 (10:15) | Judgement | §26-A's entry time, fixed before the run: an hour in, past the opening's widest swings |
| `TO` (gm-api `bin/s26`) | 915 (15:15) | Market fact | Brokers' intraday square-off on NSE |
| `MIN_FIT` (gm-api `bin/s26`) | 60 days | Judgement | HAR is fitted on at least this many days before it forecasts (§26-A, fixed before the run) |
| `PROFILE_DAYS` (gm-api `bin/s26`) | 60 days | Judgement | The time-of-day profile's look-back (§26-A, fixed before the run) |
| `BGK` (gm-api `bin/s26`) | 0.5826 | Typed statistic | −ζ(½)/√(2π), Broadie, Glasserman & Kou (1997): the barrier shift for closes-only monitoring |
| `MARKS` (`learner.rs`, used by gm-api `bin/s26`) | 09:45 to 14:45, every 30 min | Judgement | §26's half-hour decision points, fixed before the run |
| `SQUARE_OFF_BAR` (`learner.rs`, used by gm-api `bin/s26`) | 914 (the 15:14 bar) | Market fact | The last minute bar before the 15:15 square-off |
| `TOP` (gm-api `bin/indicators`) | 100 | Convention | NSE's 100 most traded shares, as the Upstox minute history covers |
| `FIRST` (gm-api `bin/indicators`) | (2022, 1) | Data | The Upstox minute history starts in January 2022 |
| `MIN_VALUE` (gm-api `bin/lean_study`) | 1e7 | Judgement | The screen's liquidity bar: ₹1 crore traded on a typical day |
| `HORIZON` (gm-api `bin/lean_study`) | lean::HORIZON | Convention | The lean's own month (`lean::HORIZON`, 21 trading days) |
| `COST` (gm-api `bin/lean_study`) | 0.0025 | Market fact | 0.25% a round trip on NSE delivery (`EQUITY_DELIVERY`) |
| `BAR_T` (gm-api `bin/long_hold`) | 2.5 | Convention | t ≥ 2.5 for a few holding rules tested together |
| `LIQUID_DAYS` (gm-api `bin/long_hold`) | 20 | Convention | Liquidity judged on the last 20 sessions, as the screen does |
| `MIN_VALUE` (gm-api `bin/multibagger`) | 1e6 | Judgement | Tradeable: ₹10 lakh on a typical day of the last 20 |
| `YEAR` (gm-api `bin/multibagger`) | 250 | Convention | Trading days in a year |
| `HORIZON` (gm-api `bin/multibagger`) | 3 * YEAR | Convention | Three years: how long a multibagger is given to multiply |
| `PENNY` (gm-api `bin/multibagger`) | 20.0 | Judgement | "Penny": under ₹20 at the start (and a looser ₹50 band reported beside it) |
| `TRAIN_LAST_YEAR` (gm-api `bin/multibagger`) | 2019 | Judgement | Starts up to 2019 fit the model; later ones test it out of sample |
| `STARTS` (gm-api `bin/penny`) | [(2024, 7, 1), (2025, 1, 1)] | Data | The first starts with two published years in Yahoo's four years of statements (§15 step 8) |
| `MIN_VALUE` (gm-api `bin/physics`) | 1e7 | Judgement | Liquid: a median of at least ₹1 crore traded a day over the last year (the screen's own rule, `screen::MIN_TRADED_VALUE`), and at least four years of days |
| `MIN_DAYS` (gm-api `bin/physics`) | 1_000 | Convention | Four years of days, for the long-memory and tail fits |
| `POOLED_TAIL` (gm-api `bin/physics`) | 20_000 | Judgement | The pooled losses' x_min is searched among this many largest |
| `RMT_N` (gm-api `bin/physics`) | 200 | Judgement | Shares in the random-matrix study: the most liquid with a return on every day of the window |
| `RMT_SPECTRUM_DAYS` (gm-api `bin/physics`) | 750 | Judgement | The spectrum's window: three years of days |
| `RMT_FIT_DAYS` (gm-api `bin/physics`) | 250 | Judgement | Out of sample: a year to estimate, the next quarter to hold |
| `RMT_HOLD_DAYS` (gm-api `bin/physics`) | 63 | Convention | The next quarter, held out of sample |
| `MONTH` (gm-api `bin/physics`) | 21 | Judgement | Months ahead and behind in the temperature test, and the history before the first forecast |
| `WARMUP` (gm-api `bin/physics`) | 500 | Convention | About two years before the first out-of-sample forecast |
| `START` (gm-api `bin/potential`) | (2024, 7, 1) | Data | 1 Jul 2024: the first start with two published years in Yahoo's statements |
| `PERIODS` (gm-api `bin/replay_plan`) | [3, 5, 21, 63, 250] | Product | The planner's periods: 3 and 5 days, a month, a quarter, a year |
| `AMOUNTS` (gm-api `bin/replay_plan`) | [10_000.0, 100_000.0] | Product | ₹10,000 and ₹1 lakh, the amounts people tried |
| `LIMITS` (gm-api `bin/replay_plan`) | [0.02, 0.05, 0.15] | Product | Loss limits replayed: 2%, 5% and 15% of the amount |
| `FUND` (gm-api `bin/replay_plan`) | 118577 | Data | AMFI scheme 118577, Franklin India Liquid Fund (Direct, growth): the cash a plan parks in |
| `FIRST_YEAR` (gm-api `bin/replay_plan`) | 2019 | Data | Replays start in 2019, when the fund's and NSE's histories both cover the look-back |
| `YEARS` (gm-api `bin/stagnant`) | 5 | Judgement | "Gone nowhere for 5 years": the owner's choice (CHART-TO-QUANT §25) |
| `MIN_PEERS` (gm-api `bin/stagnant`) | 5 | Judgement | An industry's median needs 5 or more shares, fixed before the run (§25) |
| `T_PASS` (gm-api `bin/structure`) | 3.0 | Convention | t ≥ 3 for a rule chosen among many (Harvey, Liu & Zhu 2016) |
| `TARGETS` (gm-api `bin/structure`) | [2.0, 3.0, 4.0] | Convention | Targets of 2, 3 and 4 times the risk, as the traders' method states (§21) |
| `SPLIT_YEAR` (gm-api `bin/trend_study`) | 2021 | Convention | The decade split in two halves at 2021 |
| `HOLD` (gm-api `bin/us_reversal`) | 21 | Convention | A month of trading days |
| `COST` (gm-api `bin/us_reversal`) | 0.001 | Market fact | 0.1% a round trip for a US share at a discount broker (spread and fees) |
| `UNDER` (gm-api `bin/us_reversal`) | 0.10 | Judgement | "Fallen": 10% or more under its high, fixed before the run (§24) |
| `T_PASS` (gm-api `bin/us_reversal`) | 3.0 | Convention | t ≥ 3 for a rule chosen among many (Harvey, Liu & Zhu 2016) |
| `BATCH` (gm-api `bin/wording_review`) | 30 | Engineering | Strings per review request |
| `MIN_LEN` (gm-api `bin/wording_review`) | 40 | Judgement | Shorter strings are labels, ids and format fragments, not sentences |
| `PACE` (gm-api `boards.rs`) | (1) | Engineering | A pause between symbols, to be a polite client |
| `STALE` (gm-api `boards.rs`) | hours(20) | Engineering | A market's board is rebuilt once it is this old |
| `EVERY` (gm-api `brief.rs`) | (120) | Engineering | The brief is rebuilt this often around the clock (the lists are cheap: cached scans) |
| `LEAD_EVERY` (gm-api `brief.rs`) | (15 * 60) | Engineering | The model rewrites the lead at most this often: about 96 calls a day of the keys' 1,500 |
| `BAD_DAY_SDS` (gm-api `brief.rs`) | 2.0 | Judgement | A day's fall is "going bad" beyond 2 of its usual daily swings |
| `JUMPY` (gm-api `brief.rs`) | 1.3 | Judgement | "Jumpy": today's volatility 1.3 times its usual level, the trim rule's own measure |
| `MAX_LINES` (gm-api `brief.rs`) | 6 | Product | Lines per section, so the brief stays a brief |
| `EVENTS` (gm-api `brief.rs`) | 5 | Market fact | Market-moving stories listed |
| `REJECTED_KEPT` (gm-api `brief.rs`) | 20 | Product | The model's leads that failed a check, newest last, so the reasons can be read (0.34) |
| `RECENT` (gm-api `chart_signals.rs`) | 5 | Market fact | Signals this many sessions old or newer are shown |
| `EVERY` (gm-api `company.rs`) | (120) | Engineering | NSE announcements read every 2 minutes |
| `KEEP` (gm-api `company.rs`) | 50_000 | Engineering | The most announcements kept in memory (newest kept) |
| `SWEEP_PACE` (gm-api `company.rs`) | (4) | Engineering | The sweep reads one company this often, and rereads one after a week |
| `STALE_SECS` (gm-api `company.rs`) | 7 * 24 * 3600 | Engineering | A company's profile is reread after a week |
| `CHECK_EVERY` (gm-api `day_trade.rs`) | (60) | Engineering | The 09:15 auction check runs each minute while it can trade |
| `MAX_FACTS` (gm-api `explain.rs`) | 8_000 | Engineering | Facts larger than this aren't a screen section: refuse rather than spend a large request |
| `MAX_REPLY` (gm-api `explain.rs`) | 900 | Engineering | Longer replies aren't "2 to 4 short sentences" |
| `PER_HOUR` (gm-api `explain.rs`) | 60 | Engineering | At most this many model requests an hour for explanations, so the news reader (which shares the daily quota of 500 a key) is never starved |
| `LAMBDA` (gm-api `learner_live.rs`) | 0.995 | Calibrated | §26-E's forgetting factor, chosen on 2022 and frozen by §27 |
| `WARM_SESSIONS` (gm-api `learner_live.rs`) | 60 | Judgement | Sessions of Upstox minutes the live model is warmed on; 0.995^660 ≈ 4% weight left at the oldest (§27) |
| `STALE_SECS` (gm-api `learner_live.rs`) | 300 | Judgement | §27's guard: a share whose latest minute is over 5 minutes old is skipped at that mark |
| `MIN_COVERAGE` (gm-api `learner_live.rs`) | 0.9 | Judgement | §27's guard: fewer than 90% of the session's minutes so far is a gappy feed, skipped |
| `EVERY` (gm-api `learner_live.rs`) | 60 s | Engineering | The job looks for a due half-hour mark every minute |
| `EVERY` (gm-api `intraday.rs`) | (5 * 60) | Engineering | Signals read every 5 minutes, the bar size |
| `TOP` (gm-api `intraday.rs`) | 30 | Market fact | Shares watched per market: the most traded, so a stop or exit can be filled |
| `EXIT_BEFORE` (gm-api `intraday.rs`) | 15 | Market fact | Out this many minutes before the session ends (NSE squares off intraday trades at 15:15–15:20) |
| `CAPITAL` (gm-api `lean.rs`) | 1_000_000.0 | Product | What the "what to do" numbers are sized for: ₹10 lakh, as on the 5-Star card |
| `SPARK_DAYS` (gm-api `lean.rs`) | 30 | Product | Days in a sparkline: about six weeks of closes |
| `MIN_VALUE` (gm-api `lean_record.rs`) | 1e7 | Judgement | The study's bar for a liquid share: ₹1 crore traded on a typical day |
| `QUICK_MATCHES` (gm-api `lib.rs`) | 12 | Product | How many listings a quick (typing) search returns |
| `ANALYZE_KEEP` (gm-api `lib.rs`) | (60) | Engineering | Full single-instrument analysis for any symbol Yahoo knows: distribution, predictability, volatility (EWMA, GARCH-t), Monte Carlo fan charts, VaR/ES, drawdown, and benchmark exposure when a benchmark |
| `LIVE_WITHIN_SECS` (gm-api `lib.rs`) | 60 | Market fact | A price is "live" when its last trade is at most this old while the market is open: NSE and crypto ticks arrive every 1-3 s (measured 25 Nov 2026), so a minute without one means a delayed feed or a sh |
| `NEWS_WAIT` (gm-api `lib.rs`) | (6) | Engineering | Stories naming the company from every news source, newest first and de-duplicated, with each source's outcome |
| `DESK_HOURS` (gm-api `lib.rs`) | 36.0 | Product | Stories older than this leave the desk |
| `DESK_MAX` (gm-api `lib.rs`) | 150 | Product | Stories on the news desk at once |
| `RECORD_EVERY` (gm-api `lib.rs`) | (30 * 60) | Engineering | The market news desk: every publisher feed and a few topic searches, newest first, each headline read for what it means for gold, the rupee, banks, IT, oil marketers and US shares, and the resulting l |
| `LIVE_EVERY` (gm-api `lib.rs`) | (60) | Engineering | How often the desk sources are read while NSE trades |
| `DESK_EVERY` (gm-api `lib.rs`) | (60) | Engineering | The desk is rebuilt this often around the clock (0.22): feeds are cached for about a minute, so a faster loop finds nothing new |
| `DESK_FRESH` (gm-api `lib.rs`) | (3 * 60) | Engineering | A request fetches the feeds itself only when the last build is older than this (tests, or a stalled loop) |
| `LAG_KEEP` (gm-api `lib.rs`) | 50 | Engineering | Lags kept per source for its median (about the last hour or two of new stories) |
| `LAG_MAX_MINUTES` (gm-api `lib.rs`) | 360.0 | Product | A story first seen more than this after its publisher's time is an old one resurfacing, not a measure of how fast the feed is |
| `FACTOR_TTL` (gm-api `news_move.rs`) | (15 * 60) | Engineering | How long fetched asset prices and the desk reading are reused |
| `CONTEXT_TTL` (gm-api `news_move.rs`) | (60) | Engineering | The headline context is reused for a minute |
| `PUBLISHED_DAYS` (gm-api `penny.rs`) | 90 | Convention | A period's results count 90 days after it ends, once published (CHART-TO-QUANT §15 step 8) |
| `EVERY` (gm-api `penny.rs`) | (12 * 3600) | Engineering | Rebuilt this often |
| `RETRY` (gm-api `penny.rs`) | (15 * 60) | Engineering | A run that couldn't check enough is tried again this soon |
| `PACE` (gm-api `penny.rs`) | ms(500) | Engineering | A pause between statement requests, to be a polite client |
| `STALE_HOURS` (gm-api `penny.rs`) | 24 | Product | A list older than this is out of date: rebuilt at once after a restart, and flagged |
| `SMALL_INR` (gm-api `penny.rs`) | 5.0e10 | Cited | Small: worth under ₹5,000 crore (Yartseva 2025, `bin/potential`) |
| `SMALL_USD` (gm-api `penny.rs`) | 2.0e9 | Cited | Small: worth under $2 billion, the US small-cap line (Yartseva 2025, `bin/potential`) |
| `FCF_YIELD` (gm-api `penny.rs`) | 0.05 | Cited | Yartseva (2025): free-cash-flow yield of 5% or more |
| `MAX_PB` (gm-api `penny.rs`) | 3.0 | Cited | Yartseva (2025): cheap on book value |
| `GROWTH` (gm-api `penny.rs`) | 0.15 | Convention | Sales and profit each up 15% or more on the year before |
| `MAX_DE` (gm-api `penny.rs`) | 0.5 | Convention | Debt at most half of equity |
| `TRADED_WITHIN` (gm-api `plan.rs`) | 5 | Market fact | A pick must have traded in the last this many sessions of the store (the screen's own rule) |
| `NEXT_TRADES` (gm-api `setup.rs`) | 50 | Product | Trades whose chance of a 10% fall of the account is worked out |
| `DEFAULT_TARGET` (gm-api `setup.rs`) | 3.0 | Product | The book's default target: 1:3 |
| `EVERY` (gm-api `structure.rs`) | (5 * 60) | Engineering | The structure is read every 5 minutes |
| `SHOW` (gm-api `suggest.rs`) | 10 | Product | Shares offered under "Buy today", and how many candidates are read to find them |
| `READ` (gm-api `suggest.rs`) | 16 | Engineering | Candidates read to find `SHOW` shares to offer |
| `EVERY` (gm-api `suggest.rs`) | (120) | Engineering | "Buy today" rebuilt every 2 minutes |
| `TTL` (gm-api `today.rs`) | (30 * 60) | Engineering | An analysis is redone after 30 minutes |
| `PARALLEL` (gm-api `today.rs`) | 4 | Engineering | Instruments computed at once: the maths is CPU-bound and Yahoo dislikes bursts |
| `MAX_EXTRA` (gm-api `today.rs`) | 20 | Engineering | Symbols a request may add to the Today list |
| `PATHS` (gm-api `today.rs`) | 1_000 | Engineering | Monte Carlo paths per Today item: enough for a stable 5–95% range, cheap enough for 72 items |
| `STALE_OK` (gm-api `today.rs`) | (24 * 3600) | Engineering | A request is answered from an entry up to this old |
| `PRIORS_TTL` (gm-api `today.rs`) | (12 * 3600) | Engineering | Panel priors are rebuilt this often: the daily bars change once a day |

## The app's look (`apps/desktop/src/tokens.rs`)
Every size and colour on screen is named in one file; a test (`screens_use_no_bare_sizes_or_colours`) fails if a screen writes `px(…)` or a colour directly.

| Number | Value | Kind | Where and basis |
|---|---|---|---|
| Window, page and column widths | 1360 × 900 window; pages fill their panel (long prose stops at 1100 px, `PROSE_MAX`); tables at least 900 px (narrower panels scroll sideways); columns 80–300 px | Design | Fits a 13-inch laptop; readable line length; the widest table's columns side by side |
| Chart sizes | price chart 320 px, mountain 220 px, range bar 300 × 16 px | Design | Room for the candles and the 25 mountain bands |
| `TYPING_PAUSE` (`instrument.rs`) | 600 ms | Design | The goal odds are asked for once typing pauses, not on every key |
| Chart zoom (`chart.rs`) | `ZOOM_STEP` 100 px of wheel ≈ a third; at least 20 sessions shown | Design | One press of + or − equals a firm wheel turn; fewer than 20 candles say nothing |
| Chart colours | theme's green/red (and light shades), muted track, text colour for the zero line, 35% for the middle half | Theme | Read at every render, so the light/dark switch reaches the charts (`switching_the_theme_changes_the_chart_colours`) |
| Futures chart (`futures.rs`) | future gets half the width; past as long as the future, at least 21 sessions; candles up to 130 sessions, a line after; candle body 70% of its slot; 5% room above and below; bands at 14% and 28% opacity, faint futures at 22% | Design | Past and future side by side at any range; candles stay readable; the three highlighted futures stand out |
| `TESTED_DAYS` (`futures.rs`) | 63 sessions | Fact of the app | Ranges are tested on past days up to three months; longer tabs say "not tested" |
| Label text | page or text colour, whichever reads better | Accessibility | At least 3:1 contrast in both themes (WCAG, bold text; `every_label_is_readable_in_both_themes`) |


## Ride the flow, §28 (gm-api `bin/s28.rs`)
| Constant | Value | Kind | Basis |
|---|---|---|---|
| `TARGET` (`bin/s28`) | 10% of the account | Judgement | The owner's target (CHART-TO-QUANT §28) |
| `MEDIAN_SESSIONS` (`bin/s28`) | 20 sessions | Convention | About a month of trading for the normal volume and traded value |
| `NOISE_SESSIONS` (`bin/s28`) | 60 sessions | Convention | About three months of opening dips for the noise stop |
| `CAPACITY_SHARE` (`bin/s28`) | 1% of the median day's value | Judgement | A position small against the day's trading, so impact stays small |
| `THIN_COST` (`bin/s28`) | 0.3% a round trip | Judgement | A thin share's wider spread; a sensitivity only, not a variant |
| `CAPPED_COST` (`bin/s28`) | 0.065% a round trip | Derived | `EQUITY_INTRADAY` with brokerage at its ₹20 cap (orders ≥ ₹67,000); a sensitivity only |
| `ATR_STOP`, `ATR_SESSIONS` (`bin/s28`) | 10% of the ATR, 14 sessions | Cited | Zarattini, Barbon & Aziz (2024), SSRN 4729284 |
| `ATR_STOP`, `ATR_SESSIONS` (`flow.rs`) | 10% of the ATR, 14 sessions | Cited | Zarattini, Barbon & Aziz (2024), SSRN 4729284; the live forward record's rule (§28) |
| `TARGET` (`flow.rs`) | 10% of the account | Judgement | The owner's target (§28) |
| `RANGE`, `VOLUME_FROM` (`flow.rs`) | 09:15–09:19, volume from 09:16 | Cited / Measured | The 5-minute opening range (the paper); Yahoo reports the 09:15 minute with no volume, so live and history count from 09:16 |
| `EVERY` (`flow_live.rs`) | 1 second | Measured | The stream sends about 1 trade a second for an NSE share (measured 25 Nov 2026) |
| `QUIET_SECS` (`flow_live.rs`) | 120 seconds | Judgement | With no streamed trade for 2 minutes, Yahoo's minutes move the trades (some NSE shares never stream, seen 23 Dec 2026) |
| `FEED_SILENT` (`flow_live.rs`) | 60 seconds | Judgement | Upstox's feed sends a frame every few seconds in NSE hours (measured 23 Dec 2026: 2,434 trades for 100 shares in about 4 minutes); a minute without one means the socket is dead, so it reconnects |
| `SCAN_AT_ONCE` (`flow_live.rs`) | 4 | Measured | The 09:20 scan's fetches in flight: 100 shares one at a time took 50 s on 23 Dec 2026, four at a time 5.9 s (Upstox and Yahoo together), short enough that few breaks come before the board is set |
| `SCAN_FROM_SEC` (`flow_live.rs`) | 30 | Judgement | The scan starts at 09:20:30: Yahoo's intraday answers are cached 30 s (`yahoo.rs`), so the fallback's 09:19 bar is a settled one |
