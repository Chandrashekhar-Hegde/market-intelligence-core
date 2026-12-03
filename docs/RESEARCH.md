# Research behind the app: what the field has found since 2021, and what we do with it

Written on 30 Nov 2026 after the owner asked: *"Where are the actual formulas… references? What
is the latest kind of research in finance that you actually follow… after 2021 or 2022?"*

Each entry gives the source with its DOI or arXiv number, what it found, and what the app
**adopts**, **tests** or **rejects**, and why.
- **How the sources were read:** at the level of the abstract and the authors' own summary
  (marked *abstract*) unless marked *full text*. A claim here never goes beyond what that level
  supports.
- **Numbering:** sources are numbered in [REFERENCES.md](REFERENCES.md), and the code cites them
  as `[R12]`.

## 1. Regimes: is the market bull or bear, calm or stormy?

| Work | Finding | Use here |
|---|---|---|
| Hamilton 1989, *Econometrica* 57(2) [R1] | The two-state Markov-switching model of growth regimes. | The benchmark regime model. |
| Nystrup, Lindström & Madsen 2020, *Expert Systems with Applications* 150, 113307, doi:10.1016/j.eswa.2020.113307 [R2] *abstract* | An HMM, when misspecified, switches unrealistically fast. Penalising each jump between states gives persistent states, and the estimate is robust to the wrong conditional distribution. | **Adopt** as the regime model's estimator: jump penalty λ. |
| Shu, Yu & Mulvey 2024, *J. Asset Management* 25(5), doi:10.1057/s41260-024-00376-x; arXiv 2402.05272 [R3] *abstract* | Out of sample on US, German and Japanese indices (1990–2023), after costs and delays, the jump model cut volatility and drawdown and raised the Sharpe ratio compared with an HMM and with buy-and-hold. λ is chosen by time-series cross-validation. | **Adopt and test** on NIFTY and the NSE store. It is used only where it beats the unconditional forecast out of sample (#174 rule). |

**Formula** (statistical jump model, [R2]):

$$\min_{\theta, s}\ \sum_{t=1}^{T} \lVert x_t - \theta_{s_t} \rVert^2 + \lambda \sum_{t=2}^{T} \mathbf{1}[s_t \ne s_{t-1}]$$

- $x_t$ are features known on day $t$: the return, the downside deviation, and the trend against
  the 200-day average.
- $s_t \in \{\text{bull}, \text{bear}\}$.
- Solved by alternating dynamic programming (over $s$) with cluster means (over $\theta$).

## 2. Trend: does today's direction carry on?

| Work | Finding | Use here |
|---|---|---|
| Moskowitz, Ooi & Pedersen 2012, *JFE* 104(2) [R4] | Time-series momentum: an asset's past 12-month return predicts its next month, across 58 futures. | The claim to test. |
| Huang, Li, Wang & Zhou 2020, *JFE* 135(3) 774–794, doi:10.1016/j.jfineco.2019.08.004 [R5] *abstract* | Asset by asset, there is little evidence in or out of sample. The pooled t-statistic fails bootstrap critical values, and a strategy on historical means does about as well. | **Expect little; test anyway.** Our NIFTY 50 finding (0.6: the 200-day trend is insignificant) agrees, and it is re-run under the same harness in 0.14. |
| Jensen, Kelly & Pedersen 2023, *JF* 78(5) 2465–2518, doi:10.1111/jofi.13249 [R6] *abstract* | Most of 153 equity factors replicate out of sample across 93 countries. They cluster into 13 themes, momentum among them. | **Supports** the cross-sectional momentum lean. It is still shown only with its own measured record: 63% on NSE, not proven. |

## 3. How complex should a model be?

| Work | Finding | Use here |
|---|---|---|
| Kelly, Malamud & Zhou 2024, *JF* 79(1) 459–503 [R7] *abstract* | Heavily over-parameterised (ridgeless) models predict returns better ("virtue of complexity"). | — |
| Nagel 2025, BFI WP 2025-104 [R8] *abstract* | The gain is mostly an average of recent returns. It imposes momentum even on data built to reverse. | **Reject** complexity for its own sake. Every model must beat a simple baseline out of sample (Principle 2). |
| Gu, Kelly & Xiu 2020, *RFS* 33(5) [R9] | Trees and neural nets help on the US cross-section, but the out-of-sample R² for single stocks is below 1% a month. | Context: even the best ML return forecasts are weak. |

## 4. Foundation models for time series (Chronos, TimesFM, Moirai, Kronos)

| Work | Finding | Use here |
|---|---|---|
| Rahimikia, Ni & Wang 2025, arXiv 2511.18578 [R10] *abstract* | Off-the-shelf models give negative out-of-sample R² on daily excess returns (Chronos about −1.4%, TimesFM about −2.8%). Models pre-trained on financial data do better. | **Reject** for return forecasts. |
| Preregistered evaluation on index futures, arXiv 2611.12141 (2026) [R11] *abstract* | No reliable gain over simple benchmarks. | Same. |

## 5. Calibrated ranges: does a 90% band hold 90%?

| Work | Finding | Use here |
|---|---|---|
| Gibbs & Candès 2021, *NeurIPS* (adaptive conformal inference) [R12] | An online update of the miss rate gives long-run coverage at the target, even when the data shift: $\alpha_{t+1} = \alpha_t + \gamma(\alpha - \mathrm{err}_t)$. | **Adopt.** The fan's bands are corrected by each instrument's own past misses at that period. This fixes the "too narrow" results already shown for NIFTY and GOLDBEES. |
| Zaffran et al. 2022, *ICML*, arXiv 2202.07282 [R13] *abstract* | ACI works for dependent time series, and they show how to set γ. | How γ is chosen. |
| Angelopoulos et al. 2024 (conformal risk control) [R14] | Controls an expected loss, not just coverage. | Later, for the planner's loss limit. |
| Aich, Aich & Jain 2025, arXiv 2507.05470 [R15] *abstract* | Temporal conformal prediction for VaR on the S&P 500, Bitcoin and gold. Plain quantile regression under-covers; the adaptive layer restores coverage and widens in the March 2020 crash. | The same pattern we see. Supports adopting [R12]. |

## 6. Volatility now, not the ten-year average

| Work | Finding | Use here |
|---|---|---|
| Bollerslev 1986 [R16]; Barone-Adesi, Giannopoulos & Vosper 1999, *J. Futures Markets* 19(5) [R17] | GARCH, and filtered historical simulation: resample the standardised past, then rescale it by today's volatility. | **Adopt FHS** for the futures (0.14). |
| Brandolini & Colucci, *J. Risk Model Validation* [R18] *abstract*; Tian 2025, arXiv 2505.05646 [R19] *abstract* | The filtered bootstrap passes conditional-coverage VaR backtests on equity and commodity indices, where plain historical simulation fails. | Supports FHS. We confirm it on our own walk-forward (Kupiec and Christoffersen). |
| Audrino & Chassot 2024, arXiv 2406.08041 [R20] *abstract*; Christensen, Siggaard & Veliyev 2023 [R21] *abstract* | HAR is "hard to beat" on 1,445 stocks with realised volatility and the VIX; ML wins only with richer inputs. | We have daily bars, not intraday realised volatility, so GARCH-t and FHS stay. |

## 7. Reading news with a language model

| Work | Finding | Use here |
|---|---|---|
| Lopez-Lira & Tang 2023, arXiv 2304.07619 [R22] *abstract* | ChatGPT's good/bad/neutral reading of headlines correlates with next-day returns, beating vendor sentiment. Smaller models (GPT-1, GPT-2, BERT) can't. Accuracy per headline was about 51%; the signal is in aggregate. | Matches our 0.9 study: news moves prices on the day. Ours found nothing after the day on the NIFTY 50. |
| Glasserman & Lin 2023, arXiv 2309.17322 [R23] *abstract* | Two biases: look-ahead (the model knows what followed) and *distraction* (what the model knows about a company spoils its reading of the headline). Distraction is negative and strongest for large firms. | **Adopt and test:** Gemini reads each headline with the company name masked, compared with unmasked on the recorder's set. |

## 8. India: who loses, and how prices get rigged

| Work | Finding | Use here |
|---|---|---|
| SEBI, F&O studies, FY25 (Jul 2025) and FY26 [R24] *news reports of SEBI's study; the primary PDF is to be checked* | About 91% of individual traders lost money in FY25, with net losses of about ₹1.06–1.12 lakh crore after costs. About 9 in 10 lost in FY26 (₹91,685 crore). | Why the app never sells day-trading or options calls. |
| Chari & Inamdar 2021, NSE–NYU Stern white paper on surveillance (STASM) [R25] *abstract* | The delivery share measures speculation: a lower delivered share means more speculative trading. The classic manipulation footprint is a price spike, high volatility, a volume surge, short continuation and long reversal. | **Basis** of the warnings' low-delivery and spike detectors (#174). |
| Rajvanshi & Paul 2022, *Managerial Finance*, doi:10.1108/MF-08-2021-0374 [R26] *abstract*; IIM Calcutta WP 863 [R27] | Volume and delivery percentage rise before NSE bulk deals (2010–2019), which is evidence of front-running. | Supports watching delivery with volume. |
| SEBI order, 2026: social-media pump of 82 SME stocks [R28] *reported; check the order on sebi.gov.in* | Tips spread on Telegram, WhatsApp and X; operators sold into the retail buying. | What "Manipulation risk" in thin shares is aimed at. |

## 9. Saying chances so people understand them

| Work | Finding | Use here |
|---|---|---|
| Gigerenzer 2011 (BMJ) [R29]; Spiegelhalter 2017, *Annual Review of Statistics* [R30] | Natural frequencies ("10 in 100") help many readers, but the best format depends on the audience. | The owner found "61 in 100" meaningless, so the app now says **percentages with what they count**: "58% chance it ends above today's price (1,160 of 2,000 simulated futures did)". |

## 10. What this changes in 0.14

1. **Futures:**
   - FHS, so stormy days give wide fans [R17];
   - conformal correction of the bands [R12, R13];
   - the regime named, by a jump model [R2, R3], moving the centre only where it beats ignoring it out of sample [R5].
2. **Wording:** percentages everywhere [R29, R30].
3. **The news reader:** a masked-name test [R23].
4. **Warnings:** grounded in NSE's own surveillance research [R25, R26].
5. **Rejected, with the reason recorded:** foundation models for returns [R10, R11] and complexity for its own sake [R8].

## 11. Chart patterns, tested by computer (0.16)

The partner trades a chart setup (a base, a tight right side, a breakout). Testing it follows
three lines of work:
- Lo, Mamaysky & Wang (2000), *Journal of Finance* 55(4), 1705–1765,
  doi:10.1111/0022-1082.00265, turned chart patterns into kernel-smoothed rules a computer can
  find, and found some carry a little information about the next day's distribution on US stocks.
- Bailey & López de Prado (2014), *Journal of Portfolio Management* 40(5), 94–107,
  doi:10.3905/jpm.2014.40.5.094: after many rules and exits are tried, the best one's Sharpe
  ratio must clear the maximum expected from luck (the deflated Sharpe ratio).
- Moreira & Muir (2017), *Journal of Finance* 72(4), 1611–1644, doi:10.1111/jofi.12513: cutting
  exposure when volatility is high improves risk-adjusted returns. This is what the 10 EMA market
  filter does on NIFTY: volatility is 35% higher below it, while forward returns are the same.

Our NSE test is in METHODOLOGY ("The partner's 5-Star Setup"). The translation of each idea into
maths is in CHART-TO-QUANT.md.
