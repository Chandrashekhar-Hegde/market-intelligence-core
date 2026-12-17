# Phase 0.34: live-judged intraday rules, slot-filled Brief leads, the band retest, no stagnant penny shares

Written on 17 Dec 2026 and approved by the owner before the work began. The decision rules below were fixed before any result was seen.

## Context
The owner, 17 Dec 2026: "Go ahead with the next suggestions; but plan for it well first. Do
in-depth research." Then: "Not everything just because the value of a stock is low actually gets
eligible to be a penny or a multi-bagger stock… If a stock value is very low for a long duration…
more than 5 years, never improved, or even the market is not improving… it should not be in that
particular field."

The owner chose:
- **"Market"** means the share's industry;
- **the length:** 5 years.

## What the research found
1. **Intraday rules losing live: count days, not trades.**
   - All US shares move together on a given day, so 50 trades over 5 sessions are not 50
     independent results.
   - Ignoring correlation within a cluster (here, the day) biases standard errors downward
     (Petersen 2009, *RFS* 22(1), doi:10.1093/rfs/hhn053).
   - The live record has about 5 sessions since 11 Dec: too few to say "lost reliably" yet.
   - **The rule:** hide a live rule when its record has 10 or more sessions and t over sessions
     ≤ −2. This is the tests' "lost reliably" bar.
   - Hiding errs on the safe side: wrongly hiding a rule only means fewer signals.
2. **Gemini's lead: stop the model typing numbers.**
   - Models mis-copy and misattribute figures. The standard fix is delexicalisation: the model
     writes slot tokens and the program fills the exact values (Wen et al. 2015, EMNLP,
     doi:10.18653/v1/D15-1199).
   - A study of LLM financial-news summaries found template-copied figures removed made-up
     numbers.
3. **The holder band:** retest only on data after the choice (16 Dec 2026), never on the same
   history again.
4. **"Stagnant" penny shares:** the literature points both ways, so our own data decides.
   - **For excluding them:**
     - lottery-like shares underperform (Bali, Cakici & Whitelaw 2011, *JFE* 99(2));
     - industries that lagged tend to keep lagging (Moskowitz & Grinblatt 1999, *JF* 54(4),
       doi:10.1111/0022-1082.00146).
   - **Against:** 3–5-year losers later beat winners (De Bondt & Thaler 1985, *JF* 40(3)),
     though partly as a reward for risk.
   - **Existing data:** the penny rule's passing lists are tiny (NSE 6, US 1–5 shares), so the
     test must use every penny share.
   - **NSE coverage:** the daily files run from 2015, so 5-year look-backs work from 2021.
   - **US coverage:** prices are cached for only 5 years and need a 10-year pull.

## Steps

### 1. Live intraday rules judged on their own record (`crates/gm-api/src/intraday.rs`)
- `record()` adds per variant: sessions (distinct dates) and t over sessions.
- `lost()` returns true when the 60-day test lost reliably, or when the live record has
  `LIVE_MIN_SESSIONS` (10) sessions or more with t ≤ −2. Registered in CONSTANTS.md.
- **The Day trading screen** shows each record's sessions and verdict ("within chance so far" /
  "lost reliably live: hidden").
- **Tests:**
  - t over sessions on hand-built rows;
  - 12 losing sessions hide a rule;
  - 5 losing sessions don't.

### 2. The Brief's lead with slots (`crates/gm-api/src/brief.rs`)
- **What the model gets:** `moved_today` as tokens `{M1}…` mapped to "label: ±x.xx% today".
- **The prompt:** write moves only as tokens and never a digit (names like NIFTY 50, S&P 500 and
  Nasdaq 100 are allowed).
- **`fill_slots`:** replaces each token with its figure. An unknown token, or a typed digit,
  rejects the lead. `numbers_named` stays as a second guard, so a token used against the wrong
  market is still caught.
- **Rejected leads** are kept in the brief snapshot (`rejected`: the last 20, each with time,
  text and reason). The health row says how many of today's model leads passed.
- **Tests:**
  - tokens fill and pass;
  - a typed number is rejected;
  - an unknown token is rejected;
  - a misattributed token fails the named check;
  - at most 20 rejected leads are kept.

### 3. The band retest, written down now (`docs/plans/phase-0.34.md`, METHODOLOGY)
- `track_record_band` gets an optional scoring start; `bin/holder_band --since 2026-12-17`
  scores only later sessions (the warm-up still uses earlier history).
- The weekly validate workflow's Saturday job adds the table to the run summary. It doesn't fail
  the run.
- **The rule, fixed now:** after 120 or more NSE sessions after 16 Dec 2026 (around June 2027),
  switch to 20% only if it beats 30% on both median worst-fall saving and median Sharpe over that
  new period. Otherwise keep 30%.
- A ROADMAP row dated June 2027.

### 4. "Gone nowhere for 5 years": CHART-TO-QUANT §25, tested before it is used
- **Written down first** (the owner's idea, with the definitions fixed before any run):
  - **The share gone nowhere:** with 5 years of prices at the start date, its close is not above
    its close 5 years earlier.
  - **Its industry gone nowhere:** the median 5-year return of that industry's members with
    prices at the start date (Yahoo's industry, 5 or more members) is ≤ 0. With fewer members,
    unknown, and the share is kept.
  - **Excluded:** both. As a variant reported alongside, the share alone.
- **The test** (`bin/potential --stagnant`, reusing its caches):
  - **NSE:** every tradeable penny share (under ₹50, ₹10 lakh a day) at each 1 January,
    2021–2025, from the NSE daily files, followed 12 months (the last start to the latest day).
    Industry from Yahoo company profiles, cached in `target/potential/profiles`.
  - **US:** NYSE and NASDAQ penny shares with statements, at the existing starts (2024-07-01,
    2025-01-01), on 10-year Yahoo prices.
  - **Reported for excluded and kept:** count, median result, touched 2×, lost half or more.
  - **The NSE pooled difference** (excluded − kept, median 12-month result) with a t over the
    start years.
- **Decision rule, fixed now:**
  - **Apply** the exclusion to the penny list and the multibagger list if the excluded did worse
    than the kept in both NSE and the US: a lower median result and a higher share losing half.
  - **Otherwise** (as long-term reversal would predict), don't apply it; report the numbers to
    the owner, who decides.
- **If applied:**
  - `potential::check` gets a `stagnant` input and the reason "gone nowhere for 5 years, and so
    has its industry";
  - the multibagger rule (`penny::multibagger`) gets the same exclusion;
  - the live penny job (`penny.rs`) computes it from 5-year prices and the industry book
    (`company.rs` business book; US industries from the same profiles);
  - the Experimental cards and Explore's "Penny shares" view show the exclusion and its reason.
- **References:** R97 De Bondt & Thaler 1985, R98 Moskowitz & Grinblatt 1999, R99 Bali, Cakici &
  Whitelaw 2011. All checked.

### 5. Docs and housekeeping
- STATUS, METHODOLOGY, ROADMAP 0.34, HISTORY.
- REFERENCES R95 (Petersen 2009) to R99.
- Delete the stale `origin/0.33-momentum-words` ref.

## Order and PRs
1. **0.34-live-record:** step 1.
2. **0.34-brief-slots:** step 2.
3. **0.34-penny-stagnant:** step 4. §25 is committed first, then the test, then (only if it
   passes) the rule.
4. **0.34-band-retest:** step 3, with the docs.

Each goes through the gate, the merge chain, then the production smoke and `audit_live`.

## Verification
- **Unit and route tests** as listed; the full gate for each PR.
- **On production after deploy:**
  - `/api/v1/daytrading` records show sessions and t;
  - sampling the brief for a session: the share of model leads that pass rises, with rejected
    leads kept with their reasons;
  - if §25 passes, the penny and multibagger lists show exclusions with their reason.
- **The validate workflow's Saturday run** shows the post-choice band table.
- **Report:**
  - §25's numbers and verdict;
  - how many US rules are hidden after 10 sessions;
  - the lead pass rate;
  - the June 2027 band decision.
