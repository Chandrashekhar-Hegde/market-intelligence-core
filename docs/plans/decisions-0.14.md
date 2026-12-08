# Decisions taken on 30 Nov 2026 (0.14)

The owner, 30 Nov 2026: *"Since it's for internal testing, I think accepting the risk and
continuing with getting the NSE files and everything is fine. We are not publishing it
anywhere. It's for our own personal use… clear out all P0/P1 issues, all the blocked ones that
require user input… Don't ask me for many inputs on anything. Take a decision."*

Each decision follows from the tool being **internal, single-user and not distributed**.
Revisit all of them if that ever changes.

| Issue | Decision | Why |
|---|---|---|
| NSE's Terms of Use | **Keep using NSE's archive files:** the daily bhavcopy, the full file with delivery, the listing file, and the RSS feeds of announcements, board meetings and corporate actions. Downloads stay polite: one file at a time, past files fetched once, feeds read at most once a minute in market hours. The website JSON API stays unused. | The owner accepted the risk for internal use. The terms clause is quoted in `docs/INTEGRATIONS.md`. |
| #89 authentication | **Keep the single shared access token.** | One user: accounts would protect nothing, and would need a database, an email sender or OAuth client, and sessions. |
| #90, #69 accounts | **Not planned** while the tool stays internal. | Follows #89. |
| #80 Postgres | **No database.** The Railway volume's JSON files are the store. | Every feature's state fits there: the NSE store with delivery, boards, funds, Today, the brief, and the news recording with announcements. A database would cost money monthly and hold nothing new. |
| #81, #109 GDELT | **Superseded** by the news recorder. | GDELT refuses Railway's IP. The recorder already reads 15 publisher and NSE feeds plus 3 Google News searches every minute in NSE hours (#199), with a 3-year backfill. |
| #83 India announcements | **NSE's own RSS feeds** (announcements, board meetings, corporate actions), built in #199. | Official, free, minutes old, and covered by the NSE decision above. |
| #121 Claude reader | **Keep Gemini.** Claude is a configuration change through Anthropic's OpenAI-compatible endpoint (`GM_LLM_*`) if a key is ever added. | Gemini is free, works, and read all 150 desk headlines on 30 Nov. The recorder can compare readers on data. (The Claude route is not verified without a key.) |
| #85 fundamentals source | **Yahoo's fundamentals time series.** This unblocks #86–#88. | Same provider and client as prices, free, covers India and the rest of the world, and needs no new account. |
| #68 broker ticks | **Not planned.** | Yahoo's NSE stream is about 2 s behind (measured 25 Nov), which is enough internally, and a broker feed needs the owner's account. |
| #18 broker holdings sync | **Not planned.** | It needs the owner's broker credentials. Pasting holdings (#91) gives the analysis without them. |
| #17, #70 parents | **Closed** once their P1 children were done. | The P2 children stay open on their own. |

## 8 Dec 2026 (0.26): company research
- **Yahoo's quoteSummary** (sector, officers, debt, growth, margins, holders, insider trades) is
  used with Yahoo's session cookie and crumb, like the fundamentals Yahoo already serves. It is
  cached a day per company.
- **NSE's corporate announcements RSS** is kept in full as it arrives (the same cached feed as
  the desk).
- **Not used:**
  - NSE's JSON API (shareholding pattern, SAST, pledge history): refused.
  - Screener and Trendlyne: their terms forbid automated use.
