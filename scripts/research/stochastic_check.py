"""Do stochastic models give better ranges and loss chances than past stretches? (Phase 0.12)

Each model forecasts the distribution of the log return over h sessions (1, 3, 5, 21, 63) from
data before the forecast date only; scored on NSE bhavcopy close-to-close returns (split-safe)
for today's NIFTY 50, 2016-2026, at non-overlapping dates from day 500.

Models:
  stretches  quantiles of every earlier h-session stretch (what the app shows today)
  gbm        Brownian motion with drift (normal, long-run volatility): Itô's dS/S = mu dt + sigma dW
  ewma       normal with today's EWMA volatility (RiskMetrics lambda 0.94)
  garch      GARCH(1,1) volatility forecast summed over the horizon. Its continuous-time limit is a
             stochastic-volatility diffusion (Nelson 1990), dv = kappa(theta - v)dt + xi v dW2: the
             same family as Heston, estimable on daily closes
  merton     Merton (1976) jump-diffusion dS/S = mu dt + sigma dW + (J - 1) dN, fitted by maximum
             likelihood; the h-session law is a Poisson mixture of normals
Scores: share of outcomes inside the 5-95% band (should be 0.90), mean pinball loss over the
5/25/50/75/95% quantiles (lower is better), and a Diebold-Mariano t of each model's pinball loss
against stretches (negative = better than stretches). Refits once a year on all earlier data.

Usage: .refenv/bin/python scripts/research/stochastic_check.py <dir with bhav.csv>
"""
import math, sys, warnings

import numpy as np
import pandas as pd
from scipy import optimize, stats

warnings.filterwarnings("ignore")
QS = np.array([0.05, 0.25, 0.5, 0.75, 0.95])
HORIZONS = [1, 3, 5, 21, 63]
WARM = 500

b = pd.read_csv(sys.argv[1] + "/bhav.csv", header=None, names=["date", "sym", "o", "h", "l", "c", "pc", "vol"])
b["date"] = pd.to_datetime(b["date"])
b = b.drop_duplicates(["date", "sym"])
for col in ("c", "pc"):
    b[col] = pd.to_numeric(b[col], errors="coerce")
b = b[(b.c > 0) & (b.pc > 0)]
cc = np.log(b.pivot(index="date", columns="sym", values="c") / b.pivot(index="date", columns="sym", values="pc"))
stocks = [s for s in cc.columns if s not in ("NIFTYBEES", "GOLDBEES")]


def pinball(qv, y):
    return np.mean([max(q * (y - v), (q - 1) * (y - v)) for q, v in zip(QS, qv)])


def garch_fit(r):
    r = r - r.mean()
    v0 = r.var()

    def nll(p):
        w, a, bb = p
        if w <= 0 or a < 0 or bb < 0 or a + bb >= 0.999:
            return 1e10
        v = np.empty(len(r)); v[0] = v0
        for t in range(1, len(r)):
            v[t] = w + a * r[t - 1] ** 2 + bb * v[t - 1]
        return 0.5 * np.sum(np.log(v) + r ** 2 / v)

    res = optimize.minimize(nll, [v0 * 0.05, 0.08, 0.9], method="Nelder-Mead", options={"maxiter": 400})
    return res.x


def garch_var_next(r, p):
    w, a, bb = p
    r = r - r.mean()
    v = r.var()
    for x in r:
        v = w + a * x * x + bb * v
    return v


def merton_fit(r):
    """MLE of daily mu, sigma, lambda, muJ, sJ; density = sum_k Pois(k; lam) N(mu + k muJ, s^2 + k sJ^2)."""
    def nll(p):
        mu, ls, ll, mj, lsj = p
        s, lam, sj = math.exp(ls), math.exp(ll), math.exp(lsj)
        dens = np.zeros(len(r))
        for k in range(6):
            dens += stats.poisson.pmf(k, lam) * stats.norm.pdf(r, mu + k * mj, math.sqrt(s * s + k * sj * sj))
        return -np.sum(np.log(dens + 1e-300))

    sd = r.std()
    res = optimize.minimize(nll, [r.mean(), math.log(sd * 0.8), math.log(0.05), 0.0, math.log(sd * 3)], method="Nelder-Mead", options={"maxiter": 800})
    mu, ls, ll, mj, lsj = res.x
    return mu, math.exp(ls), math.exp(ll), mj, math.exp(lsj)


def merton_quantiles(p, h):
    mu, s, lam, mj, sj = p
    ks = np.arange(0, 30)
    w = stats.poisson.pmf(ks, lam * h)
    means, sds = mu * h + ks * mj, np.sqrt(s * s * h + ks * sj * sj)
    grid = np.linspace(-1.5, 1.5, 6001)
    cdf = sum(wk * stats.norm.cdf(grid, m, sd_) for wk, m, sd_ in zip(w, means, sds))
    return np.interp(QS, cdf / cdf[-1], grid)


rows = {m: {h: [] for h in HORIZONS} for m in ("stretches", "gbm", "ewma", "garch", "merton")}
for si, s in enumerate(stocks):
    r = cc[s].dropna().values
    if len(r) < WARM + 300:
        continue
    cum = np.concatenate([[0], np.cumsum(r)])
    ew = np.empty(len(r) + 1); v = r[:60].var()
    for i, x in enumerate(r):
        ew[i] = v; v = 0.94 * v + 0.06 * x * x
    ew[len(r)] = v
    fits = {}
    for h in HORIZONS:
        for t in range(WARM, len(r) - h + 1, max(h, 5)):
            year = t // 250
            if year not in fits:
                fits[year] = (garch_fit(r[:t]), merton_fit(r[max(0, t - 1000):t]))
            gp, mp = fits[year]
            y = cum[t + h] - cum[t]
            past = np.sort(cum[h:t + 1] - cum[:t + 1 - h])
            qv_st = np.quantile(past, QS)
            mu, sd = r[:t].mean(), r[:t].std()
            qv_gbm = mu * h + stats.norm.ppf(QS) * sd * math.sqrt(h)
            qv_ew = mu * h + stats.norm.ppf(QS) * math.sqrt(ew[t] * h)
            # GARCH: sum of the variance forecasts over the horizon (mean-reverting to w/(1-a-b)).
            w_, a_, b_ = gp
            vbar = w_ / max(1 - a_ - b_, 1e-6)
            v1 = garch_var_next(r[:t], gp)
            tot = sum(vbar + (a_ + b_) ** k * (v1 - vbar) for k in range(h))
            qv_g = mu * h + stats.norm.ppf(QS) * math.sqrt(max(tot, 1e-12))
            qv_m = merton_quantiles(mp, h)
            for name, qv in (("stretches", qv_st), ("gbm", qv_gbm), ("ewma", qv_ew), ("garch", qv_g), ("merton", qv_m)):
                rows[name][h].append((qv[0] <= y <= qv[4], pinball(qv, y)))
    print(f"{si + 1}/{len(stocks)} {s}", file=sys.stderr)

print("Held = share inside the 5-95% band (target 0.90); loss = mean pinball (x1000, lower better);")
print("DM t = model vs stretches on pinball loss (negative = model better; |t| > 2 is a real difference)\n")
print(f"{'model':10} " + " | ".join(f"{h:>2}d held  loss   DM t" for h in HORIZONS))
for name in rows:
    cells = []
    for h in HORIZONS:
        a = np.array(rows[name][h], dtype=float)
        base = np.array(rows["stretches"][h], dtype=float)[:, 1]
        d = a[:, 1] - base
        t = d.mean() / (d.std() / math.sqrt(len(d))) if name != "stretches" and d.std() > 0 else 0.0
        cells.append(f"{a[:, 0].mean():.3f} {a[:, 1].mean() * 1000:6.2f} {t:+6.1f}")
    print(f"{name:10} " + " | ".join(cells))
print(f"\nforecasts per model and horizon: {[len(rows['stretches'][h]) for h in HORIZONS]}")
