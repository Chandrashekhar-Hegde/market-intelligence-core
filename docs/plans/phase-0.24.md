# Phase 0.24: day trades you can act on, "Sell now", and full chart tools

## Why
The owner, 7 Dec:
- "Intraday trading is not at all there. How do you actually suggest?"
- Plan's Intraday tab only tests the past and almost always parks the money. Nothing names a
  share to trade today, with an entry, a stop and an exit.
- "If it is at risk you should sell it immediately." Today has no live "Sell now": a share
  whose price breaks its stop still shows "Wait".
- Chart tools need the 5-, 10- and 20-day averages, a way to find consolidation, and the other
  basic tools.

## What the data says first (`bin/day_trade`, 8 Dec)
Thirteen rules known at 09:15 were tested on NSE's daily files, 2015–2026. Each was run with no
stop, a 1% stop and a 2% stop, after the 0.126% intraday costs, on shares trading ₹10 crore or
more a day.
- **At the official open, two families pass:**
  - buying shares that opened 2% or more lower: +0.5% to +0.8% a trade;
  - shorting shares that opened 1–2% higher: +0.2% to +0.4%.
  - Every other rule loses, and buying at the open every day loses 0.28%.
- **But the official open is the pre-open auction price, and it is skewed.** On Yahoo's bars,
  at a price you could actually get:

| Rule | Entry | Average a trade | t, by day |
|---|---|---|---|
| Opened 2% or more lower, buy | 09:15 first trade (2 years, hourly bars) | +0.67% | −1.5 |
| Opened 2% or more lower, buy | 10:15 (2 years) | +0.14% | −5.0 |
| Opened 2% or more lower, buy, 1% stop | 09:20 (55 sessions, 5-minute bars) | +0.17% | 0.9 |
| Opened 1% or more higher, short | 09:15 first trade (2 years) | −0.21% | −0.5 |

  - The gap-down buy wins only on market-wide gap-down days. When one share gaps down on its
    own news, it keeps falling.
  - Shorting gap-ups loses.
- **So no day trade is proven.** The best-supported one is the gap-down buy at 09:20 with a 1%
  stop. It is small and unproven, and it is what the day-trade lean offers.

## Steps (one PR each)
1. **Day trade today** (#313).
   - At 09:21 IST the server scans the 150 most traded NSE shares. Any share that opened 2% or
     more below yesterday's close (by its first trade) is a pick:
     - buy at the 09:20 price;
     - stop 1% below the buy;
     - sell by 15:20;
     - size so the stop loses `sizing::RISK_NORMAL` of the capital.
   - Through the day each pick shows its live price, its result so far, and whether the stop
     was hit.
   - Every pick is recorded on the volume (`day_trades.jsonl`) and scored after the close. The
     card shows that record ("since 8 Dec: N picks, X% made money, average Y% after costs")
     beside the study's.
   - Today gets a "Day trade today" card. Plan's Intraday tab offers today's picks as a pool.
   - Outside market hours the card shows the last session's picks and how they ended.
2. **Sell now** (#314).
   - A share's lean stop (its 200-day average, or 4% under the price) is checked against the
     live price on Today, Holdings and in the brief.
   - Below it, the share shows **"Sell now: below its stop ₹S"**, first and in red. The same
     happens when today's news turns it to Avoid.
   - It cites the record: selling at the stop cut the worst result from A to B on such trades.
3. **Chart tools** (#315).
   - 5-, 10-, 20-, 50- and 200-day averages, simple or exponential.
   - Bollinger bands (20 days, 2σ), VWAP on intraday ranges, RSI(14) and MACD(12, 26, 9) in a
     lower pane.
   - Yesterday's high, low and close; the 52-week high and low; support and resistance from
     swing highs and lows.
   - **Find consolidation:** stretches of 5 or more days whose range is under 2.5× the average
     true range before them, boxed, with the breakout level marked.
   - These are drawing tools, not calls: none drives an action unless a CHART-TO-QUANT entry
     earns it.

## Not doing
- **Short day trades.** At a price you could get, shorting gap-ups lost money.
- **Auto-trading.** No live orders (principle 6); the app lists the orders to place yourself.
