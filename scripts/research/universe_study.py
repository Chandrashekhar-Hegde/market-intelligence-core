"""Can anything pick better stocks across the WHOLE NSE, not just the NIFTY 50? (Phase 0.12)

Data: NSE bhavcopy for every EQ-series listing, 2016-2026 (fetch_bhavcopy.py --all), so stocks
that were later delisted are included (no survivorship bias). Close-to-close returns use the
exchange's previous close, which NSE adjusts for splits and bonuses.

Each month-end, among stocks with 2+ years of history and a median daily traded value of at
least Rs 1 crore over the past year (so they can be bought and sold at a fair price), rank by:
  momentum   12-1 month return (Jegadeesh & Titman 1993)
  low_vol    lowest 1-year volatility (Blitz & van Vliet 2007; Frazzini & Pedersen 2014)
  small      lowest traded value, a size proxy (Banz 1981)
  reversal   lowest last-month return (Jegadeesh 1990)
Buy the top 30 equally next month, against buying every eligible stock equally. Costs per
month: turnover x 0.25% (delivery round trip), plus the DP charge (Rs 15.93 a stock sold) on a
Rs 1 lakh portfolio. Out of sample by construction (each ranking uses only past data); the
deflated Sharpe (Bailey & Lopez de Prado 2014) allows for the 4 factors tried.

Usage: .refenv/bin/python scripts/research/universe_study.py <dir with the --all bhav.csv>
"""
import math, sys, warnings

import numpy as np
import pandas as pd
from scipy import stats

warnings.filterwarnings("ignore")
D = sys.argv[1]
TOP, MIN_VALUE, COST, DP, PORT = 30, 1e7, 0.0025, 15.93, 1e5

b = pd.read_csv(f"{D}/bhav.csv", header=None, names=["date", "sym", "o", "h", "l", "c", "pc", "vol"],
                dtype={"sym": str}, low_memory=False)
b["date"] = pd.to_datetime(b["date"])
for col in ("c", "pc", "vol"):
    b[col] = pd.to_numeric(b[col], errors="coerce")
b = b.dropna(subset=["c", "pc"]).drop_duplicates(["date", "sym"])
b = b[(b.c > 0) & (b.pc > 0)]
b["r"] = np.log(b.c / b.pc)
b["value"] = b.c * b.vol
r = b.pivot(index="date", columns="sym", values="r")
value = b.pivot(index="date", columns="sym", values="value")
print(f"{r.shape[1]} listings, {r.shape[0]} trading days", file=sys.stderr)

# Drop impossible daily moves (bad prints / unadjusted actions): beyond a halving or doubling.
r = r.where(r.abs() < math.log(2))
month_ends = r.groupby(r.index.to_period("M")).apply(lambda x: x.index[-1]).values
cum = r.fillna(0).cumsum()
obs = r.notna().cumsum()

results = {k: [] for k in ("momentum", "low_vol", "small", "reversal", "all")}
prev = {k: set() for k in results}
for i in range(13, len(month_ends) - 1):
    t, nxt = month_ends[i], month_ends[i + 1]
    hist = obs.loc[t]
    liquid = value.loc[:t].tail(250).median()
    elig = hist[(hist >= 500)].index.intersection(liquid[liquid >= MIN_VALUE].index)
    if len(elig) < 100:
        continue
    t12, t1 = month_ends[i - 12], month_ends[i - 1]
    mom = (cum.loc[t1, elig] - cum.loc[t12, elig])
    vol = r.loc[:t, elig].tail(250).std()
    rev = cum.loc[t, elig] - cum.loc[t1, elig]
    size = liquid[elig]
    fwd = (cum.loc[nxt, elig] - cum.loc[t, elig]).dropna()
    picks = {
        "momentum": mom.nlargest(TOP).index,
        "low_vol": vol.nsmallest(TOP).index,
        "small": size.nsmallest(TOP).index,
        "reversal": rev.nsmallest(TOP).index,
        "all": fwd.index,
    }
    for k, idx in picks.items():
        idx = [s for s in idx if s in fwd.index]
        gross = np.mean(np.expm1(fwd[idx])) if idx else 0.0
        turnover = 1 - len(prev[k] & set(idx)) / max(len(idx), 1)
        sold = len(prev[k] - set(idx))
        net = gross - turnover * COST - sold * DP / PORT if k != "all" else gross
        prev[k] = set(idx)
        results[k].append((pd.Timestamp(nxt), net))

base = pd.Series(dict(results["all"]))
print(f"Monthly, {base.index[0]:%b %Y} to {base.index[-1]:%b %Y} ({len(base)} months); 'all' = every eligible stock, equal weight, no costs\n")
print(f"{'portfolio':10} {'net/month':>10} {'vs all':>8} {'t':>6} {'Sharpe':>7} {'worst month':>12} {'deflated P':>11}")
srs = {}
for k in ("momentum", "low_vol", "small", "reversal"):
    s = pd.Series(dict(results[k]))
    ex = (s - base).dropna()
    srs[k] = ex.mean() / ex.std() if ex.std() > 0 else 0.0
for k in ("momentum", "low_vol", "small", "reversal", "all"):
    s = pd.Series(dict(results[k]))
    ex = (s - base).dropna()
    t = ex.mean() / (ex.std() / math.sqrt(len(ex))) if k != "all" and ex.std() > 0 else 0.0
    sharpe = s.mean() / s.std() * math.sqrt(12)
    dsr = ""
    if k != "all":
        sr, n = srs[k], len(ex)
        var_sr = np.var(list(srs.values()))
        emc = 0.5772156649
        sr0 = math.sqrt(max(var_sr, 1e-12)) * ((1 - emc) * stats.norm.ppf(1 - 1 / 4) + emc * stats.norm.ppf(1 - 1 / (4 * math.e)))
        sk, ku = stats.skew(ex), stats.kurtosis(ex, fisher=False)
        dsr = f"{stats.norm.cdf((sr - sr0) * math.sqrt(n - 1) / math.sqrt(1 - sk * sr + (ku - 1) / 4 * sr * sr)):.2f}"
    print(f"{k:10} {s.mean()*100:+9.2f}% {ex.mean()*100 if k != 'all' else 0:+7.2f}% {t:+6.1f} {sharpe:7.2f} {s.min()*100:+11.1f}% {dsr:>11}")
print("\nBy year, net % a month above 'all':")
for k in ("momentum", "low_vol", "small", "reversal"):
    s = (pd.Series(dict(results[k])) - base).dropna()
    by = s.groupby(s.index.year).mean() * 100
    print(f"  {k:9} " + "  ".join(f"{y}:{v:+.1f}" for y, v in by.items()))
