# Phase 0.21: news, rates and commodity moves change the action

## Why
On 4 Dec 2026 the RBI raised the repo rate by 0.5 points to 6%. Nifty Bank rose more than 1%, and
property, auto and cement shares fell up to 2%. The app's headlines had the story, but no share's
action changed:
- the desk's leans never fed advice;
- the company news vote had been silenced by the calibration fit, which found no kind of news that
  kept moving prices after the day;
- nothing tied a share to copper, crude or rates.

The owner asked for news to carry weight, for authoritative free sources, for Gemini to drive
decisions rather than summaries, and for headlines that open.

## Decision (owner, 5 Dec 2026): both ways
- Strong good news, or a favourable move in what a share follows, can make it Buy now.
- Bad news makes it Wait or Avoid.
- Every such change is labelled "Changed by today's news (no track record yet)", links to the
  story, and is recorded and scored.

## What shipped
1. **Headlines open their article.** The app keeps each story's URL, and a click opens it (a new
   tab on the web).
2. **New sources:** RBI press releases, SEBI, The Hindu markets and Indian Express markets.
3. **Desk assets:**
   - metal makers (Nifty Metal), copper, property (Nifty Realty) and carmakers (Nifty Auto);
   - inflation and metals rules;
   - an RBI hike points at property and carmakers, and banks are left to the model reader;
   - Gemini's prompt lists the new assets.
4. **Ties** (`analysis/exposure.rs`): each share's β to each news asset beyond its market, measured
   over two years. Assets that trade while India is closed are tied to the next session.
5. **One news stance per share** (`news_move.rs`), combining company news, market news through the
   ties, and moves since the last close. It is applied on Instrument, Today and Explore (every NSE
   listing), and `lean::decide` works both ways.
6. **Recorded and scored:** `news_flips.jsonl`, and `/calibration` → `news_flips`.

## Not done, and why
- **Google Finance:** it has no feed or API.
- **Financial Express and Business Today:** their feeds returned nothing on 5 Dec.
- **Moneycontrol:** its RSS is stale (2024); it stays reachable through a Google News search.
- **Explore's company news covers NIFTY 50 names only.** Matching every NSE legal name to headlines
  would give false matches; NSE's own filings feed is the better route and is next.
- **The world boards** (US, metals, FX lists) don't get the overlay yet: the desk is built around
  India.
