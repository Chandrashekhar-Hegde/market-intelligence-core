# How the app talks

The app is read by people who don't trade for a living. Every sentence on a main screen has to make
sense to them on first reading. The same rules apply to the text we write in code (templates) and
to the instructions Gemini gets when it words an answer. Owner's rule, 30 Nov and 3 Dec 2026.

## Every number answers four questions

1. **What.** What happened, or what could happen, in rupees or percent.
   "₹10,000 could be anywhere from ₹9,728 to ₹10,229 tomorrow."
2. **Out of what.** What the percentage counts.
   "58% chance it ends higher in a month: 1,160 of 2,000 simulated futures did."
   Never a bare "58%", and never "58 in 100" (the owner found frequencies meaningless).
3. **How sure.** A plain range, never ±.
   - "Running the simulation again would give 56–60%."
   - "Checked on 117 past months it hadn't seen: the range held 88% of the time (the aim is 90%)."
   - When the sample is small, say so in words: "only 3 separate 3-year periods actually
     happened, so treat it as rough".
4. **So what.** What to do about it, or why nothing.
   "Trim to 85% of your usual amount: it is swinging 1.2× more than usual."

## Words

| Instead of | Say |
|---|---|
| volatility | how much it swings, swings about N% a year |
| regime | trend (uptrend, downtrend), calm or stormy |
| VaR / expected shortfall | the loss on the worst 1 day in 20 (use "the worst 5% of days") / the average loss on those days |
| quantile, percentile | "90% of futures end between …" |
| ± N points | "between A and B", "up to about N points either way" |
| p = 0.03, significant | "this could be luck" or "unlikely to be luck (checked on N periods)" |
| out of sample, walk-forward | "checked on past periods it hadn't seen" |
| drift | average growth |
| bootstrap | "replays real past days" |
| GARCH, EWMA, Brier, Diebold–Mariano, Kupiec | the method's name goes only in "How it works", with its formula and reference |

## Where technical names may appear

- **How it works** (`apps/desktop/src/guide.rs`) and **the numbers behind an answer**
  (`apps/desktop/src/numbers.rs`). These show formulas, method names and references, as
  "Show the real maths" requires.
- Everywhere else, the guard test `tokens::tests::main_screens_speak_plainly` fails on the
  jargon in the table above. `chances_are_percentages_not_frequencies` fails on "in 100".
- **Keep meaningful technical terms; remove unnecessary jargon** (owner, 10 Dec 2026). A term
  stays when the reader uses it: EBITDA, RSI, MACD, the 200-day average, index fund, SIP,
  momentum. Don't swap each one for an explanation. What goes is jargon that tells the reader
  nothing: internal labels, statistics such as a t-value in a sentence ("(t 2.9)"; say "in both
  halves of the decade" instead), "pooled", "point in time", "Bonferroni", "kernel", file names
  such as `bin/…`, and the same caveat repeated on every row. Statistics belong under "How this
  is worked out". The guard test bans these labels too.

## Sentences

- One idea per sentence. Aim for under 25 words.
- Lead with the answer, then the evidence, then the caveat.
- Say "we don't know" plainly when the evidence is thin; don't hide it in a statistic.
- The same thing gets the same word everywhere ("swings", not "volatility" here and "risk" there).

## Gemini

Gemini may word a section from its facts: the morning brief (`brief.rs`) and, through
`POST /api/v1/explain` (`explain.rs`), the "In plain words" box on Instrument. It
gets these rules in its instructions. The brief's lead has no numbers typed by the model: it
writes a token such as `{M1}` for each move, the app fills in "down 0.24%", and the filled lead
must still name the right market for each figure (`brief.rs::fill_slots`, `numbers_named`, 0.34).
A lead that passed keeps its tokens and is refilled with each refresh's moves (`refill`, 0.36).
Any other text it writes is thrown away if a number in it is not in the facts, and the template
is shown instead. To review every sentence at once, run `bin/wording_review.rs` (see AGENTS.md); it
only suggests, and a person applies what keeps the maths true. The template
follows these rules too, so the app reads well with no model at all.
