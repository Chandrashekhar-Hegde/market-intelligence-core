# Plan 0.20: clear "when to buy" leans, and a UI as good as the maths

## Context
The owner asked for a full UI/UX overhaul, finishing the planned leftovers. The app's maths is now
deep (0.16–0.19), but the screens are walls of text:
- Today is a list of long bullet sentences.
- Instrument is a long scroll of prose and number rows.
- There are no visual summaries: no gauges, no sparklines, no shared card component.

Most of all, the owner wants advice a user can act on: "the stock is going up, buy it now", and
when *not* to buy.

**Decision (owner, 4 Dec 2026): graded leans.** Every instrument gets a clear lean, **Buy now /
Wait / Avoid**, built from:
- trend;
- momentum;
- how stormy it is;
- a recent big fall;
- news;
- the 5-Star check.

Two kinds of answer must look different:
- **A proven call:** a solid badge.
- **A lean:** an outlined badge, always shown with its record, e.g. "Leaning buy: trend up; 56% of
  similar moments rose within a month (proven: no)".

This amends principle 1, the way the news calls did on 27 Nov. Nothing is ever placed as an
order.

**What exists and is reused:**
- `plain.rs::plain()`: the 3 answers, Trim and SIP.
- `signals.rs`: `trend_200d` and `momentum_12_1` with `position_today` and `flip_level`; their
  per-instrument walk-forward hit rates in `tests[]`; `advise_with_news`.
- `sizing.rs`: `position` and `kelly`; `target_first`, which no API uses yet.
- `setup.rs`: the stop.
- `impact.rs`.
- `aftershock::shocks`.
- `regime.rs`: only in /projection.
- The app's pieces:
  - `tokens.rs`: the palette, `action_colors`, `badge`, and the bare-value ban;
  - the only shared component, `lib.rs::action_chip`;
  - gpui-component charts (Line/Area/Candlestick/Bar);
  - canvas painting in `futures.rs` and `compare.rs`.

## 1. The lean (domain + study), PR 1
- **`crates/gm-domain/src/analysis/lean.rs`, new.** `lean(closes, volumes, costs, news_vote,
  proven: Option<Advice>) -> Lean`.
  - **Votes**, each `{name, state: up|down|neutral, words, record}`:
    1. Trend: price against its 200-day average (`signals` trend_200d).
    2. Momentum: 12-1 (`signals` momentum_12_1).
    3. Swings: today's swing against usual, as in `plain` keep_share. Stormy counts against
       buying now.
    4. Aftershock: a big fall (`aftershock::shocks`) in the last 21 days counts against. The
       wording: "moves stay larger for weeks after a fall like this".
    5. News lean (`news_vote`).
    6. 5-Star check passes (`setup::check`), for single NSE shares.
  - **Action:**
    - **Buy now:** trend up, momentum up, and neither storm nor aftershock against it.
    - **Avoid:** trend down and momentum down, or a recent big fall in a downtrend.
    - **Wait:** anything else.
    - **Proven:** a `Basis::Proven` call replaces the lean and is shown solid.
  - **Record, on this instrument's own history:**
    - Take every past day with the same vote pattern as today. Report the share whose next 21 days
      beat the round-trip cost, with n and a Wilson range.
    - Compare that with the share for *any* day (the base rate).
    - Words: "On 312 days like today, 58% rose more than costs within a month (any day: 54%)."
  - **"What to do" numbers:**
    - the buy-below price (today's close);
    - the price where the lean flips (flip_level, the 200-day average);
    - stop and size (`sizing::position`, with the setup's stop rule);
    - the chance the target is hit before the stop (`sizing::target_first`, now used);
    - the impact cost (`impact`).
  - **Constants** (horizon 21 days, aftershock window 21 days) go in CONSTANTS.md with their
    basis.
  - **Tests:**
    - a synthetic uptrend gives Buy now, and a downtrend gives Avoid;
    - a proven call overrides the lean;
    - the record count is checked by hand on a small series.
- **CHART-TO-QUANT entry, "Buy it when it's going up".** Six headings, with time-series momentum
  (Moskowitz, Ooi & Pedersen 2012, DOI checked) and Jegadeesh-Titman (R34).
- **NSE study.** Add a `lean` section to `bin/physics.rs` (it already loads the NSE cache). On
  liquid shares since 2015: the share of next-month returns above cost after Buy now, Wait and
  Avoid days, against any day. The result is quoted in the Guide and in the lean's "how sure"
  line, whatever it shows.
- **Docs:** AGENTS.md principle 1 amended, `docs/plans/phase-0.20.md`, METHODOLOGY, STATUS and
  HISTORY.

## 2. Serve it, PR 2
- `/api/v1/analyze` gains `lean`. The `/today` rows gain `lean` and a 30-day `spark` (closes).
  The `/universe` rows gain `lean` and `impact_10l`, the price move for ₹10 lakh (planned
  leftover: the liquidity column).
- `docs/API.md` and the openapi handler are updated. gm-api tests run on the stubs.

## 3. A UI kit, PR 3
New `apps/desktop/src/ui.rs`: the shared components every screen uses. All sizes and colours
come from `tokens.rs`, and the bare-value test still holds.
- `card(title, body)` and `section(title, subtitle)`.
- `verdict_badge(action, proven)`: solid when proven, outlined for a lean.
- `signal_light(vote)`: a dot, a word ("Trend ↑ up") and a small record tag.
- `meter(value, lo, hi, marker)`: a horizontal gauge, reusing the range-bar logic in
  `instrument.rs` `pnl_rows`.
- `sparkline(closes)`: a small canvas path, reusing `futures.rs::paint_line`.
- `stat_tile(big, caption)`: a big number with its "out of what" line.
- `disclosure(title, body)`: collapses the long text.
- **Tokens:** a type scale (`TEXT_HERO`, `TEXT_STAT`) and sizes for card, tile, spark and light.
  The scoreboard's raw `theme().green/red` and Plan's success/danger move to `palette().up/down`.
- **Tests:** contrast is at least 3:1 for solid and outlined badges and the lights in both themes,
  and every component draws in a headless window.

## 4. Screens, PRs 4–6
**Instrument, the decision card first.**
```
┌──────────────────────────────────────────────────────────────┐
│ Reliance Industries  ₹1,349.10  −1.46%   ▁▂▃▅▄▃▂ (1 month)   │
│ [ LEANING BUY ] Trend is up and the swings are calm.         │
│ ● Trend ↑  ● Momentum ↑  ● Swings calm  ○ News quiet  ○ 5★ no │
│ On 312 days like today, 58% rose more than costs in a month   │
│ (any day 54%). Not a proven edge.                             │
│ What to do: buy near ₹1,349 · stop ₹1,296 · ₹1 lakh = 74 shares│
│ stops being a buy below ₹1,281 (its 200-day average)          │
└──────────────────────────────────────────────────────────────┘
```
- **Then stat tiles** for "₹10,000 in a month: −₹462 to +₹468" and "Profit chance".
- **Then, collapsed with `disclosure`:** the three answers, the P&L by period (shown as meters, not
  sentences), and price history.
- **"How it moves" (the physics, made visual):**
  - the planned **spreading-range drawing**: one picture of the price range widening over 1 day,
    1 week, 1 month and 3 months, from the futures data already loaded;
  - tiles for "1-in-100-day loss", "after a big fall" and "cost of a ₹10 lakh order".
- **Then** "Is the maths real?" as before.

**Today:**
- A grid of holding cards: name, price, sparkline, lean badge and one line.
- Grouped Buy now / Wait / Avoid, with proven calls first.
- The morning brief shrinks to three lines plus "Read the full brief".

**Explore:**
- New columns: lean badge, sparkline, and "Cost of ₹10 lakh" (the liquidity column).
- A "Buy-now leans" view that sorts by lean strength.

**Plan:**
- The chosen plan as a verdict card.
- Orders as cards with buy-below, stop and impact.

**Compare:** plain words (#243).

**News:** the lean arrows become lights.

**Guide:** a visual section "How to read a lean".

**Open UI items folded in:**
- #238 delayed labels in Explore and Today;
- #241 Today rows never silently stale;
- #247 Explore includes today's move;
- #248 the news list never jumps;
- #249 the tab strip never clips.

## Issues
#275 (the lean), #276 (serve it), #277 (UI kit), #278 (Instrument), #279 (Today and Explore),
#280 (Plan, Compare, News, Guide and the open UI fixes). Milestone 16.

## Order (one PR each, shipped and smoke-tested before the next)
1. `lean.rs`, its tests, the NSE study, the CHART-TO-QUANT entry and the principle 1 amendment.
2. The API fields (lean, spark, impact_10l).
3. `ui.rs` components and tokens.
4. Instrument: decision card, tiles, How it moves, disclosures.
5. Today grid, and the Explore columns and view.
6. Plan, Compare (#243), News, Guide, and #238/#241/#247/#248/#249.

## Verification
- **Domain:**
  - `cargo test -p gm-domain` (lean tests, the CONSTANTS register);
  - the NSE study's numbers in METHODOLOGY.
- **App:**
  - `cd apps/desktop && cargo test`, including the tokens bans, contrast, `main_screens_speak_plainly`
    on the new wording, `every_screen_opens_and_draws`, and a layout-stability test that the
    decision card keeps its size while loading;
  - **screenshots** of Today, Instrument (RELIANCE.NS, ^NSEI, GOLDBEES.NS), Explore and Plan in
    both themes via `--features screenshot`;
  - the web smoke in Chromium and WebKit.
- **Production:**
  - `scripts/check.sh`, PR CI, the Railway deploy, `scripts/smoke_api.sh`, `audit_live` and
    `/health/detail` after each PR;
  - a final live run in NSE hours, checking that leans update with the price.
