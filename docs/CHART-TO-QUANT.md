# From chart to quant

This page is for traders who read charts. It takes each idea from the partner's book,
*The Power of One Setup* (R. Magajikondi), and from the partner's call. For each idea it gives
what the idea is as a number, the maths behind it, who worked that maths out, the research, and
what happened when we tested it on every NSE listing from 2016 to 2026.

Every idea has the same six headings:
1. **Original idea**: the book's or the call's own words, with the page where we have it.
2. **What we did**: the code, the test, and the PR.
3. **The maths**: the formula, and the model of prices behind it.
4. **Who it comes from**: the mathematicians and economists.
5. **References**: numbered `[R#]` in [REFERENCES.md](REFERENCES.md). "DOI checked" means doi.org
   and Crossref confirm the paper and its title (3 Dec 2026). Nobody here has read the full text
   yet unless the entry says so.
6. **Result on NSE, in plain words**: the study's numbers ([METHODOLOGY](METHODOLOGY.md), "The
   partner's 5-Star Setup"), and how sure we are.

The rule (AGENTS.md): a trading idea from a person or a book gets an entry here, with all six
headings, before it can drive a call in the app.

**The one-line summary for the partner.** On NSE since 2016, the 5-Star Setup won more often than
a coin would allow at 1:3 when the market was above its 10-day average. Random stocks bought on the same
days, with the same stop, did less well, but not by more than chance. Most of the gain is the
market's mood, not the pattern. So the app shows the checklist and the numbers, and makes no call.

---

## The model of prices we use throughout

A stock's log price is modelled as Brownian motion with drift: over a short time *dt* it moves
by *μ dt + σ dW*.
- *μ* is the drift, the edge: how much it tends to rise a day.
- *σ* is the volatility: how much it shakes.
- *W* is a Wiener process: pure noise, which no one can predict.

Itô's calculus is the arithmetic of such paths. One fact from it matters to every trader: an
average daily gain of *m* grows money only at about *m − σ²/2*, because losses hurt more than
equal gains help. A fall of 10% needs a rise of 11% to get back.

A chart pattern is a claim that, after the pattern, *μ* is above zero, or that the stop and
target are hit in a better order than noise would give. Each entry below asks that question
with numbers.

---

## 1. Trend: above the 50- and 200-day averages

1. **Original idea.** Buy only stocks in an uptrend, above their 50- and 200-day exponential
   moving averages (EMAs). This is the book's 5-Star checklist.
2. **What we did.** `gm_domain::indicators::ema_series` and `analysis::setup::check`
   (`above_trend`), PR #235. It is the first item on the app's Setup card.
3. **The maths.** An EMA with window *n* weights each past close by *(1 − α)^k*, with
   *α = 2/(n+1)*. "Price above its EMA" is a time-series momentum signal: it bets that recent
   drift continues.
4. **Who.** Moving-average rules were tested by Brock, Lakonishok & LeBaron. Time-series
   momentum as a factor comes from Moskowitz, Ooi & Pedersen.
5. **References.** [R41] Brock, Lakonishok & LeBaron 1992 (DOI checked); [R4] Moskowitz, Ooi &
   Pedersen 2012; [R5] Huang et al. 2020 (who find the effect weaker than claimed); [R34]
   Jegadeesh & Titman 1993 on cross-sectional momentum, the book's "relative strength" (DOI
   checked).
6. **Result on NSE.** This is one item of the checklist, so it is tested inside the whole setup
   (entry 10). Separately, the app's momentum lean (12-month winners on NSE) earned about
   +0.67% a month, about 63% likely to be real: a lean, not a proven edge.

## 2. The base: 4 to 8 months, shallow, under one high

1. **Original idea.** A stock builds a base of 4–8 months under a resistance (its high). The
   base is shallow, and the stock is bought as it breaks above that high.
2. **What we did.** `setup::check`: `base_days` (80–170 sessions since the high), `depth` (the
   deepest fall from the high, at most 25%), and `from_resistance` (how far the close is from the
   high). Constants are in [CONSTANTS.md](CONSTANTS.md). PR #235.
3. **The maths.** The running maximum *M_t = max(P_s, s ≤ t)* and the drawdown *1 − P_t / M_t*.
   A base is a stretch where the drawdown stays under 25% for 80–170 sessions. For a driftless
   random walk the time between new highs is heavy-tailed, so long bases happen by chance; the
   question is whether a breakout *after* one has *μ > 0*.
4. **Who.** George & Hwang showed that stocks near their 52-week high tend to keep rising; that
   is the academic version of "buy near resistance".
5. **References.** [R35] George & Hwang 2004 (DOI checked).
6. **Result on NSE.** 2,918 first breakouts on liquid listings; 141 passed the whole checklist,
   about 13 a year. Shallower bases did no better (15% deep: 15 trades, +0.01R; 25%: −0.19R;
   35%: −0.04R, with the book's exit and no filter).

## 3. A tight right side: smaller candles before the breakout

1. **Original idea.** On the right side of the base the candles get smaller: the stock goes
   quiet before it breaks out.
2. **What we did.** `tightness`: the average daily range of the last 10 sessions divided by the
   base's own. Our first threshold (0.6) let only 10 of 2,888 breakouts through, so it was set to
   1.0 (a right side no wider than the base). That keeps the tightest third and was chosen by how
   often it occurs, not by returns. PR #235.
3. **The maths.** Volatility clusters: quiet days follow quiet days. GARCH models this as
   *σ²_t = ω + α ε²_{t−1} + β σ²_{t−1}*. A tight right side says *σ* is low now. That predicts
   the *size* of the next moves, not their *direction*.
4. **Who.** Engle (ARCH) and Bollerslev (GARCH).
5. **References.** [R40] Engle 1982 (DOI checked); [R16] Bollerslev 1986.
6. **Result on NSE.** Tighter was worse: the tightest tenth gave 34 trades at −0.28R, and with no
   tightness rule at all, 419 trades gave −0.03R (book exit, no filter). Quiet before a breakout
   didn't predict a better breakout.

## 4. The mother candle and its inside bar, or a second touch

1. **Original idea.** A big green "mother" candle followed by a smaller candle inside its range,
   or the high touched twice: signs that buyers are absorbing supply at resistance.
2. **What we did.** `mother_low` (a green body at least 1.5 times the 50-day average body, with
   the next bar inside it) or `touches` (at least 2 touches within 1% of the high, 10 sessions
   apart). The stop goes under the right side's low. PR #235.
3. **The maths.** These are shapes in the path. Lo, Mamaysky & Wang smoothed prices with a kernel
   regression and tested whether shapes like head-and-shoulders change the distribution of later
   returns. A 2023 study fed chart images to a convolutional neural network.
4. **Who.** Lo, Mamaysky & Wang (2000); Jiang, Kelly & Xiu (2023).
5. **References.** [R31] Lo, Mamaysky & Wang 2000 (DOI checked); [R43] Jiang, Kelly & Xiu 2023
   (DOI checked).
6. **Result on NSE.** Not tested on its own; it is part of the checklist (entry 10).

## 5. Quiet selling: less volume on down days

1. **Original idea.** In a good base, volume dries up on down days and rises on up days.
2. **What we did.** `volume_ratio`: total volume on up days divided by total volume on down days,
   over the base. It must be above 1. PR #235.
3. **The maths.** A ratio of two sums, a crude measure of order-flow imbalance.
4. **Who.** Volume as information goes back to the market-microstructure literature. We have not
   yet picked a primary source for this exact ratio.
5. **References.** None yet; to find.
6. **Result on NSE.** Part of the checklist (entry 10).

## 6. The market filter: NIFTY and the Smallcap 100 above their 10-day EMA

1. **Original idea.** Trade breakouts only when NIFTY and the Smallcap 100 are above their 10-day
   EMA. Below it, be careful: volatility rises and breakouts fail (book, p. 60).
2. **What we did.** The study reads both indices from NSE's daily index file. The app's Setup card
   reads the home index (`/api/v1/setup`, `market`). PR #235.
3. **The maths.** Two separate claims:
   - Below the EMA, volatility is higher. That is volatility clustering again (entry 3).
   - Below the EMA, returns are lower. That would be a drift claim.
4. **Who.** Moreira & Muir showed that cutting exposure when volatility is high improves
   risk-adjusted returns, because returns don't rise enough to pay for the extra risk.
5. **References.** [R33] Moreira & Muir 2017 (DOI checked).
6. **Result on NSE.**
   - Over 5 years of NIFTY, days below the 10 EMA were 35% more volatile, but the following 1, 5,
     10 and 21 days did not return less. The book is right about volatility, not about direction.
   - Breakouts failed 59% of the time with NIFTY below its 10 EMA against 46% above it: the book's
     direction, but z = 1.2 on 27 trades, so not proven.
   - Random stocks also did better on the filtered days. The filter is about the market, not the
     setup.
   - So the filter is useful as a **size** rule: risk less when the market is below its average,
     as the book's 0.25% rule does (entry 8).

## 7. Risk to reward: 1:2, 1:3

1. **Original idea.** Take trades with a reward at least 3 times the risk (book; the call asked
   what the minimum should be).
2. **What we did.** `setup::no_edge_win`, `setup::breakeven_win` and `sizing::target_first`. The
   Setup card prints the no-edge odds next to the setup's record. PR #235.
3. **The maths.** Stop at 1 risk unit below, target at *R* units above.
   - **No edge** (*μ = 0*): the price is a martingale, and Doob's optional stopping theorem gives
     *P(target first) = 1/(1+R)*. That is 33% at 1:2 and 25% at 1:3. This is the gambler's-ruin
     result.
   - **With drift:** the scale function *s(x) = e^{−2μx/σ²}* makes *s(X_t)* a martingale (Itô's
     lemma). Optional stopping then gives, for a stop *a* below and a target *b* above,
     *P = (1 − e^{2μa/σ²}) / (e^{−2μb/σ²} − e^{2μa/σ²})*.
   - **After costs** *c* (as a share of the risk), break-even needs a win rate of
     *(1 + c)/(1 + R)*.
   - So 1:3 does not create an edge. It only changes how often you win. An edge means winning more
     often than 1/(1+R).
4. **Who.** Bachelier (Brownian motion in markets, 1900); Feller (random walks and ruin); Doob
   (optional stopping); Itô (the calculus).
5. **References.** [R44] Bachelier 1900 (DOI checked); [R38] Feller 1968; [R39] Karatzas & Shreve
   (the textbook proof; DOI checked).
6. **Result on NSE.** Under the book's filter, 1:3 won 36% of 105 trades against the no-edge 25%
   and made +0.34 times the risk a trade after costs. Random entries made +0.20. Every target from
   1:1.5 to 1:8 cleared its break-even rate under the filter; none beat random entries.

## 8. Risk per trade: 0.25% to 1%, less after losses

1. **Original idea.** Risk 0.6% of the account a trade; 0.3% after losing trades in a row; 0.25%
   when the market is below its 10-day EMA (book, p. 61). The call mentioned 2–4%.
2. **What we did.** `sizing::position` (whole shares, costs included, capped at the capital),
   `sizing::book_risk`, `sizing::kelly` and `sizing::chance_of_fall`. The card shows the size,
   the loss at the stop, and the chance the account is down 10% at some point in the next 50
   trades. PR #235.
3. **The maths.**
   - Shares = (capital × risk) / (entry − stop + costs).
   - Kelly's growth-best fraction for win rate *p* and payoff *R*: *f\* = p − (1 − p)/R*. Betting
     more than *f\** lowers long-run growth; betting twice *f\** gives zero growth.
   - The chance of a 10% fall is a seeded Monte Carlo of 10,000 streaks of 50 trades.
4. **Who.** Kelly (1956), and Thorp, who applied it to blackjack and markets.
5. **References.** [R36] Kelly 1956 (DOI checked); [R37] Thorp 2006 (DOI checked).
6. **Result on NSE.** On the filtered 1:3 record (36% won), Kelly's ceiling is about 15% a trade.
   That record is 105 trades whose edge came from the market, not the setup, so treat it as a
   ceiling, not a target. The book's 0.6% is far below it; the call's 2–4% is still below it, but
   the chance of a 10% fall over 50 trades rises sharply.

## 9. Exits: half at 3R, breakeven at +3–4%, trail the rest; or +10% in 2 days

1. **Original idea.** Sell half at 1:3, move the stop to breakeven after +3–4%, and sell the rest
   on a close under the 10-day EMA (book, pp. 63–66). The call: take +10% if it comes within 1–2
   days, otherwise trail the 10-day average.
2. **What we did.** `setup::simulate` with `Exit::Book`, `Exit::Quick` and `Exit::Fixed(R)`. Fills
   are honest: a gap fills at the open, and a day touching both stop and target counts as the
   stop. PR #235.
3. **The maths.** An exit rule is a stopping time: a rule that decides to stop using only the past.
   Under no edge, optional stopping says no stopping time can turn a zero-drift price into an
   expected profit, so exits can change the *shape* of the results (many small wins, or few large
   ones) but not their average.
4. **Who.** Doob (stopping times and martingales).
5. **References.** [R39] Karatzas & Shreve.
6. **Result on NSE.** The book's exit and the call's were the two worst of the nine tested. The
   book's made −0.19R a trade with no filter and −0.14R under the filter; the call's, −0.25R and
   −0.18R. A close under the 10-day EMA comes soon after a breakout and
   cuts winners before 3R. Fixed targets did better under every filter.

## 10. The whole setup, and how many things were tried

1. **Original idea.** The 5-Star Setup: entries 1 to 6 together, with the exits of entry 9.
2. **What we did.** `cargo run --release -p gm-api --bin five_star`, the same code as the app's
   check. It ran on 2,953 NSE days and 2,819 listings, including delisted ones. Each trade was
   compared with 20 random stocks bought the same day with the same stop and exit. PR #235,
   issue #229.
3. **The maths.**
   - Trying 27 variants and reporting the best is a multiple-testing problem: the best of 27
     coin-flips looks skilled.
   - The deflated Sharpe ratio asks how likely the best Sharpe ratio is to be real, given how
     many were tried, and the skew and fat tails of the results.
4. **Who.** Bailey & López de Prado; Harvey, Liu & Zhu on the "factor zoo".
5. **References.** [R32] Bailey & López de Prado 2014 (DOI checked); [R42] Harvey, Liu & Zhu
   2016 (DOI checked); [R6] Jensen, Kelly & Pedersen 2023.
6. **Result on NSE.** The best of the 27 had a deflated Sharpe of 16%, against the 95% a finding
   needs. No combination beat random entries by more than its noise: the widest gap, NIFTY's
   filter at 1:3, was +0.23R ± 0.37. **No proven edge, so no Buy
   call** (principle 1). The app shows the checklist on any share (the Setup card) and lists
   today's matches (Explore, "5-Star watch"), with the record beside them.

## 11. "Buy it when it's going up": the lean

1. **Original idea.** The owner's: "if the stock is going up, buy it now", and say when not to
   buy. Every instrument gets a clear Buy now, Wait or Avoid (owner decision, 4 Dec 2026).
2. **What we did.** `gm_domain::analysis::lean` (#275).
   - **Buy now:** above its 200-day average and up over the past year (skipping the last
     month), with calm swings and no big fall this month.
   - **Avoid:** below its average and down over the year, or below its average after a big fall.
   - **Wait:** anything else. Strong bad news turns a Buy now into Wait.
   - **The record:** every lean shows how the next month went on the instrument's past days with
     the same votes as today, against any day.
3. **The maths.**
   - **Trend:** P_t > (1/200) Σ P_{t−k}. **Momentum:** P_{t−21}/P_{t−252} − 1 > 0.
   - **Swings:** EWMA σ (λ = 0.94) × 0.95 > the last three years' σ, as Trim uses.
   - **Big fall:** a day at or below the trailing 1% quantile in the last 21 days, as
     `aftershock` uses.
   - **Record:** the share of matching days with P_{t+21}/P_t − 1 > 0.25%. Its Wilson range uses
     separate months (days ÷ 21), because a month's days overlap.
4. **Who.** Jegadeesh & Titman (cross-sectional momentum); Moskowitz, Ooi & Pedersen (time-series
   momentum, "trend following"); Brock, Lakonishok & LeBaron (moving-average rules); Lillo &
   Mantegna, and Petersen et al. (aftershocks).
5. **References.** [R34] Jegadeesh & Titman 1993; [R4] Moskowitz, Ooi & Pedersen 2012 (DOI
   checked, 10.1016/j.jfineco.2011.11.003); [R41] Brock et al. 1992; [R68] Lillo & Mantegna 2003;
   [R69] Petersen et al. 2010.
6. **Result on NSE** (`bin/physics`; 1,185 liquid shares, every day since 2016, 2.5 million
   days).
   - **Months after a Buy-now day** rose more than costs 53% of the time, with an average
     +2.3% after costs.
   - **Months after any day:** 51%, +1.6%. **After an Avoid day:** 50%, +1.1%.
   - **Stable across periods:** the order is the same before 2021 (54%, 51%, 50%) and from 2021
     (53%, 51%, 49%).
   - **Caveats:** the shares are today's liquid survivors, which flatters every number. Days
     overlap, and the per-instrument walk-forward tests (`signals.rs`) still find no rule that
     beats costs reliably on one share.
   - **Verdict:** a small, steady lean, not a proven edge. It is shown outlined, with its record,
     never as a call.
   - **The trade (5 Dec 2026).** The owner asked for the odds, the win-to-loss ratio, the risk,
     the best case and the amount on every share. Each instrument now replays buying on its past
     days like today, held a month and with a stop. A stop (the 200-day average or 4%) lowered
     the Buy-now average from +2.3% to +1.5% a month and the share in profit from 53% to 39%,
     because it sells dips that recover, but it cuts the worst losses; both are shown. A target
     at three times the risk cut the average to +0.3% and was dropped. Choosing Buy now from the
     share's own record made the lean worse, and was dropped.

## 12. "The news should change it": news and commodity moves change the action

1. **Original idea.** The owner's, 5 Dec 2026: the RBI raised the repo rate by 0.5 points on
   4 Dec and nothing in the app moved. If copper moves, a copper company's action should move.
   Decided "both ways": good news can make it Buy now, bad news Wait or Avoid.
2. **What we did.** `gm_domain::analysis::exposure` and `gm-api/src/news_move.rs`.
   - Each share's **ties**: its daily return beyond its market, regressed on each news asset
     (banks, IT, oil marketers, metal makers, property, carmakers, gold, silver, copper, crude,
     the rupee, US shares). A tie counts at |t| ≥ 2. Assets that trade while India is closed
     (copper, crude, the rupee, Wall Street) are tied to the next Indian session.
   - Three parts: the company's own headlines; the desk's lean on each asset through the share's
     ties; and what the next-day assets did since its last close, when β × the move reaches a
     typical day. Parts that agree change the lean; parts that disagree change nothing.
3. **The maths.** r_share = a + β_m·r_market + β·r_asset + e (OLS, 500 days). Desk part:
   each leaning asset with |β| ≥ 0.5 gives lean × sign(β), and all must agree (summing small betas moved 471 shares on 5 Dec 2026, so it was dropped). Moves part: Σ β × (asset's log
   move since the share's last close) ≥ the share's daily σ over the last year.
4. **Who.** Factor exposure of shares to a commodity: Tufano (gold miners move about 2% per 1%
   in gold). US moves lead other markets the next day: Eun & Shim. Market-model abnormal
   returns: MacKinlay.
5. **References.** [R72] Tufano 1998 (DOI checked, 10.1111/0022-1082.00042); [R73] Eun & Shim
   1989 (source record checked); MacKinlay 1997.
6. **Result on NSE.** Not yet known. On three years of headlines, prices moved on the day the
   news came out and not after (METHODOLOGY, calibration), so a news-driven lean is a quick
   reaction with no track record. Every change is recorded and scored after 1 and 5 sessions
   against costs in `/calibration` → `news_flips`; the label stays until that record exists.

7. **Changed on 8 Dec 2026 (0.26).**
   - News now only holds a share back (Wait); it no longer makes Buy now. News-driven Buy nows
     had no record, and published news predicted nothing after its day.
   - Ties count only when the share moves with the asset. The "IT −1.2× banks" tie was a sector
     rotation.
   - Overnight moves count only before 09:15.

## 13. "Let me day trade": buy at the open, sell by the close

1. **Original idea.** The owner's, 6 Dec 2026: Plan should offer intraday, 1-day and
   multi-day trading, not only holding for weeks.
2. **What we did.** `planner::intraday` and `plan_intraday`, used by `/api/v1/plan?intraday=true`
   and the Plan screen's "Intraday" tab.
   - Each choice is bought at the open and sold at the close, on every past session that NSE's
     full daily file covers for all its holdings (up to 500 days; about 520 exist).
   - A stop sells at `1 − stop` of the open when the day's low reached it. The stop is the widest
     that keeps the worst 5% within the user's limit, as for longer plans.
   - Intraday costs are `EQUITY_INTRADAY`, 0.126% a round trip, with no DP charge.
   - ETFs are left out: their official open is the pre-open auction price, biased high
     (NIFTYBEES −0.41% a day open to close, 2016–26).
3. **The maths.** The result on day d is Σ units × price × g − costs, where g = close/open, or
   1 − stop when low ≤ open × (1 − stop). Each past day is one outcome: no bootstrap and no drift
   added, so this is what open-to-close actually did. The pick rule is the same as every plan's.
4. **Who.** Day trading's record among individuals: Barber, Lee, Liu & Odean, Taiwan's day
   traders (most lose after costs). SEBI's own study of intraday traders in India (FY23) found
   about 70% lost money.
5. **References.** Neither is in `REFERENCES.md` yet: they are named here only, until their DOI
   or source is checked. `SHORT_TERM_EVIDENCE` (the app's own NIFTY 50 study) is quoted beside
   every intraday plan.
6. **Result on NSE.** Across the NIFTY 50 over 10 years, buying at the open and selling at the
   close lost 0.17% a trade after costs (`SHORT_TERM_EVIDENCE`). The Plan shows each choice's own
   record over its last sessions, after the 0.126% costs. Its "chance it made money" is a count
   of past days, not a forecast, and no intraday rule has passed a test, so there is no call.

## 14. "Tell me what to day-trade today": the opening gap

1. **Original idea.** The owner's, 7 Dec 2026: "Intraday trading is not at all there. How do
   you actually suggest?"
2. **What we did.** We tested 13 rules known at 09:15 on ten years of NSE files (`bin/day_trade`).
   The two that passed at the official open were checked on Yahoo's 5-minute and hourly bars.
   The one that survived is offered each session: buy a share that opened 2% or more lower at
   09:20, stop 1% under, sell by 15:20 (`analysis/day_trade.rs`).
3. **The maths.** For each pick the result is exit / entry − 1 − 0.126%, where the exit is the
   stop if a later minute's low reaches it, else the 15:19 close. The study clusters by day: t is
   the mean of daily average results over its standard error.
4. **Who.**
   - Stocks that open lower recover by the close: Lou, Polk & Skouras (2019) on the split of
     returns between night and day.
   - The app's own 28 Nov study found the same pattern on the NIFTY 50 (t −15.6 for the gap),
     faded since 2022.
5. **References.** Lou, Polk & Skouras 2019 is quoted in METHODOLOGY; it goes into
   REFERENCES.md once its DOI is checked.
6. **Result on NSE.** At a price you could get (09:20, 1% stop; `day_trade.json` as of
   7 Dec 2026): +0.14% a trade over 273 trades on 55 sessions, 33% made money, t 0.26 over days.
   An earlier run quoted +0.17%, t 0.9 (corrected 24 Dec, 0.44). Not a proven edge: labelled so,
   and every pick is scored after the close.

## 15. "Find penny shares that go up 10 or 20 times"

1. **Original idea.** The owner's, 8 Dec 2026: cheap shares that can explode 10 or 20 times,
   found from what came before past multibaggers, recommended in a way people understand.
2. **What we did.** We followed every tradeable NSE listing from every month since 2016 for 3
   years (`bin/multibagger`), measured nine features known at the start, and fixed rules on
   2016–19 to judge on 2020–23 (`analysis/penny.rs` until 0.28; the safer limits now live in `analysis/potential.rs`).
3. **The maths.**
   - Each outcome is the chained price multiple (close over previous close) at the peak and at 3
     years.
   - Quintile 10× rates are measured per feature.
   - A rank-sum score is fixed in sample.
   - Baskets of 20 are drawn at random within each month, 200 times.
4. **Who.**
   - Lottery-like stocks underperform on average: Bali, Cakici & Whitelaw (2011) on maximum
     daily returns.
   - Small caps recover after crashes: the small-cap premium is cyclical.
   - Both are named here only, until their sources are checked.
5. **References.** None added to REFERENCES.md yet, for the reason above.
6. **Result on NSE.**
   - Picking the next 10× failed out of sample.
   - The safer list cut wipe-outs from 22.3% to 12.8% in 2020–23 without lowering the median.
   - Buying after a 30% small-cap fall did best in both halves of the decade, but on few cycles,
     so it is a lean.
7. **0.28: business numbers instead of price ("Possible multibaggers", `bin/potential`).** The
   owner asked again for real multibagger potential, in every market. A low price says nothing
   about potential, so the penny view was removed. In its place, a rule from Yartseva (2025)
   [R75] (464 US ten-baggers, 2009–24: small, cheap, profitable, high free-cash-flow yield) was
   fixed before testing:
   - **The rule:** worth under ₹5,000 crore or $2 billion; profitable; free-cash-flow yield 5% or
     more; price-to-book 3 or less; sales and profit each up 15% or more; debt at most half of
     equity. Not banks, lenders or investment companies.
   - **The test:** Yahoo's statements reach back about four years, so the only honest start is
     1 July 2024, followed to 10 Dec 2026, on NSE shares and the S&P SmallCap 600.
   - **Result:** too few to judge. Only 2 NSE companies passed in July 2024 (1.46× and 0.94×,
     against a median 1.10× for 384 small companies) and 1 in the US (0.56×, against 1.25×). The
     first run, with banks in, picked 3 and 4 (medians 0.97× and 1.25×), no better.
   - **On screen:** Experimental lists the companies passing the rule today, labelled "not
     proven", with this record. It grows into a test as NSE's own results filings add years.
8. **0.29: penny shares whose business is turning up, on NSE and in the US.** The owner asked
   again (11 Dec 2026) for penny shares that could go 10× or 20×, in both primary markets. The
   0.28 rule never looked at them: its ₹1 crore cut dropped most penny shares, and it needed a
   profit in the earlier year, so a turnaround could never pass. The rule below was **written
   here before the test was run** (11 Dec 2026, 13:30 IST):
   - **Penny:**
     - NSE: under ₹50, traded ₹10 lakh or more on a typical day (median of 20 sessions, as in
       step 1).
     - US (NYSE and NASDAQ): under $5, the SEC's general penny-stock price line (Exchange Act
       Rule 3a51-1; exchange-listed shares are exempt from the legal definition, so here it is
       only the price line), with $100,000 or more traded on a typical day.
     - Company statements needed (funds drop out); banks, lenders and investment companies out
       (no current assets).
   - **The business turning up:** the last 4 quarters' sales 20% or more above the 4 before
     (the last two years' sales when quarters are missing), and the last 4 quarters profitable
     in total. A loss before is allowed (a turnaround).
   - **Not a trap:** equity positive, debt at most equity, operating cash flow positive in the
     latest year.
   - **Step 1's safer filter:** price at least ₹5.20 (NSE) or $1 (US, the exchanges' minimum
     bid), swings under 62% a year, not 76% or more under its 2-year high.
   - **The test:** every penny share with statements at 1 Jul 2024 and at 1 Jan 2025 (results
     counted 90 days after their period ends), followed to today, against every penny share
     with statements at the same start. Measured: touched 2×, 5× and 10×; the multiple today;
     lost half or more.
     - NSE prices come from NSE's own files, so shares that crashed or stopped trading stay
       in.
     - US prices come from Yahoo, which drops delisted shares, so US losses are understated.
   - **Result (11 Dec 2026): not proven, and on NSE the rule did worse than penny shares in
     general.**
     - **NSE:** from Jul 2024, 6 passed, median 0.56× and half lost half or more, against 146
       penny shares at 0.61× (34% lost half). From Jan 2025, 6 passed, 0.49× and 67% lost half,
       against 161 at 0.58×. No NSE penny share with statements reached 5×. The typical one lost
       about 40%.
     - **NYSE:** 1 and 2 passed (1.46×; median 1.19×), against 131 and 156 at 1.05× and 0.89×.
     - **NASDAQ:** 5 and 4 passed (median 1.13× and 1.35×, one reaching 5.2× and another
       3.4×), against 350 and 451 at 0.94× and 0.70× (9% and 3% touched 10×).
     - The US picks did a little better, but 1–5 shares is luck-sized, and Yahoo's US data
       leaves out those that were delisted.
     - **On screen:** the list stays in Experimental with these numbers. Today 12 pass on NSE,
       3 on NYSE and 7 on NASDAQ.

---

## 16. "All the common chart tools, compared with the maths"

1. **Original idea.** The owner's, 8 Dec 2026: every common chart tool should be on the chart
   and comparable with the maths, to see which one is accurate.
2. **What we did.**
   - We took 29 signals people read off a chart (`indicators::chart_signals`):
     - the close crossing the 5, 10, 20, 50 and 200-day averages;
     - the 5/20 and 20/50 crosses, and the golden and death crosses (50/200);
     - RSI 30 and 70;
     - MACD crosses;
     - closes outside the Bollinger bands;
     - a new 52-week high;
     - 20-day breakouts (resistance and support);
     - consolidation breakouts;
     - volume surges.
   - Each signal was scored on every liquid NSE share, 2015–2026 (`bin/chart_vs_maths`). The
     maths (the 10% of shares that rose most over the year to a month ago) was scored the same
     way.
3. **The maths.**
   - **Edge:** the return after the signal minus the average liquid share's return over the same
     days, for holds of 1, 5 and 21 sessions, averaged by month.
   - **A pass needs all three:**
     - a t from monthly means of at least 3.45 (Bonferroni over 90 tests);
     - the same sign in both halves (to 2020, from 2021);
     - an edge above the 0.25% round-trip cost.
   - **"Works the other way"** is the same test with the sign flipped.
4. **Who.**
   - Wilder (1978) for RSI.
   - Appel for MACD.
   - Bollinger for the bands.
   - Donchian for the 20-day breakout.
   - The averages and crosses are folklore.
   - Brock, Lakonishok & LeBaron (1992) tested moving-average rules on the Dow.

   All are named here only, until their sources are checked.
5. **References.** None added to REFERENCES.md yet, for the reason above.
6. **Result on NSE (2015-01-01 to 2026-12-07; rerun in 0.27 after unadjusted splits and bonuses
   stopped counting as moves).**
   - **Held up, all as warnings (read as sell):**
     - a close below the 200-day average: −0.40% a month, t −3.8;
     - a break below the 20-day low: −0.42% a month, t −3.9;
     - a down day on 3 times the usual volume: −0.30% a week, t −5.6.
   - **Worked the other way:**
     - an up day on 3 times the volume: −0.32% a week, t −7.1;
     - a close back above the 200-day average: −0.60% a month, t −5.6;
     - RSI falling below 30: −0.88% a month, t −3.8.

     Read as buys, all three were followed by below-average returns.
   - **No edge:** every other buy signal. The best was a new 52-week high, at +0.41% a month.
   - **The maths:** +0.71% a month (t 3.6), positive in both halves. It passes the bar and beat
     every chart buy signal.
   - **Before the fix** (0.26), the maths read +0.48% (t 2.4) and only the volume warning held
     up. The fake 50–90% "crashes" on split days had hidden momentum's edge.
   - **In the app:** Instrument → "Charts vs maths" shows each share's signals of the last week
     with these records.

---

## 17. "Buy the index fund instead? Do the real numbers"

1. **Original idea.** The owner's, 8 Dec 2026: is "buy the index fund instead" honest, or should
   a share be held for 3 years to make money? "Do the real numbers."
2. **What we did.** We bought ₹1 lakh of every liquid NSE share at every month's start from 2016
   and held it 1 and 3 years (`bin/long_hold`). Each was compared with the NIFTY 50 index fund
   (NIFTYBEES) bought the same day. Four rules were fixed in advance: any share, the top 10% by
   12-1 momentum, the lean's Buy now, and the lowest 30% of swings.
3. **The maths.**
   - Prices are chained from NSE's previous close, with corporate actions removed
     (`quality::real_move`).
   - Delisted shares end at their last trade; 0.25% costs a round trip (buying and selling together, `ROUND_TRIP_COST`; the text said "on each side" until 21 Dec 2026, but the code charged it once, which is right).
   - The gap is the rule's average share minus the fund, as a yearly rate, averaged by start
     year.
   - t over those years (3-year holds overlap, so a year is the unit), plus both halves.
4. **Who.** That a single share's past growth doesn't predict its future growth beyond its
   market's is the long-standing finding behind index funds. It is named here only, until its
   sources are checked.
5. **References.** None added to REFERENCES.md yet, for the reason above.
6. **Result on NSE (starts 2016–2023).**

   | ₹1 lakh held 3 years | Typical result |
   |---|---|
   | One share | ₹1.30 lakh |
   | The index fund | ₹1.46 lakh |

   - **A share beat the fund** 43% of the time and lost money 35% of the time.
   - **No rule passed.** The lean's Buy now and the momentum leaders did no better over 3 years,
     though both work over a month.
   - **Over a year:** a typical share ₹1.05 lakh, against ₹1.10 lakh for the fund.
   - **In the app:** Instrument → "A few days, a month or 3 years?" shows these numbers for the
     amount entered.

---

## 18. "Research each company: what it does, EBITDA, how it compares, demand"

1. **Original idea.** The owner's, 8 Dec 2026: research each company. What it does, its market,
   its EBITDA, how much it makes compared with its market, its potential, whether there is
   demand. Basic common sense, as a fifth angle.
2. **What we did.**
   - Yahoo's latest business numbers for every screened NSE company, kept in a book on the data
     volume (`company.rs`).
   - Each company is read against its industry's medians (`analysis/business.rs`).
   - Its own description is worded by Gemini, numbers checked.
3. **The maths.** The industry median of EBITDA margin, sales growth, return on equity and
   EV/EBITDA, from at least 5 other companies. Gaps of 5 points (margins, returns) and 10 points
   (growth), and 2× or 0.7× (valuation), are named as reasons.
4. **Who.** Comparing a company with its peers on margins, returns and multiples is standard
   equity analysis. It is named here only, until a source is checked.
5. **References.** None added to REFERENCES.md yet.
6. **Result on NSE.**
   - Not tested yet: Yahoo keeps only about 4 years of statements, and the book starts now.
   - These are reasons on the untested rung: they can hold a share back, never make it Buy now.
   - **Next:** once the book holds a year of readings, test whether "margin above the industry
     and growing faster" beat the average share.

---

## 19. "Forex and metals need their own logic"

1. **Original idea.** The owner's, 8 Dec 2026: the analysis must work for every market, and
   forex and metals can't be treated like shares.
2. **What we did.** We tested the one rule known to work across such markets, the trend
   (time-series momentum), in two forms fixed in advance. The data was Yahoo's last 10 years of
   daily bars for 10 currency pairs, 5 metals, 3 energy futures and 2 coins
   (`bin/trend_study`).
3. **The maths.**
   - Each month end, next month's move when the last 12 months rose against when they fell; and
     the same for the price above or below its 200-day average.
   - Pooled across each class and averaged by month.
   - The bar: t ≥ 2.73 (Bonferroni over 8 tests) and the same sign in both halves (to 2020, from
     2021).
4. **Who.** Moskowitz, Ooi & Pedersen (2012), "Time series momentum", is named here only, until
   its DOI is checked.
5. **References.** None added to REFERENCES.md yet.
6. **Result on Yahoo's last 10 years.**
   - No class and no rule passed: every |t| is under 1.
   - So the app gives currencies, metals, energy and coins no Buy or Sell. It shows the trend,
     its record, the drivers and the Indian way to hold them.
   - Yahoo's longer "max" history is not daily before about 2014, so the decade is the test.

---

## 20. "People make 10–30% in an hour or two with intraday trading"
1. **Original idea.** The owner's, 11 Dec 2026: there are no intraday signals for shares or
   currencies ("buy now, buy later"), while people make 10, 20 or 30% within an hour or two.
2. **What we did.**
   - **Checked the claim against the regulator's data** [R77, R78]:
     - 71% of individual intraday traders in India's equity cash market lost money in 2022-23,
       and 80% of those trading more than 500 times a year;
     - 93% of individual F&O traders lost money over 2021-24.
   - **Tested the classic intraday rules**, fixed before testing (`analysis/intraday.rs`,
     `bin/intraday`), on Yahoo's 5-minute bars for the last 60 sessions:
     - opening-range breakout after 15 and 30 minutes [R76];
     - the pullback to VWAP from 90 minutes in;
     - long and short apart;
     - NSE's 300 most traded shares, the S&P 500 and seven currency pairs.
   - **Costs** a round trip:
     - NSE 0.126% (`asset::EQUITY_INTRADAY`);
     - the US 0.02%;
     - currencies 0.072% (`asset::CURRENCY_FUTURES`).
   - **The bar to pass:** with 18 tries, t ≥ 3 over days, and positive in both halves.
3. **The maths.**
   - **Breakout:** the range is the high and low of the first 15 or 30 minutes. The first bar
     past it enters at the edge (a stop order), with the stop at the other edge. A bar crossing
     both edges is skipped, because the order of events is unknown.
   - **VWAP:** VWAP = Σ(typical price × volume) / Σ volume, with typical = (h + l + c)/3. The
     side at 90 minutes is the trend. The first bar after that to touch VWAP and close back on
     the trend's side enters at its close, stopped at the day's extreme so far.
   - **Exits:** out 15 minutes before the close. A gap past the stop is taken in full.
4. **Who.** Toby Crabel (opening range, 1990); VWAP is the execution benchmark of institutional
   desks, and pulling back to it is a common day-trading rule.
5. **References.** R76 (Crabel), R77 and R78 (SEBI).
6. **Result.** None passed in any market:
   - **NSE:** day-clustered t from −2.3 to −0.5.
   - **US:** t from −1.4 to 0.3.
   - **Currencies:** every rule lost reliably after NSE's currency-futures costs (t −3.0 to
     −8.8), and only 15–30% of trades made money.

   The live signals (Experimental → Intraday) are shown as rules with this record and a live
   record that grows each session, never as a way to make 10% in an hour.

## 21. "Higher timeframe sets the trend, lower timeframe confirms the entry"
1. **Original idea.** From a trader the owner met (feedback pasted 12 Dec 2026).
   - The higher timeframe (weekly, daily, 4h, 1h) sets the trend and the supply and demand
     areas.
   - The lower timeframe confirms the entry with a break of structure: daily→1h, 4h→15m,
     1h→5m, 30m→3m, 15m→1m.
   - Never trade the lower timeframe against the higher. The stop goes at the structure's high
     or low.
   - Targets are 1:2, 1:3 or 1:4, with half closed at 1:1 rather than moving the stop to break
     even.
   - Expect losing streaks: "the next 15 trades recover them".
2. **What we did.** The method was written as exact rules (`analysis/structure.rs`), **fixed
   here on 12 Dec 2026 before any test ran**, then tested on every market (`bin/structure`)
   against a placebo, after costs.
   - **Swings:** a bar whose high (low) is the highest (lowest) of the 2 bars either side
     (`indicators::swings`, side 2). A swing is known only 2 bars after it.
   - **Trend** on the higher timeframe's closed candles, from its last two known swing highs
     and lows:
     - higher highs and higher lows: **up**;
     - lower highs and lower lows: **down**;
     - otherwise **none**, and no trade.
   - **Zones:**
     - **Demand:** when a higher-timeframe close breaks above the last known swing high, the
       zone is the last down-candle between the last known swing low and that break, from its
       low to the top of its body. It counts until a higher-timeframe close below its low.
     - **Supply** is the same the other way round.
     - The 3 most recent live zones count.
   - **Entry (long):**
     - the higher-timeframe trend is up;
     - a lower-timeframe bar has traded into a live demand zone within the last 24
       lower-timeframe bars;
     - a lower-timeframe close then breaks above the last known lower-timeframe swing high (a
       break of structure or a change of character);
     - in at that close.
     - Short is the same the other way round.
   - **Stop:** the last known lower-timeframe swing low (high) beyond the entry; no trade if
     there is none. A gap past it is taken in full.
   - **Targets:**
     - entry ± 2, 3 or 4 times the risk, each tested apart;
     - management A: all out at the target;
     - management B (the trader's): half out at 1:1, the rest at the target, stop unchanged.
   - **Time limit:**
     - intraday pairs: out at the session's last bar;
     - daily→1h: out after 5 days.
     - One trade at a time per instrument and pair.
   - **Pairs on Yahoo's data** (the owner's choice, 12 Dec):
     - daily→1h on 2 years of hourly bars (the daily candle built from them);
     - 4h→15m and 1h→5m on 60 days of 5-minute bars (4h from hourly);
     - 15m→1m waits for multi-year minute history (OANDA, when its token is added).
   - **Markets, all at once:**
     - NSE's 300 most traded shares;
     - the S&P 500;
     - EUR/USD, GBP/USD, USD/JPY, USD/INR, EUR/INR, GBP/INR;
     - gold and silver futures.
   - **Costs a round trip:**
     - NSE: 0.126% intraday; 0.25% plus the DP charge for daily→1h;
     - US: 0.02%;
     - currencies and metals: 0.072%.
   - **Placebo** (Osler 2000's design): the same number of entries at random lower-timeframe
     bars where the higher-timeframe trend agrees, with the same stop, targets and management.
     Seeded, so reproducible.
   - **The bar to pass:**
     - t of 3 or more over months;
     - positive in both halves of the data;
     - better than its placebo (t of the difference 2 or more);
     - a deflated Sharpe ratio of 0.95 or more for the number of variants tried
       (`setup::deflated_sharpe`).
3. **The maths.**
   - Risk R = |entry − stop|. A trade's result is side × (exit − entry) / entry − cost, also
     shown in R.
   - Under management B, the result is ½ of the first half's exit plus ½ of the rest's.
   - A 1:m target needs a win rate above 1/(1 + m), before costs, to break even:
     - 1:2 → 33%;
     - 1:3 → 25%;
     - 1:4 → 20%.
   - Target-first odds under a random walk: `sizing::target_first`.
4. **Who.** Market-structure trading, often taught as "smart money concepts" (break of
   structure, change of character, order blocks, supply and demand zones); multi-timeframe
   alignment.
5. **References.** None test this method directly; the related evidence is:
   - Osler (2000) on support and resistance in FX;
   - Park & Irwin (2007) on technical rules;
   - Lo, Mamaysky & Wang (2000) on algorithmic chart patterns;
   - Kaminski & Lo (2014) on stop-losses;
   - Bailey & López de Prado (2014) on the deflated Sharpe ratio.
6. **Result (12 Dec 2026, Yahoo's depth): no edge in any market.** 72 variants (markets × pairs
   × 1:2/1:3/1:4 × the two managements); none passed.
   - **NSE** (300 shares): every pair lost after costs, −0.02% to −0.19% a trade, 38–45% made
     money.
     - 4h→15m lost less than random entries in the same trend (1:4 target: t 3.7 against the
       placebo) but still lost.
   - **US** (S&P 500):
     - daily→1h and 1h→5m lost (−0.03% to −0.10%);
     - 1h→5m did clearly worse than random entries;
     - 4h→15m made +0.01% to +0.02% a trade (t up to 2.4, 46–47% made money), within chance.
   - **Currencies:** every pair lost about the cost of trading (−0.07% to −0.11%), no different
     from random. Only 21–35% of trades made money: the 1:2–1:4 targets were rarely reached
     before the stop.
   - **Gold and silver:**
     - daily→1h made +0.2% to +0.35% a trade with 1:3 or 1:4 targets (about 110 trades,
       t about 1), within chance;
     - 1h→5m lost.
   - **The harness checks out:** random entries lost about the cost of trading, as they should.
   - **To re-test with longer history** (OANDA, when its token is added): US 4h→15m and metals
     daily→1h, and 15m→1m on currencies and gold.
   - **On screen:** Experimental → Structure shows the live read, labelled "not a proven edge",
     with this record and a live record that grows.

## 22. "Day trading on every timeframe: RSI, MACD, Bollinger, moving averages, yesterday's high and low, gaps"
1. **Original idea.** The owner's, 12 Dec 2026: day and intraday trading on 1-minute, 5-minute,
   30-minute, 1-hour and 4–5-hour bars, with the chart analysis traders use.
2. **What we did.** Seven classic rules, **fixed here on 13 Dec 2026 before any test ran**
   (`analysis/timeframe.rs`, `bin/indicators`).
   - **Timeframes and data:**
     - 5-, 15- and 30-minute bars, built from Yahoo's 5-minute bars (60 sessions);
     - 1-hour and 4-hour bars from Yahoo's hourly bars (2 years);
     - 1-minute waits for Upstox history.
   - **Markets:** NSE's 300 most traded, the S&P 500, seven currency pairs, gold and silver.
   - **Common to every rule:**
     - **Entry:** at the close of the bar that gives the signal, one trade at a time.
     - **Trend filter:** longs only above the 200-bar EMA, shorts only below it.
     - **Stop:** 1.5 × ATR(14) from the entry; a gap past it is taken in full.
     - **Time limit:** out at the session's last bar on 5-, 15- and 30-minute bars; after 5 days
       on 1-hour and 4-hour bars.
   - **The rules:**
     1. **RSI reversion:** long when RSI(14) crosses back above 30, out when it reaches 50.
        Short is the mirror (back below 70, out at 50).
     2. **MACD cross:** long when MACD (12, 26) crosses above its 9-bar signal line; out on the
        opposite cross.
     3. **Bollinger reversion:** long when the close crosses back above the lower band
        (20 bars, 2 standard deviations); out at the middle band.
     4. **Bollinger breakout:** long on a close above the upper band; out on a close below the
        middle band.
     5. **EMA cross:** long when the 9-bar EMA crosses above the 21-bar; out on the reverse cross.
     6. **Yesterday's high or low:** long when the price trades above the previous day's high (in
        at that level); short below the previous day's low. Out at the time limit or the stop.
     7. **Gap fade:** when the day opens 1% or more away from the previous close, trade back
        towards it. Out at the previous close, the stop or the time limit.
   - **Costs a round trip:**
     - NSE: 0.126% (`asset::EQUITY_INTRADAY`);
     - US: 0.02%;
     - currencies and metals: 0.072% (`asset::CURRENCY_FUTURES`).
   - **Placebo:** for every real trade, a random entry in the same 200-EMA direction, held as
     many bars, with the same stop. Seeded, so reproducible.
   - **The bar to pass:**
     - t of 3 or more (over days for intraday bars, over months for 1-hour and 4-hour);
     - positive in both halves of the data;
     - better than its placebo (t of the difference 2 or more);
     - a deflated Sharpe ratio of 0.95 or more across every variant tried.
3. **The maths.**
   - **RSI** = 100 − 100 / (1 + average gain / average loss), Wilder's smoothing over 14 bars.
   - **MACD** = EMA12 − EMA26, with a 9-bar EMA of it as the signal line.
   - **Bollinger bands** = SMA20 ± 2 standard deviations.
   - **EMA** with α = 2 / (n + 1).
   - **ATR** = Wilder's average of the true range.
   - A trade's result is side × (exit − entry) / entry − cost.
4. **Who.**
   - J. Welles Wilder (RSI and ATR, 1978);
   - Gerald Appel (MACD);
   - John Bollinger (bands);
   - moving-average crosses, yesterday's range and gap fades are common day-trading rules.
5. **References.** R83 (Wilder 1978), R84 (Appel 2005), R85 (Bollinger 2001), with the evidence
   on technical rules in R80 (Park & Irwin 2007).
6. **Result** (13 Dec 2026, `bin/indicators`, `crates/gm-api/src/indicators.json`): **none of the
   270 variants passed.** In all, 249 had 30 or more trades: about 1.59 million trades.
   - **NSE** (70 variants, 503,703 trades):
     - On 5-minute bars every rule lost about 0.1% a trade, close to the 0.126% cost: before
       costs each is roughly break-even, and random entries did the same.
     - 45 variants lost reliably.
     - Best: 4-hour RSI shorts, +0.08% (t 1.6).
   - **US** (70 variants, 1,044,782 trades):
     - Best: 4-hour RSI buys, +0.26% a trade (t 2.2, both halves positive, better than random
       entries at t 2.1), and the 5-minute gap fade after a gap down, +0.06% (t 2.1).
     - Both are within chance after 270 tries (deflated Sharpe near 0).
     - 15 variants lost reliably.
   - **Currencies** (57 variants): 48 lost reliably after costs, as in §20 and §21.
   - **Gold and silver** (52 variants): best 30-minute Bollinger breakout shorts, +0.31% (t 1.8,
     85 trades); within chance.
   - **Two departures from the text above, both stricter:**
     - NSE positions held overnight on 1-hour and 4-hour bars pay delivery costs (0.25% a round
       trip, as in §21), not the intraday 0.126%.
     - A trade entered at a bar's close uses that bar's ATR for its stop; one entered inside a
       bar uses the bar before's.
   - **What it means:** the classic indicator rules do not beat costs on these markets at any
     bar size from 5 minutes to 4 hours. The US 4-hour RSI buy is the one to watch on a longer
     sample.
   - **Second run, on five years of NSE minutes** (14 Dec 2026, `bin/indicators upstox`):
     - **Data:** Upstox's 1-minute bars from January 2022 to 11 Dec 2026 for NSE's 100 most
       traded shares (ranked by value traded over the whole period; shares still listed today are
       favoured).
     - **Bar sizes:** 1, 5, 15 and 30 minutes, 1 hour and 4 hours, all built from the minutes.
     - **Result:** 84 more variants and 7.04 million trades; none passed (354 variants tried in
       all, counted in the deflated Sharpe).
       - 12 of 14 variants lost reliably on each of 1, 5, 15 and 30 minutes; 8 of 14 on 1 hour;
         6 of 14 on 4 hours.
       - **The near miss:** the gap fade sold short on 1-minute bars, +0.09% a trade over 5,994
         trades. It cleared t (5.2), both halves and the placebo (t 11), and failed only the
         deflated Sharpe. The 5-minute version: t 3.9.
     - **A check chosen after seeing that** (`bin/indicators gap-check`, not one of the rules
       above):
       - Those trades enter at the 09:15 bar's open, the pre-open auction's price. The 0.24
         day-trade study found NSE gap trades worked only there.
       - Entered at the first bar's close instead (09:16), a price you can get, the same trades
         average −0.025% (t 0.0), and the 5-minute ones −0.077%.
       - **The edge is the auction print, not the gap.**
     - **What it means:** on NSE, from 1-minute to 4-hour bars over five years, the classic
       indicator rules do not beat costs at prices you can actually get.

## 23. "Make about 10% a day by day trading, and stop once it is made"
1. **Original idea.** The owner's, 14 Dec 2026: the goal is about +10% a day from day trading;
   once 10% is made, stop for the day.
2. **What we did.** Simulated exactly that, fixed here on 14 Dec 2026 before the run
   (`analysis/timeframe.rs` `Prepared::account_days`, `bin/daily_target`).
   - **The trader:** one account that day-trades one share, all day, with one of §22's seven
     rules; one trade at a time, every signal taken until the day ends or the account stops.
     Each of the 100 Upstox shares (§22's second run, January 2022 to 11 Dec 2026) is a
     separate trader.
   - **Bar sizes:** 1 and 5 minutes, built from the minutes; out by the session's close.
   - **Leverage:** 1×, 2× and 5×. 5× is the most NSE intraday allows since SEBI's peak-margin
     rules (20% minimum margin, September 2021).
   - **The owner's stop:** the day ends when the account is up 10%. Two variants for the loss
     side: also when it is down 5%, or down 10%. A stop is a price order on the trade, so a gap
     past it is taken in full. The account can't lose more than all of it.
   - **Each trade** keeps §22's own exits (the rule's exit, the 1.5 ATR stop, the close); the
     account's limits are added as a nearer target or stop.
   - **Costs:** 0.126% of the traded amount a round trip (`asset::EQUITY_INTRADAY`), so 5×
     leverage pays 0.63% of the account a trade.
   - **Reported for each rule × bar size × leverage × loss stop:**
     - the share of trading days that reached +10%;
     - the average day after costs;
     - the median trader's five years, and the best of the 100;
     - from ₹1 lakh, a year of 250 days drawn at random from the real days (2,000 draws,
       seeded): the median account after a year, and the chance it fell to half at some point.
   - **The bar:** none to pass. This answers a question; it doesn't look for a rule.
3. **The maths.**
   - A trade at leverage L changes the account by L × (side × (exit − entry) / entry − cost).
   - The day's account return D is the sum over the day's trades.
   - The account's +10% is a price target at entry × (1 + side × ((0.10 − D) / L + cost)); the
     loss stop is the same with −0.05 or −0.10.
   - **Optional stopping:** stopping when ahead cannot change the average of a game whose
     average is negative (Doob's optional stopping theorem). Leverage multiplies the average,
     costs included.
4. **Who.** The owner's goal; the "daily target" habit is common advice to retail day traders.
5. **References.**
   - R86: Barber, Lee, Liu & Odean (2014), day traders in Taiwan.
   - R87: Chague, De-Losso & Giovannetti (2019), day traders in Brazil.
   - R88: SEBI (2025), F&O traders in India.
   - With R77 (SEBI 2024, intraday cash).
6. **Result** (14 Dec 2026, `bin/daily_target`, `crates/gm-api/src/daily_target.json`): **no rule
   comes close.** 84 variants; each of the 100 shares is a trader over about 1,230 sessions.
   - **The days that reach +10% are bought with bigger losing days.** At 5×, Bollinger breakouts
     on 5-minute bars reached +10% on 8.7% of days (9.7% with the −10% stop), MACD crosses on
     5.7%. They averaged −1.1% and −1.4% a day after costs, and the median trader's account was
     gone within the five years.
   - **At 5× leverage:** 22 of the 28 variants halved the account within a year in 90% or more
     of the random years.
   - **Of the 72 non-gap variants:**
     - none averaged a positive day (best −0.03%);
     - the best median trader kept 0.67× of the money over five years;
     - 54 halved the account within a year in at least half the draws.
   - **The only positive averages are §22's gap fade** (+0.01% to +0.02% a day, at most +24% over
     five years for the median trader at 5×), which enters at the 09:15 auction price. §22
     showed that edge disappears a minute later. It reached +10% on 0.5% of days at best.
   - **What it means:**
     - The +10% days exist, but only as the lucky tail of strategies that lose on average.
     - Stopping at +10% doesn't change that; leverage only makes the losses arrive sooner.
     - This agrees with every large study of day traders (R86, R87, R77, R88).
     - The app will not aim for a daily target.

## 24. "On the S&P 500, buy what fell 10% under its monthly high"
1. **Original idea.** Ours, 14 Dec 2026.
   - `bin/lean_study us` found S&P 500 shares 10% or more under their highest close of the last
     month beat the average member by +0.87% over the next 21 sessions (t 3.4, both halves
     positive).
   - On NSE the same signal is a Sell now.
   - That test used today's members only.
2. **What we did.** The fair test, fixed here on 16 Dec 2026 before it ran
   (`bin/lean_study us_pit`).
   - **Membership:** S&P 500 members as of each month's first session, from a point-in-time list
     (github.com/hanshof/sp500_constituents, MIT; checked against Tesla's 21 Dec 2020 and Super
     Micro's 18 Mar 2024 additions). From January 2000 to August 2025, where the list ends.
   - **Prices:** Yahoo's adjusted daily closes for every member with data.
   - **The rule:** buy members whose close is 10% or more under their highest close of the last
     21 sessions; hold 21 sessions; 0.10% a round trip.
   - **The benchmark:** the average member with prices that month.
   - **Survivorship:**
     - members without Yahoo prices (most acquired or bankrupt ones) are counted every month;
     - a bound reruns the test giving each such member that month's worst qualifying return
       whenever it fell 10% under its high, which can only be checked where some data exists;
       otherwise it is counted as a qualifier with the worst return.
   - **The bar to pass:**
     - t of 3 or more over months;
     - positive in 2000–12 and in 2013–25;
     - a deflated Sharpe of 0.95 or more across the US variants tried (this one and the 12 lean
       groups);
     - still positive under the bound.
3. **The maths.**
   - Month m's result = average 21-session return of the qualifiers − 0.10% − the average
     member's.
   - t = mean / (sd / √months).
   - Deflated Sharpe as in §22.
4. **Who.** The one-month reversal (R89 Jegadeesh 1990; R90 Lehmann 1990). It was strongest in
   low-turnover stocks and has faded since about 2011.
5. **References.** R89, R90.
6. **Result** (16 Dec 2026, `bin/us_reversal`): **it fails; the hint was survivorship.**
   - **Data:** 305 months, March 2000 to August 2025. About 347 members a month had prices and
     124 did not; about 45 qualified a month.
   - **Overall:** qualifiers beat the average member by +0.25% a month after costs (t 0.9).
   - **By halves:** +0.49% (t 1.1) in 2000–12, and 0.00% (t 0.0) in 2013–25.
   - **Deflated Sharpe:** 0.29.
   - **The bound:** with every member lacking prices counted as a qualifier at the month's worst
     return, −16.0%. It is a deliberately extreme bound, and isn't needed: the rule fails without
     it.
   - **What it means:**
     - The +0.87% (t 3.4) on today's members came from leaving out the shares that fell and left
       the index.
     - On members as they were, buying after a 10% fall does no better than the average member,
       and has earned nothing since 2013, as the literature found (R89, R90).
     - No US rule; US pages stay facts only.

## 25. "A share that stayed low for years, in an industry that went nowhere, is not a penny prospect"
1. **Original idea.** The owner's, 17 Dec 2026: "Not everything just because the value of a stock
   is low actually gets eligible to be a penny or a multi-bagger stock. If a stock value is very
   low for a long duration… more than 5 years, never improved, or even the market is not
   improving… it should not be in that particular field." The owner chose "market" to mean the
   share's industry, and 5 years.
2. **What we did.** Fixed here on 17 Dec 2026, before the test ran (`bin/stagnant`).
   - **Gone nowhere:** with prices 5 years back (a session within a week of the date), the
     share's split-adjusted close at the start is not above its close 5 years earlier.
   - **Its industry gone nowhere:** among every share in the same market with Yahoo's same
     industry and prices both at the start and 5 years earlier, the median 5-year return is ≤ 0.
     With fewer than 5 such shares, unknown, and the share is kept.
   - **Excluded:** both. Also reported: the share alone, without the industry.
   - **The penny shares tested:** every tradeable penny share at each start, statements not
     needed: under ₹50 and ₹10 lakh a day on NSE; under $5 and $100,000 a day in the US
     (`potential::is_penny`).
   - **NSE:** starts each 1 January, 2021–2025, from NSE's daily files (2015 onwards, so 5-year
     look-backs fit). Each start is followed 12 months, the last to the latest day. Shares that
     stopped trading end at their last trade.
   - **US (NYSE and NASDAQ):** starts 2024-07-01 and 2025-01-01 on 10-year Yahoo prices,
     followed to the latest day. Shares that left the exchanges are missing.
   - **Outcomes, for excluded and kept:** count, median multiple at the end, touched 2× on the
     way, lost half or more.
   - **The decision rule:**
     - **Apply** the exclusion to the penny and multibagger lists if, pooled over the starts,
       the excluded did worse than the kept in **both** NSE and the US: a lower median multiple
       **and** a higher share losing half.
     - **Otherwise,** don't apply it; report to the owner, who decides.
3. **The maths.**
   - 5-year return = level(start) / level(start − 5 years) − 1.
   - An industry's figure is the median of its members' 5-year returns.
   - Multiples are level(end) / level(start); the peak is the highest level in between.
4. **Who.** The owner. In the literature both ways:
   - long-term losers later beat winners (R97);
   - industries that lagged keep lagging (R98);
   - lottery-like shares underperform (R99).
5. **References.** R97, R98, R99.
6. **Result (17 Dec 2026, `bin/stagnant`): not applied.** The rule written beforehand needed the
   excluded shares to do worse in both markets. They did not.
   - **NSE (5 yearly starts, 12 months each):** the excluded did *better*.
     - **Pooled:** 126 excluded shares, median 1.44× against 1.15× for the 913 kept; lost half
       or more 2% against 9%.
     - **By start:** higher medians in 2021–23; almost no shares qualified in 2024–25, after
       three rising years.
     - This is what long-term reversal predicts (R97).
   - **US (NYSE and NASDAQ, 2024-07 and 2025-01 to today):**
     - **Pooled:** the excluded lost half more often (38% against 31%) at the same median (0.86×).
     - **The share alone gone nowhere**, industry aside, did worse on both: 0.83× and 35%.
   - **So:** on NSE the exclusion would have dropped the penny shares that did best; in the US it
     points the owner's way but is small.
   - **Data:**
     - industries known for 1,247 of 1,437 NSE shares and 1,465 of 1,469 US shares;
     - US shares that left the exchanges are missing;
     - NSE shares that stopped trading end at their last trade.
   - **What the app does:** nothing changes. The penny and multibagger lists stay as they were.
     The owner decides whether to apply a US-only version, which would be a new rule with its own
     test.

## 26. "Day trading and swing trading that is validated: where the stop goes, how much to risk, and what actually works"
1. **Original idea.** The owner's, 21 Dec 2026: intraday trading on 1 minute to 1 hour, and swing
   trading over days to about a month. The questions:
   - where the stop goes and why;
   - how much to risk at Safe, Medium and Aggressive;
   - which rules actually work, checked in segments on minute data and validated before anything
     is built (docs/plans/phase-0.37.md, Phase D).
2. **What we did.** Fixed here on 22 Dec 2026, **before any of it ran.** Every rule, parameter and
   bar below is set now. Anything chosen later is reported as chosen later.
   - **Data:**
     - **NSE:** Upstox 1-minute bars for the 100 shares cached in `target/upstox/1m`, 3 Jan 2022
       to 11 Dec 2026 (with volume).
     - **Swing:** NSE's daily files, 2015 on.
     - **US:** the S&P 500 and Nasdaq 100 index minutes from Upstox (from about March 2026).
       These run only if at least three 3-month blocks can be fetched; otherwise the result says
       so.
   - **Segments:** each NSE calendar year, 2022 to 2026 (five). A US result needs 2 of 3 blocks.
   - **Costs:** `EQUITY_INTRADAY` (0.126% a round trip) and `EQUITY_DELIVERY` for swing, from
     `asset.rs`. One position per share at a time, through the replay engine (`analysis::replay`):
     - next-bar fills;
     - a stop sells at the stop on a touch, or at the open on a gap;
     - out by 15:15 IST, the brokers' square-off.
   - **The bar for a trading rule (B to G), all of these:**
     - |t| over days of at least the tries ledger's Bonferroni bar *after* this section's tries
       are added (`tries::bar()`, 3.98 with 719 tries), and never under 3;
     - Holm across this section's rules;
     - positive in at least 4 of the 5 NSE years;
     - a deflated Sharpe of 0.95 or more across this section's variants;
     - PBO under 0.2 where variants are compared;
     - beats placebo random entries on the same days (p < 0.01).
   - **A. Can we say where noise reaches?** This is the planner's core, so it is a calibration
     test, not a trading rule.
     - **When:** at 10:15 each day, for every share.
     - **The stop distance:** d = σ_T·Φ⁻¹(1 − q/2). q is 10%, 20% or 30% (the three levels'
       noise limits); T is the minutes left to 15:15.
     - **Watched two ways:**
       - by each minute's low or high, which sees a touch inside the minute, so the plain
         formula applies;
       - by closes only, with the stop moved out by the Broadie–Glasserman–Kou shift
         0.5826·σ_1m.
       - *Corrected on 22 Dec 2026, before anything ran:* the first version put the shift on
         the lows too, which would widen a stop that is already watched continuously.
     - **σ_T from two forecasters,** fitted only on days before:
       - HAR (Corsi 2009): OLS of the next day's realised variance on the last day's, the last
         week's and the last month's; RV is the sum of squared 1-minute log returns over 09:15
         to 15:30; fitted by expanding window per share from day 60;
       - a constant σ: the share's average over all earlier days.
       - Both are scaled to the window 10:15–15:15 by the share's time-of-day profile: the
         window's share of a day's variance over the past 60 days.
     - **Scored:** whether the stop was reached before 15:15, for a long (below) and a short
       (above).
       - **Pass:** the share touched lies within ±5 points of q for every q, both sides, both
         ways of watching, in every year;
       - HAR's Brier score beats the constant σ's. The Brier score is the forecast chance of
         touching fixed stops (0.5%, 1% and 2% from the price, both sides) against what
         happened, so neither forecaster sets its own target.
     - **Also:** the 15:15 close against a 90% range from σ_T; pass if coverage is 85% to 95%
       in every year.
     - Gradient boosting is not tried: it needs a new dependency, and HAR is the Fed's 2025
       benchmark. It comes only if HAR fails.
   - **B. Intraday momentum** (Gao, Han, Li & Zhou 2018).
     - **Signal:** the first half hour's return, the previous close to 09:45.
     - **Trade:** buy at 14:45 (sell short if the signal is negative), out at 15:15.
     - 2 variants: both sides, and long only.
   - **C. Time-of-day patterns** (Heston, Korajczyk & Sadka 2010).
     - **Slots:** the session's half-hour slots from 09:45 to 15:15 (11 slots); trade each slot in
       the direction of that slot's return on earlier days.
       - *Corrected before C ran:* the 09:15 slot has no bar in its own session to decide on.
         Entering it would mean the pre-open auction price, the trap in FAILURES (the gap fade).
     - 2 variants: yesterday's same slot; the mean of the last 5 days' same slot.
   - **D. Extreme-30-minute reversal** (Nagel 2012).
     - **Every half hour from 09:45:** rank the 100 shares by their last 30 minutes' return.
     - **Trade:** buy the bottom 10, sell short the top 10, out 30 minutes later.
     - 2 variants: losers bought; winners shorted.
   - **E. An online learner, replayed as if live.**
     - **The model:** recursive least squares with forgetting factor λ, predicting the next 30
       minutes' return.
     - **Inputs:** the last 30 minutes' return, the day's return so far, and the distance from
       VWAP in σ_1m.
     - **Trade:** when the prediction's size exceeds the round-trip cost.
     - **Tuning on 2022 only:** λ is chosen from 0.99, 0.995 and 0.999 on 2022, then frozen.
     - **Judged on 2023–26:** 4 years, needing 3 of 4 positive.
     - 3 variants.
   - **F. The noise-area breakout with a VWAP trail** (Zarattini, Aziz & Barbon 2024). An exact
     replication, nothing tuned.
     - **The noise area:**
       - at each minute m, the average over the past 14 days of |close at m ÷ that day's
         open − 1|;
       - upper bound max(open, previous close) × (1 + it); lower bound min(open, previous
         close) × (1 − it).
     - **Trade:** checked at each half hour from 09:45. Buy above the upper bound, sell short
       below the lower.
     - **The stop:** the bound or VWAP, whichever is nearer the price, trailed each half hour.
       Out at 15:15.
       - *Noted before F ran:* the engine watches the stop on every minute's low or high, where
         the paper checks it only on the half hours. Ours is the stricter, and the result says
         so.
     - **Where:** each of the 100 shares, and the US indices if fetched.
     - 2 variants: NSE and US.
   - **G. The swing stop,** on the lean's Buy now days (NSE daily files, 2016 on, hold 21
     sessions).
     - **Today's rule:** sell at the 200-day average or 4% under the buy.
     - **Against:**
       - no stop;
       - a fixed 8%;
       - 2× and 3× ATR(14);
       - trailing 10%, 15% and 20%;
       - a chandelier, 3× ATR under the highest high.
     - **Judged:** the mean return a trade after costs, and the worst 5% of trades.
     - **Bar:** a stop replaces today's only if its mean beats it at the bar above in 4 of 5
       periods (2016–17, 2018–19, 2020–21, 2022–23, 2024–26) **and** its worst 5% is no worse.
     - 8 variants.
   - **The tries:** A 2 (forecasters), B 2, C 2, D 2, E 3, F 2, G 8. That makes **21**, added to
     `docs/tries.json` before the run; the ledger becomes 719.
   - **All under the levels:** every passing rule is replayed at Safe, Medium and Aggressive. Each
     reports its chance of a 10% account fall in a month and its worst 5% of days.
3. **The maths.** docs/FORMULAS.md:
   - the reflection principle and the BGK shift for A (chapter 1);
   - HAR (chapter 3);
   - clustered t, PBO, the deflated Sharpe, Bonferroni and Holm (chapter 6);
   - the scale function and sizing from the stop (chapters 2 and 7).
4. **Who it comes from.**
   - The owner's question.
   - Gao et al. 2018 (B); Heston et al. 2010 (C); Nagel 2012 (D);
   - Zarattini, Aziz & Barbon 2024 (F), whose replications disagree: Delgado 2026 supports it,
     Paz finds out-of-sample decay, Dead Signals Lab 2026 finds it negative on US index ETFs.
   - Corsi 2009 (A); Kaminski & Lo 2014, Lo & Remorov 2017 and Dai et al. 2021 (G).
5. **References.** docs/REFERENCES.md R100–R124 (#377), and the papers named above.
6. **Result.** Added test by test as each runs, with every number, including the ones that fail.
   - **A (22 Dec 2026, `bin/s26 a`; 100 shares, about 110,600 share-days): fails the touch test.**
     - **Stops are touched less often than the formula says.** With HAR's σ from 1-minute
       returns, watched by lows and highs:
       - q 10%: 6.3–8.1% of days;
       - q 20%: 12.3–15.5%;
       - q 30%: 18.6–23.8%.
       - Only 10% lies within ±5 points every year. The same shortfall shows on both sides and in
         every year; closes-only watching with the BGK shift is about 2 points lower again.
     - **HAR beats a constant σ** on Brier in every year (0.181–0.199 against 0.198–0.208). Its
       90% range for the 15:15 close held 92.1–93.4% of days, inside 85–95% every year. The
       constant σ's reached 95.3% in 2023.
     - **Why, probably:** 1-minute returns carry bid-ask bounce, which inflates realised variance
       (microstructure noise), so σ and the stops come out too wide. Stops are safer than stated,
       but sized too small.
   - **A2, added after A's result (22 Dec 2026), as a new try (the ledger counts it):** the same
     test and bar, with realised variance from 5-minute returns. That is the standard remedy for
     microstructure noise (Liu, Patton & Sheppard 2015, "Does anything beat 5-minute RV?"),
     tuned on nothing.
   - **A2 (22 Dec 2026, `bin/s26 a2`): closer, still fails.**
     - HAR, watched by lows and highs: q 10% 7.0–9.5%; q 20% 14.0–16.8%; q 30% 21.2–25.2%.
     - HAR still beats a constant σ on Brier in every year, and its 90% close range held
       90.9–92.3%.
     - So noise explains only part of the gap. The rest fits fat tails: for the same variance, a
       jumpy price crosses a moderate stop less often than a Brownian one does.
   - **A3, added after A2's result (22 Dec 2026), as a new try:** the stop as a multiple of HAR's
     5-minute σ_T, d = σ_T·k(q). k(q) is the multiple that 2022–23's share-days (both sides,
     lows and highs) reached with frequency q, fitted on 2022–23 only. It is judged on 2024–26
     with the same ±5-point bar, and reported beside Φ⁻¹(1 − q/2).
   - **A3 (22 Dec 2026, `bin/s26 a3`): passes.** Fitted on 2022–23 and touched in 2024, 2025
     and 2026:

     | q | k(q) | Brownian | 2024 | 2025 | 2026 |
     |---|---|---|---|---|---|
     | 10% | 1.525 | 1.645 | 11.1% | 9.6% | 10.9% |
     | 20% | 1.103 | 1.282 | 21.4% | 20.0% | 21.9% |
     | 30% | 0.857 | 1.036 | 31.2% | 30.1% | 32.3% |

     - **So the planner's stop is** HAR's 5-minute σ to the square-off times k(q). The Brownian
       multiple would put it 7–17% too far: fewer stop-outs than stated, and positions sized
       too small.
     - **Where it holds:** NSE's 100 most traded shares, entering at 10:15 and out by 15:15.
       Another market or entry time needs its own check.
   - **B, C, D, E and F (22 Dec 2026, `bin/s26 intraday`; 100 shares, 2022–26, through the
     replay engine, 0.126% a round trip): every rule fails, in every year.** The bar was
     |t| ≥ 3.98 upward.

     | Rule | Trades | Average trade after costs | t (days) | Years up | Placebo p |
     |---|---|---|---|---|---|
     | B. Intraday momentum, both sides | 117,547 | −0.121% | −31.0 | 0/5 | 0.005 |
     | B. Long only | 63,765 | −0.113% | −16.3 | 0/5 | 0.005 |
     | C. Same slot yesterday | 1,260,331 | −0.123% | −122.9 | 0/5 | 0.005 |
     | C. Same slot, last 5 days | 1,302,019 | −0.122% | −122.9 | 0/5 | 0.005 |
     | D. Losers bought | 121,930 | −0.128% | −43.3 | 0/5 | 0.84 |
     | D. Winners shorted | 121,930 | −0.132% | −44.6 | 0/5 | 1.00 |
     | F. Noise-area breakout | 166,137 | −0.094% | −24.5 | 0/5 | 0.005 |
     | E. Learner, λ 0.99 / 0.995 / 0.999 | 85,318 / 47,376 / 18,677 | −0.125% / −0.120% / −0.119% | −35.7 / −20.9 / −10.9 | 0/5 | 0.48 / 0.11 / 0.21 |

     - **What it means:**
       - **Before costs these rules make almost nothing:** 0.003% to 0.03% a trade. A round
         trip costs 0.126%, so each one loses about its cost.
       - **Direction:** B, C and F pick it a little better than random entries on the same
         trades (placebo p 0.005); D and the learner don't.
       - The best gross edge, F's +0.03%, is a quarter of the cost.
     - **E as registered:** λ 0.995 was chosen on 2022. On 2023–26 it made 33,650 trades,
       averaging −0.119% (t −17.5), 0 of 4 years up.
     - **F on the US indices: not run.** The US index minutes were not fetched in this run (they
       need Upstox's global instrument list, not yet checked). That is the paper's own market,
       with costs near 0.02%, so the NSE failure does not settle it. It is the follow-up.
   - **G (22 Dec 2026, `bin/s26 swing`; 34,953 Buy now trades from month starts, 2016–26, 0.25%
     a round trip): today's stop stays.** No alternative beat it at the bar.

     | Stop | Average trade | Worst 5% of trades | Against today's, a month (t) |
     |---|---|---|---|
     | Today's: the 200-day average or 4%, whichever is closer | +1.02% | −4.3% | — |
     | No stop | +1.82% | −15.3% | +0.50% (1.4) |
     | Fixed 8% | +1.08% | −8.3% | +0.08% (0.5) |
     | 2× ATR(14) | +1.02% | −10.4% | +0.02% (0.1) |
     | 3× ATR(14) | +1.17% | −14.2% | +0.16% (0.6) |
     | Trailing 10% | +0.66% | −9.9% | −0.22% (−1.5) |
     | Trailing 15% | +1.00% | −14.2% | −0.02% (−0.1) |
     | Trailing 20% | +1.37% | −17.6% | +0.20% (0.7) |
     | Chandelier, 3× ATR | +0.56% | −12.1% | −0.29% (−1.6) |

     - **What the stop costs:** without a stop, a Buy now earned about 0.5% a month more. That
       gap isn't significant (t 1.4, and behind in 2018–19), and the worst 5% of trades lost
       15.3% instead of 4.3%.
     - **So the stop is kept,** and the app says what it costs.
   - **What §26 settles:**
     - **Calibration passes (A3).** The intraday planner can quote a stop and its chance of being
       hit honestly, on these shares at these times.
     - **No intraday trading rule earns its costs on NSE shares.** None will be shown as a
       signal.
       - **Amended 24 Dec 2026 (0.44),** after the owner's 23 Dec direction ("every trading
         solution is built on the Live screen… the trades drawn on them"). The rules' trades
         are shown on Live only as **paper trades, with their record**, outlined and marked
         "not a proven edge". They are never a call (principle 1).
     - **The swing stop stays as it is.**
     - **Phase F goes back to the owner** with these results (docs/plans/phase-0.37.md).

## 27. "The self-learning model: how accurate is it, in numbers, and what happens if it goes wrong"
1. **Original idea.** The owner, 22 Dec 2026: test and validate the self-learning algorithm
   before the market opens. The owner asked for:
   - its probability, conditional probability and confidence intervals;
   - how accurate it is;
   - a truth table and a heat map;
   - a remedy if it goes rogue or becomes inaccurate.
2. **What we did.** Fixed here on 22 Dec 2026, **before any of it ran.**
   - **The model is §26-E as it was tested:** recursive least squares with forgetting.
     - **Same inputs:** the last 30 minutes' return, the day's return so far, and the distance from
       VWAP.
     - **Same marks:** each half hour from 09:45; out 30 minutes later.
     - **Same trading rule:** trade when the prediction's size exceeds 0.126%.
     - **λ 0.995** was chosen on 2022 in §26 and stays frozen; nothing is tuned here.
     - Its weights move to `analysis/learner.rs`, so the study and the app run one model. Re-running
       `bin/s26 intraday` must reproduce §26-E's table exactly.
   - **Data:** the same 100 NSE shares in `target/upstox/1m`. Scored on **2023–26 only**: 2022 chose
     λ, so it is left out.
   - **Every prediction is scored,** traded or not. Its outcome is the sign of the next 30 minutes'
     return; a zero move counts as down.
     - **Its probability of a rise:** P(up) = Φ(prediction ÷ the root mean square of its own
       last 500 errors on that share, as
       §26-E keeps one model per share; none before 30 errors). Only errors already seen are used.
   - **The scorecard, in `analysis/scorecard.rs`.** Each item is reported by year and pooled, and
     every rate comes with a Wilson 95% interval.
     - **Probabilities:**
       - P(up);
       - P(up | predicted up) and P(up | predicted down);
       - P(predicted up | up).
     - **Accuracy:**
       - the hit rate, with a binomial p against always guessing the more common direction (not
         against 50%);
       - balanced accuracy;
       - the Matthews correlation.
     - **The truth table:** predicted up / predicted down / no trade (the prediction within the
       cost) against what happened (up, down). From it: precision, recall, specificity and F1.
     - **Probability quality:**
       - Brier score, and its skill against always forecasting the base rate;
       - log loss;
       - a reliability table: ten bins of P(up), each bin's forecast against what was seen, with
         its interval;
       - the area under the ROC curve.
     - **Size of the edge:**
       - the information coefficient (Spearman, prediction against outcome);
       - out-of-sample R² against a zero forecast (Campbell & Thompson);
       - the average trade after costs, its t clustered by day, and the placebo p.
     - **Heat maps:**
       - hit rate and average after costs by half-hour mark × year;
       - by prediction-strength decile × mark;
       - by share × year.
   - **The bar for any part of it to count as an edge:** a clustered t of at least
     `evaluate::bonferroni_t` over the tries ledger when it runs (3.98 at 722 tries; this section
     adds 1). The hit rate's Wilson lower bound must also be above the base rate in at least 3 of
     the 4 years.
   - **The shadow run.** From 23 Dec 2026 the app runs the same model live on these shares at
     the same marks.
     - **Bars and warm start:** Yahoo 1-minute bars; the weights are warmed on the last 60
       sessions of Upstox minutes.
     - **Shown only in Experimental,** marked "Not a proven edge: failed §26-E". It is never a
       call.
     - Every prediction is recorded and scored 30 minutes later with the same scorecard.
     - **It leaves Experimental only by passing the same bar on at least 20 live sessions.**
   - **The remedy if it goes wrong, fixed now.** Each rule is a tested function.
     - **Bad data:** bars stale over 5 minutes, or a gap in the session → that mark is skipped and
       the reason shown.
     - **Blow-up:** a weight that is not finite, or ‖w‖ or trace(P) past 10⁶ → P goes back to its
       prior and the weights are re-warmed on the last 60 sessions. The status shows "Reset" with
       the date. λ is never re-tuned on reported data.
     - **Drift, read from its log loss against always forecasting the base rate:**
       - **Page's CUSUM:** k = 0 and h = 5 × the backtest's standard deviation of the per-prediction
         difference, both fixed from 2023–26 before the shadow run starts.
       - **After 20 sessions:** the live hit rate's Wilson upper bound falls below the base rate.
       - **Either one gives "Paused":** the model still predicts and is still scored, but nothing is
         shown except why it is paused, since when, n and the interval. It resumes only once the
         CUSUM is back under h and 10 more sessions have passed.
     - **By hand:** `GM_LEARNER_OFF=1` turns it off.
3. **The maths.** docs/FORMULAS.md:
   - recursive least squares (added with this section);
   - Wilson intervals, the binomial test, Brier and log loss, ROC AUC and the Matthews correlation;
   - clustered t, the placebo and Bonferroni (chapter 6);
   - Page's CUSUM (added).
4. **Who it comes from.**
   - The owner's request.
   - The learner itself is §26-E.
   - The scores are the forecast-evaluation standards: Wilson 1927, Brier 1950, Matthews 1975,
     Campbell & Thompson 2008.
   - The drift alarm is Page 1954.
5. **References.** Added to docs/REFERENCES.md once each source is checked.
6. **Result.** Added as each part runs, with every number, including the ones that fail.
   - **The scorecard (22 Dec 2026, `bin/s26 learner`; 100 shares, 956,003 predictions,
     2023–26): no edge, in any year.** The model was never reset (0 blow-ups). The study's
     numbers are in `crates/gm-api/src/learner.json`, which the app shows.

     | | Pooled | 2023 | 2024 | 2025 | 2026 |
     |---|---|---|---|---|---|
     | P(up) | 46.8% (46.7–46.9) | 45.8% | 46.9% | 47.5% | 47.0% |
     | P(up \| called up) | 47.0% (46.9–47.2) | 46.3% | 46.7% | 47.8% | 47.3% |
     | P(up \| called down) | 46.6% (46.5–46.7) | 45.4% | 47.0% | 47.1% | 46.9% |
     | P(called up \| up) | 48.0% (47.8–48.1) | 49.3% | 47.0% | 50.1% | 45.3% |
     | Hit rate | 50.37% (50.27–50.47) | 50.58% | 50.03% | 50.38% | 50.48% |
     | Always the commoner side | 53.19% | 54.18% | 53.12% | 52.54% | 52.96% |
     | Matthews correlation | +0.004 | +0.010 | −0.003 | +0.007 | +0.004 |
     | Brier skill against the base rate | −0.013 | −0.016 | −0.015 | −0.010 | −0.012 |
     | ROC AUC | 0.503 | 0.507 | 0.498 | 0.505 | 0.503 |
     | Information coefficient | +0.006 | +0.007 | −0.003 | +0.012 | +0.006 |
     | Out-of-sample R² against zero | −0.092 | −0.232 | −0.058 | −0.016 | −0.018 |
     | Traded calls | 33,642 | 8,906 | 11,787 | 6,814 | 6,135 |
     | Traded hit rate | 49.6% (49.1–50.1) | 50.1% | 49.1% | 50.3% | 49.1% |
     | Average traded after 0.126% | −0.115% | −0.103% | −0.119% | −0.120% | −0.117% |
     | t (clustered by day) | −17.5 | −7.7 | −9.6 | −9.4 | −10.3 |

     - **Truth table (pooled):**

       | | Rose | Fell |
       |---|---|---|
       | Called up, traded | 7,957 | 9,269 |
       | Called down, traded | 7,689 | 8,727 |
       | No trade | 431,824 | 490,537 |

     - **What it means:**
       - Its direction is barely better than a coin, and worse than always guessing "not up".
         A rise followed 47.0% of its up calls and 46.6% of its down calls.
       - Its probabilities are overconfident. The deciles ran from 41% to 59%, yet what
         followed stayed between 46% and 48% in every decile. So Brier and log loss are worse
         than forecasting the base rate.
       - The heat maps (half hour × year, strength decile × half hour) have no cell where the
         traded average beats its cost, except one: 11:45 in 2024, +0.10% on 1,057 trades. It is
         one cell of 40, and its neighbours in other years lose, so it doesn't count as an edge.
       - The traded average, −0.115% after costs at t −17.5, matches §26-E (−0.119% with
         next-bar fills).
     - **The drift alarm's constants, fixed from this run:**
       - per-prediction log loss minus the base rate's: mean +0.0085, sd 0.2205;
       - h = 5 sd = 1.103.
       - The mean is already positive (worse than the base rate), so with k = 0 the alarm will
         pause the shadow run within its first session. That is the remedy doing its job: the
         model keeps learning and being scored, and the app shows why it is paused.
   - **The shadow run** starts on 23 Dec 2026 (`/api/v1/learner`, Experimental). On 22 Dec's
     real minutes, replayed after the close, it predicted RELIANCE at 14:45 and scored that
     prediction at 15:15; warmed on 60 sessions of Upstox minutes it gave P(up) 51.3%.

## Not covered yet
- **The IPO Base and "Big B" setups.** The book's summary gave only their titles. They can be
  added once the partner sends the rules in words.
- **Relative strength rank and improving earnings and sales.** These are in the book's checklist
  but not in the scan; they come with fundamentals (#86, #176).

## 28. "Ride the flow: +10% with the loss capped by the risk level"
1. **Original idea.** The owner, 22–23 Dec 2026:
   - the goal is +10%, with the loss capped by the risk level (Safe, Medium, Aggressive; at most
     1% of the account a trade);
   - ride the market's flows, manipulation included, "like sailing: use the current, don't row";
   - stay out in a storm;
   - backtest everything and keep improving until the target is reached.
2. **What we did.** Fixed here on 23 Dec 2026, **before any of it ran.** Stage 0 uses only NSE's
   daily files (`target/five_star/days`) and opens **2015–2023 only**. 2024–26 is opened once, for
   the final candidates.
   - **Sizing at each level** (`replay::SAFE`, `MEDIUM`, `AGGRESSIVE`: risk R, leverage L, noise
     chance q of 10%, 20% and 30%):
     - **The stop distance** d = max(the share's noise dip, R ÷ L). The noise dip is the drop below
       the open (above it, for a short) that only a share q of its last 60 sessions went past.
     - **The size** is R ÷ d of the account.
     - **The target** is the move g = 10% ÷ size, so a win is +10% of the account and a loss is −R.
       Whatever is left is closed at the session's close.
   - **Fills:** in at the session's open; one trade a day, the strongest candidate (the biggest
     volume multiple).
   - **Costs:** the round trip, 0.126% (`asset::EQUITY_INTRADAY`), times the size.
   - **Capacity:** the position is at most 1% of the share's median daily traded value over 20
     sessions. The account that allows is reported.
   - **Touch order:** daily bars can't tell whether the target or the stop came first when a day
     touched both. Each rule is run twice:
     - **conservative:** the stop came first;
     - **optimistic:** the target came first.
     A rule whose optimistic run loses is dropped before minute data is fetched.
   - **The rules** (yesterday's data decides; prices at or above ₹20; ETFs left out):
     - **F1, the pump's continuation:**
       - a mid-sized share, with a median traded value of ₹1–20 crore over 20 sessions;
       - yesterday traded ≥ 5× its median volume and rose ≥ 3%;
       - buy at the open.
     - **F2, the locked upper circuit:**
       - yesterday closed at its high, up 2%, 5%, 10% or 20% (within 0.1 point: a locked band);
       - a median traded value of at least ₹50 lakh;
       - buy at the open.
     - **F3, the spike's reversal in large shares:**
       - among the 200 most traded shares (by 20-session median value);
       - yesterday rose ≥ 5% on ≥ 3× its median volume;
       - sell short at the open.
   - **The storm filter:** no trade when yesterday's median share fell 2% or more, or when the
     median share fell 5% or more over the last 5 sessions. Each rule is run with and without it.
   - **Variants:** 3 rules × 3 levels × filter on or off = 18.
   - **The bar** is §26's: |t| at least the tries-ledger bar, positive in most design years,
     and the optimistic and conservative runs must agree in sign.
3. **The maths.**
   - A win is +10% of the account; a loss is −R plus costs. Break-even, before costs, needs a win
     rate of R ÷ (R + 10%): 2.4% at Safe, 4.8% at Medium, 9.1% at Aggressive.
   - The account's day is size × (exit ÷ entry − 1) × side − size × cost.
4. **Who.**
   - The owner's sailing idea.
   - The manipulation footprint (price spike, volume surge, short continuation, long reversal):
     Chari & Inamdar's NSE–NYU paper [R25].
   - SEBI's 2026 order on 82 pumped SME shares [R28].
   - Locked circuits draw buyers who could not fill.
5. **References.** R25, R28, R86, R87, R88.
   - **Round 4,** fixed on 23 Dec 2026 after round 3 and its look at 2024–26, before it ran.
     - **The change:** the same rule as round 3, entered at the **next minute's open** after a
       minute **closes** past the opening range. Every minute after the entry is then known, so
       no touch order is guessed: a later minute that touches both the stop and the target counts
       as stopped.
     - **Variants:** 2 exits × 3 levels = 6.
     - **This is the second look at 2024–26.** It is counted in the tries ledger and said so in
       the result.
6. **Result** (23 Dec 2026, `bin/s28`, `target/s28/*.md`). **Nothing passes yet.** The
   opening-range breakout is the one lead, and its sign depends on what happens inside one
   minute.
   - **Stage 0, daily bars, 2015–23:** the target almost never comes.
     - **The best, F3 short at Safe:** +0.009% a trade, t 1.8.
     - **F1 and F2** lose in every year at every level, optimistic or not: −0.03% to −0.28% a
       trade, t −4.3 to −8.9. They are dropped.
     - **The storm filter** never helped.
   - **The ceiling:** across 1.56 million share-days, a move of 10, 20 or 40 times a noise-sized
     stop came on 0.04–0.10% of days at Aggressive and 0.00–0.02% at Safe and Medium.
     - The best of 30 buckets reached 0.23%, against the 9.1% break-even.
     - **So no rule in this family can work:** with the levels' noise rule, the +10% move is
       about 40 times too rare.
   - **Round 2, the tightest stop, 2022–23,** one trade a day on the share with the biggest first
     5 minutes:
     - **Aggressive, flow:** +10% of the account on 14.2% of days, but −0.014% a day after
       costs (0.66× in two years, worst month −34%). Before costs it made about +0.6% a day;
       5 × 0.126% takes 0.63%.
     - **Safe, flow:** +0.10% a day, t 1.3.
     - **Fade** lost at every level.
   - **Round 3, the opening-range breakout on the share in play:**
     - **The touch order:** the breakout minute decides everything.
       - **Conservative** (that minute can stop the trade): every level loses in every year.
         - 2022–23: −0.09% to −0.42% a day.
         - 2024–26: −0.07% to −0.52%.
       - **Path reading** (a green minute goes open, low, high, close): every level gains in every
         year.
       - **Optimistic** (that minute can't stop the trade): about the same as the path reading.

       | Path reading | Safe, close | Medium, close | Aggressive, close | Aggressive, +10% |
       |---|---|---|---|---|
       | 2022–23 | +0.12%, t 1.7 | +0.22%, t 1.7 | +0.46%, t 1.7 | +0.48%, t 2.3, +10% on 13.7% of days |
       | 2024–26 (opened once) | +0.14%, t 2.4, 2.0× | +0.28%, t 2.4, 3.8× | +0.49%, t 2.1, 6.8× | +0.26%, t 1.6, +10% on 11.8% of days |

     - **The bar:** none reaches 3.99.
     - **What would settle it:** the gap between the readings is what happens inside one
       minute. Ticks settle it.
   - **Round 4, entered at the next minute's open after a close past the range** (no touch order
     guessed):

     | Round 4 | Safe, close | Medium, close | Aggressive, close | Aggressive, +10% |
     |---|---|---|---|---|
     | 2022–23 | −0.04%, t −0.8 | −0.09%, t −0.8 | −0.32%, t −1.5 | −0.30%, t −1.8 |
     | 2024–26 (second look) | +0.05%, t 0.9 | +0.10%, t 0.9 | +0.19%, t 0.9 | −0.12%, t −0.8 |

     - **About zero over the five years.** Round 3's gain sits inside the breakout minute, so only
       a resting stop order at the range could take it.
     - **Across rounds 3 and 4,** 2024–26 was better than 2022–23 for every variant.
   - **Round 3 through the live record's own code** (`analysis::flow`, `bin/s28 flow`).
     - **The one change:** opening volume counted from 09:16, since Yahoo's 09:15 minute carries
       no volume.
     - **2022–23:** Safe +0.08% (t 1.3), Medium +0.17% (t 1.4), Aggressive +0.43% a day (t 2.0,
       +10% on 50 days). Close to the path reading.
     - **2024–26:** Safe +0.10% (t 1.8), Medium +0.11% (t 1.2), Aggressive +0.10% (t 0.6, +10% on
       57 days).
     - **A one-minute change in how the share in play is picked moved 2024–26's Aggressive result
       from +0.26% to +0.10%.** The lead is fragile.
   - **What it means:**
     - +10% of the account in a day at a capped loss is reachable on about 1 day in 8 at
       Aggressive (12–14% of days, opening-range breakout), and on almost none at Safe or
       Medium.
     - Whether the other days cost more than those earn is unproven. It turns on the breakout
       minute.
     - The next step is a forward record scored on live ticks, not more variants on the same
       minutes.
   - **Round 2,** fixed on 23 Dec 2026 after Stage 0 and its ceiling, before it ran.
     - **Why:** with the noise stop, the target never comes. The only lever left inside SEBI's 5×
       is the tightest stop each level's leverage allows, d = R ÷ L: 0.25% at Safe and Medium,
       0.2% at Aggressive. The target is then 10%, 5% or 2%.
     - **The documented rule this breaks:** this stop breaks the levels' noise rule (a stop-out
       chance of at most 30%). This round measures what the noise rule costs.
     - **The data:** the 100 shares' 1-minute bars (`target/upstox/1m`), 2022–23 only.
     - **The rule:** each share each day, after the 09:15–09:19 bars, trade with (flow) or against
       (fade) their move.
       - In at the 09:20 open.
       - The first minute that touches the stop or the target ends the trade; a minute that touches
         both counts as stopped, and a minute that opens past the stop fills at its open.
       - Otherwise out at the 15:14 bar's close.
     - **Costs:** L × 0.126%.
     - **Variants:** 2 directions × 3 levels = 6. Reported per share-day, and for an account taking
       one trade a day: the share with the biggest first-5-minute move.
   - **Round 3,** fixed on 23 Dec 2026 after round 2, before it ran.
     - **The idea:** round 2's losers were mostly stopped in the first minutes. Zarattini, Barbon &
       Aziz (2024, SSRN 4729284) traded the 5-minute opening-range breakout on "stocks in play"
       (heavy opening volume), with a stop at 10% of the 14-day ATR and out at the close. On US
       shares, 2016–23, it made a net Sharpe of 2.81.
     - **On NSE:**
       - **The share in play:** each day, among the 100 shares, the one whose 09:15–09:19 volume is
         the largest multiple of its average over the last 14 sessions (at least 1×).
       - **Direction:** that of its first 5 minutes.
       - **Entry:** when a later minute trades past the first 5 minutes' high (low, for a short),
         filled at that level or at the minute's open if it gaps past.
       - **Stop:** 10% of the 14-day ATR from the entry, or R ÷ L if that is wider. Size R ÷ stop,
         capped at L.
       - **Exit:** at the 15:14 close, or at the move worth +10% of the account.
     - **Variants:** 2 exits × 3 levels = 6.

7. **Round 5: the breakout minute measured on real trades (registered 23 Dec 2026, before any
   data).**
   - **Why:** rounds 3–4 show the rule's sign is decided inside the breakout minute, and 1-minute
     bars can't show which came first.
   - **How:** from 0.42, each session, every one of the 100 shares gets its 09:15–09:19 range and
     a Medium trade, moved by Upstox's live trades (`flow_live`'s board). Each fill is timed to
     the second. `flow_breaks.jsonl` logs whether the stop was touched inside the fill's minute.
     Only days whose board was set by 09:21 are logged.
   - **The test (one variant, added to `tries.json` when it runs):** after 10 logged sessions,
     the measured share p of same-minute stops, with its Wilson 95% interval, replaces the bar
     path's guess in round 3's 2022–26 replay (`bin/s28 rescore`). For each fill, the replay takes
     the conservative reading with probability p and the path reading otherwise (seeded).
   - **Passes** only on the §26 bar: the ledger t, every year positive, and both ends of p's
     interval giving the same sign.
   - **Data fixed before the first session (0.43, 23 Dec 2026; the test itself is unchanged):**
     - today's ranges and opening volumes come from Upstox's minutes, the same source as round 3
       and the warm-up. Yahoo's opening volume differed by up to 32% (FAILURES 10c);
     - a fill on the first price seen after the 09:20:30 board is not timed and not logged.
