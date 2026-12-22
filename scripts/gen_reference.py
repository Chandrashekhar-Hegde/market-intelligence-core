"""Reference outputs for the Rust analysis engine, computed with established libraries.

    uv venv .refenv && VIRTUAL_ENV=.refenv uv pip install numpy scipy statsmodels arch pandas scikit-learn
    .refenv/bin/python scripts/gen_reference.py

Reads crates/gm-domain/tests/fixtures/*_5y.csv (real adjusted closes) and writes
crates/gm-domain/tests/fixtures/reference.json. Rust tests (gm-domain analysis::tests) assert
the engine matches within stated tolerances. Re-run only when fixtures or definitions change.
"""

import json
import math
from pathlib import Path

import numpy as np
import pandas as pd
from arch import arch_model
from arch.unitroot import VarianceRatio
from scipy import stats
from statsmodels.regression.linear_model import OLS
from statsmodels.stats.diagnostic import acorr_ljungbox
from statsmodels.tsa.stattools import adfuller

FIXTURES = Path(__file__).resolve().parents[1] / "crates/gm-domain/tests/fixtures"


def load(name):
    df = pd.read_csv(FIXTURES / f"{name}_5y.csv", parse_dates=["date"])
    return df.set_index("date")["adj_close"]


def hill(r):
    losses = np.sort(-r[r < 0])[::-1]
    k = max(10, round(len(r) * 0.05))
    xi = np.mean(np.log(losses[:k] / losses[k]))
    return 1 / xi, k


def t_var_es(level, mu, sigma, nu):
    a = 1 - level
    s = math.sqrt((nu - 2) / nu)
    q = stats.t.ppf(a, nu)
    r_var = mu + sigma * s * q
    # ES by numerical integration of the tail, independent of the closed form used in Rust.
    tail_mean = stats.t.expect(lambda x: x, args=(nu,), ub=q, conditional=True)
    r_es = mu + sigma * s * tail_mean
    return 1 - math.exp(r_var), 1 - math.exp(r_es)


def reference(name):
    prices = load(name)
    logp = np.log(prices.to_numpy())
    r = np.diff(logp)
    n = len(r)
    years = (prices.index[-1] - prices.index[0]).days / 365.25
    ppy = n / years
    out = {"n_returns": n, "periods_per_year": ppy}

    from arch.bootstrap import optimal_block_length
    out["block_length_sq"] = float(optimal_block_length(r**2)["stationary"].iloc[0])
    out["mean_daily"] = r.mean()
    out["vol_daily"] = r.std(ddof=1)
    out["skewness"] = stats.skew(r)
    out["excess_kurtosis"] = stats.kurtosis(r)
    jb = stats.jarque_bera(r)
    out["jarque_bera"] = [jb.statistic, jb.pvalue]
    out["hill_tail_index"], out["hill_k"] = hill(r)

    lb = acorr_ljungbox(r, lags=[10])
    lb2 = acorr_ljungbox(r**2, lags=[10])
    out["ljung_box"] = [float(lb["lb_stat"].iloc[0]), float(lb["lb_pvalue"].iloc[0])]
    out["ljung_box_squared"] = [float(lb2["lb_stat"].iloc[0]), float(lb2["lb_pvalue"].iloc[0])]

    out["variance_ratio"] = {}
    for q in (2, 5, 10):
        vr = VarianceRatio(logp, lags=q, trend="c", debiased=True, robust=True, overlap=True)
        out["variance_ratio"][str(q)] = [vr.vr, vr.stat, vr.pvalue]

    lags = int(12 * (len(logp) / 100) ** 0.25)
    adf = adfuller(logp, maxlag=lags, regression="c", autolag=None)
    out["adf"] = {"stat": adf[0], "nobs": adf[3], "crit": [adf[4]["1%"], adf[4]["5%"], adf[4]["10%"]], "lags": lags}

    e = (r - r.mean()) * 100
    fit = arch_model(e, mean="Zero", vol="GARCH", p=1, q=1, dist="t").fit(disp="off")
    out["garch"] = {
        "omega": fit.params["omega"] / 1e4,
        "alpha": fit.params["alpha[1]"],
        "beta": fit.params["beta[1]"],
        "nu": fit.params["nu"],
        # loglik of the unscaled data
        "loglik": fit.loglikelihood + n * math.log(100),
    }

    var = r.var(ddof=1)
    for x in r - r.mean():
        var = 0.94 * var + 0.06 * x * x
    out["ewma_annual"] = math.sqrt(var * ppy)

    losses = 1 - np.exp(r)
    out["historical"] = {}
    for level in (0.95, 0.99):
        v = np.quantile(losses, level)
        out["historical"][str(level)] = [v, losses[losses >= v].mean()]
    kurt = stats.kurtosis(r)
    nu_mm = 4 + 6 / kurt if kurt > 0 else 1e6
    out["student_t"] = {str(l): t_var_es(l, r.mean(), r.std(ddof=1), nu_mm) for l in (0.95, 0.99)}

    p = prices.to_numpy()
    dd = 1 - p / np.maximum.accumulate(p)
    out["max_drawdown"] = float(dd.max())
    out["sharpe"] = r.mean() / r.std(ddof=1) * math.sqrt(ppy)
    return out


def beta(asset, bench):
    a, b = load(asset), load(bench)
    df = pd.concat([a, b], axis=1, join="inner").dropna()
    rets = np.log(df).diff().dropna()
    fit = OLS(rets.iloc[:, 0].to_numpy(), np.column_stack([np.ones(len(rets)), rets.iloc[:, 1].to_numpy()])).fit()
    return {"n_common_days": len(df), "alpha_daily": fit.params[0], "beta": fit.params[1],
            "beta_se": fit.bse[1], "alpha_se_daily": fit.bse[0], "r_squared": fit.rsquared}


def compare_reference(names):
    from sklearn.covariance import ledoit_wolf
    from statsmodels.tsa.stattools import coint

    frames = [load(n).rename(n) for n in names]
    px = pd.concat(frames, axis=1, join="inner").dropna()
    logp = np.log(px)
    r = logp.diff().dropna()
    iso = px.index.isocalendar()
    week_last = logp.groupby([iso.year, iso.week]).tail(1)
    w = week_last.diff().dropna()
    out = {
        "n_common_days": len(px),
        "n_weekly": len(w),
        "pearson_daily": r.corr().to_numpy().tolist(),
        "spearman_daily": r.corr(method="spearman").to_numpy().tolist(),
        "pearson_weekly": w.corr().to_numpy().tolist(),
    }
    shrunk, shrinkage = ledoit_wolf(r.to_numpy())
    out["ledoit_wolf_shrinkage"] = float(shrinkage)
    out["ledoit_wolf_cov"] = shrunk.tolist()
    eig = np.sort(np.linalg.eigvalsh(r.corr().to_numpy()))[::-1]
    out["pca_explained"] = (eig / eig.sum()).tolist()
    lags = int(12 * (len(px) / 100) ** 0.25)
    pairs = {}
    for i, a in enumerate(names):
        for b in names[i + 1:]:
            res = {}
            for dep, reg in ((a, b), (b, a)):
                stat, _, crit = coint(logp[dep], logp[reg], trend="c", maxlag=lags, autolag=None)
                X = np.column_stack([np.ones(len(logp)), logp[reg].to_numpy()])
                beta = np.linalg.lstsq(X, logp[dep].to_numpy(), rcond=None)[0]
                resid = logp[dep].to_numpy() - X @ beta
                ds = np.diff(resid)
                phi = np.linalg.lstsq(np.column_stack([np.ones(len(ds)), resid[:-1]]), ds, rcond=None)[0][1]
                half = -math.log(2) / math.log(1 + phi) if -1 < phi < 0 else None
                res[f"{dep}~{reg}"] = {"stat": stat, "crit": list(crit), "hedge": beta[1], "half_life": half}
            pairs[f"{a}|{b}"] = res
    out["pairs"] = pairs
    years = (px.index[-1] - px.index[0]).days / 365.25
    out["performance"] = {
        n: {
            "total_return": px[n].iloc[-1] / px[n].iloc[0] - 1,
            "annual_return": (px[n].iloc[-1] / px[n].iloc[0]) ** (1 / years) - 1,
            "sharpe": r[n].mean() / r[n].std(ddof=1) * math.sqrt(len(r) / years),
        }
        for n in names
    }
    return out


def signals_reference():
    """Trading rules and their walk-forward tests (analysis/signals.rs) on AAPL closes, with a
    deterministic synthetic volume series (the fixtures carry closes only)."""
    from statsmodels.stats.multitest import multipletests
    from statsmodels.stats.proportion import proportion_confint

    c = load("aapl").to_numpy()
    n = len(c)
    i = np.arange(n)
    vol = 1e6 * (1 + 0.5 * np.sin(i / 7)) + 1e5 * (i % 13)
    nan = np.full(n, np.nan)

    pos = {}
    sma = pd.Series(c).rolling(200).mean().to_numpy()
    pos["trend_200d"] = np.where(np.isnan(sma), np.nan, np.where(c > sma, 1.0, -1.0))
    mom = nan.copy()
    mom[252:] = np.where(np.log(c[231 : n - 21] / c[: n - 252]) > 0, 1.0, -1.0)
    pos["momentum_12_1"] = mom

    def trailing_rank(x, t):
        return np.mean(x[t - 252 : t] < x[t])

    r5 = np.zeros(n)
    r5[5:] = np.log(c[5:] / c[:-5])
    rev = nan.copy()
    for t in range(257, n):
        k = trailing_rank(r5, t)
        rev[t] = 1.0 if k < 0.1 else (-1.0 if k >= 0.9 else 0.0)
    pos["reversal_5d"] = rev

    # Wilder RSI as an exponential average (alpha 1/14) seeded with the simple mean.
    d = np.diff(c)
    def wilder(x):
        seeded = np.r_[np.full(14, np.nan), x[:14].mean(), x[14:]]
        return pd.Series(seeded).ewm(alpha=1 / 14, adjust=False, ignore_na=True).mean().to_numpy()
    g, l = wilder(np.clip(d, 0, None)), wilder(np.clip(-d, 0, None))
    rsi = np.where(l == 0, 100.0, 100 - 100 / (1 + g / np.where(l == 0, 1, l)))
    pos["rsi_14"] = np.where(np.isnan(rsi), np.nan, np.where(rsi < 30, 1.0, np.where(rsi > 70, -1.0, 0.0)))

    spike = nan.copy()
    for t in range(252, n):
        spike[t] = 1.0 if trailing_rank(vol, t) >= 0.9 else 0.0
    pos["volume_spike"] = spike
    obv = np.r_[0.0, np.cumsum(np.sign(d) * vol[1:])]
    pr = nan.copy()
    pr[20:] = np.where(obv[20:] > obv[:-20], 1.0, -1.0)
    pos["pressure_obv"] = pr

    tests = []
    for name, p in pos.items():
        for h in (1, 2, 3, 5, 10, 21, 63):
            days = [t for t in range(n - h) if not np.isnan(p[t])]
            x = p[days]
            y = np.log(c[np.array(days) + h] / c[days])
            active = int(np.sum(x != 0))
            if len(x) < 2 * h + 10 or active == 0:
                continue
            fit = OLS(y, np.column_stack([np.ones(len(x)), x])).fit(
                cov_type="HAC", cov_kwds={"maxlags": h - 1, "kernel": "uniform", "use_correction": False}
            )
            n_ind = active // h
            hits = calls = 0
            nxt = 0
            for k, t in enumerate(days):
                if t < nxt or x[k] == 0 or y[k] == 0:
                    continue
                calls += 1
                hits += (x[k] > 0) == (y[k] > 0)
                nxt = t + h
            half = len(x) // 2
            slope = lambda a, b: OLS(b, np.column_stack([np.ones(len(a)), a])).fit().params[1]
            lo, hi = proportion_confint(hits, calls, alpha=0.05, method="wilson")
            tests.append({
                "signal": name, "h": h, "n_obs": len(x), "n_independent": n_ind,
                "effect": fit.params[1], "t_stat": fit.tvalues[1],
                "p_value": float(stats.t.sf(fit.tvalues[1], max(n_ind, 2) - 1)),
                "first_half": slope(x[:half], y[:half]), "second_half": slope(x[half:], y[half:]),
                "hit_rate": hits / calls, "hit_n": calls, "hit_low": lo, "hit_high": hi,
            })
    holm = multipletests([t["p_value"] for t in tests], method="holm")[1]
    for t, ph in zip(tests, holm):
        t["p_holm"] = float(ph)
    return {"rsi_last": float(rsi[-1]), "rsi_20": float(rsi[20]), "obv_last": float(obv[-1]),
            "positions_today": {k: float(v[-1]) for k, v in pos.items()}, "tests": tests}


def portfolio_reference():
    """Portfolio risk of 500 in Apple, 300 in the S&P 500 and 200 in NIFTY on their shared days:
    fixed weights, daily simple returns; historical VaR/ES; Ledoit-Wolf volatility and Euler
    shares; first principal component of the sample correlation."""
    from sklearn.covariance import ledoit_wolf
    names, values = ["aapl", "gspc", "nsei"], np.array([500.0, 300.0, 200.0])
    px = pd.concat([load(n) for n in names], axis=1, join="inner").dropna()
    r = np.log(px).diff().dropna().to_numpy()
    w = values / values.sum()
    port_log = np.log1p(np.expm1(r) @ w)
    losses = 1 - np.exp(port_log)
    var_es = {}
    for level in (0.95, 0.99):
        v = np.quantile(losses, level)
        var_es[str(level)] = [v, losses[losses >= v].mean()]
    cov, shrinkage = ledoit_wolf(r)
    sw = cov @ w
    var_p = w @ sw
    eig = np.sort(np.linalg.eigvalsh(np.corrcoef(r.T)))[::-1]
    return {"values": values.tolist(), "n_common_days": len(px), "historical": var_es,
            "vol_annual": float(np.sqrt(var_p * 252)), "vol_annual_history": float(port_log.std(ddof=1) * np.sqrt(252)),
            "risk_share": (w * sw / var_p).tolist(), "shrinkage": float(shrinkage),
            "first_factor_share": float(eig[0] / eig.sum())}

def event_study_reference():
    """Market-model event study (MacKinlay 1997) on Apple against the S&P 500 at fixed event
    indices: alpha and beta on [-250, -30], CAR per window with Var = 1'sigma2(I + X*(X'X)^-1X*')1,
    and the cross-sectional t over the events."""
    a, b = load("aapl"), load("gspc")
    df = pd.concat([a, b], axis=1, join="inner").dropna()
    rets = np.log(df).diff().dropna()
    s, m = rets.iloc[:, 0].to_numpy(), rets.iloc[:, 1].to_numpy()
    events, windows = [400, 700, 1000], [(-1, 1), (0, 5), (0, 20)]
    out = {"events": events, "windows": windows, "n_returns": len(s), "per_event": []}
    cars = {w: [] for w in windows}
    for e in events:
        est = slice(e - 250, e - 30 + 1)
        X = np.column_stack([np.ones(est.stop - est.start), m[est]])
        fit = OLS(s[est], X).fit()
        sigma2 = fit.ssr / (len(X) - 2)
        xtx_inv = np.linalg.inv(X.T @ X)
        row = {"event": e, "alpha": fit.params[0], "beta": fit.params[1], "alpha_se": fit.bse[0],
               "beta_se": fit.bse[1], "sigma2": sigma2, "cars": []}
        for (lo, hi) in windows:
            idx = np.arange(e + lo, e + hi + 1)
            Xs = np.column_stack([np.ones(len(idx)), m[idx]])
            ar = s[idx] - Xs @ fit.params
            V = sigma2 * (np.eye(len(idx)) + Xs @ xtx_inv @ Xs.T)
            car, se = ar.sum(), np.sqrt(np.ones(len(idx)) @ V @ np.ones(len(idx)))
            row["cars"].append({"from": lo, "to": hi, "car": car, "se": se, "t": car / se,
                                "p": 2 * stats.norm.sf(abs(car / se))})
            cars[(lo, hi)].append(car)
        out["per_event"].append(row)
    out["cross_section"] = []
    for (lo, hi), c in cars.items():
        c = np.array(c)
        t = c.mean() / (c.std(ddof=1) / np.sqrt(len(c)))
        out["cross_section"].append({"from": lo, "to": hi, "mean": c.mean(), "t": t,
                                     "p": 2 * stats.t.sf(abs(t), len(c) - 1)})
    return out


DFA_SCALES = [10, 14, 20, 28, 40, 57, 80, 113, 160]  # gm_domain::analysis::diffusion


def physics_reference():
    """0.19: the physics estimators, from independent implementations (nolds for DFA)."""
    import nolds
    out = {}
    for name in ("aapl", "gspc", "nsei"):
        r = np.diff(np.log(load(name).to_numpy()))
        scales = [m for m in DFA_SCALES if m * 10 <= len(r)]
        dfa = lambda x: float(nolds.dfa(x, nvals=scales, overlap=False, order=1, fit_exp="poly"))
        out[name] = {"dfa_returns": dfa(r), "dfa_size": dfa(np.abs(r))}
        # Power-law tail of the losses (Clauset et al.), x_min searched where 50+ points remain.
        import powerlaw
        losses = np.sort(-r[r < 0])
        fit = powerlaw.Fit(losses, xmin=(losses[0], losses[-50]), verbose=False)
        out[name]["power_law"] = {"alpha": float(fit.power_law.alpha), "xmin": float(fit.power_law.xmin), "ks": float(fit.power_law.D)}
        # GPD on losses beyond the 95% point of all days' losses (gm_domain::analysis::tails).
        from scipy.stats import genpareto
        all_losses = np.sort(-r)
        u = all_losses[int(round(0.95 * (len(all_losses) - 1)))]
        y = all_losses[all_losses > u] - u
        xi, _, beta = genpareto.fit(y, floc=0)
        out[name]["gpd"] = {"xi": float(xi), "beta": float(beta), "threshold": float(u), "n_excess": int(len(y))}
        # Statistical mechanics: permutation entropy (ordpy) and Vasicek entropy (scipy).
        import ordpy
        from scipy.stats import differential_entropy
        out[name]["perm_entropy"] = float(ordpy.permutation_entropy(r, dx=3))
        out[name]["vasicek_entropy"] = float(differential_entropy(r, method="vasicek"))
    return out


def main():
    ref = {name: reference(name) for name in ("aapl", "gspc", "nsei")}
    ref["beta_aapl_gspc"] = beta("aapl", "gspc")
    ref["compare_aapl_gspc_nsei"] = compare_reference(["aapl", "gspc", "nsei"])
    ref["signals_aapl"] = signals_reference()
    ref["portfolio_aapl_gspc_nsei"] = portfolio_reference()

    ref["event_study_aapl_gspc"] = event_study_reference()
    ref["physics"] = physics_reference()
    xs = np.array([1.0, 2, 3, 4, 5])
    y = 2 + 3 * xs + np.array([0.1, -0.1, 0, 0.1, -0.1])
    small = OLS(y, np.column_stack([np.ones(5), xs])).fit()
    ref["ols_small"] = {"coef": small.params.tolist(), "se": small.bse.tolist()}
    (FIXTURES / "reference.json").write_text(json.dumps(ref, indent=1, default=float) + "\n")
    print(json.dumps(ref["aapl"]["garch"]), json.dumps(ref["ols_small"]))


def evaluate_reference():
    """The evaluation kit (0.38, #380), from other implementations: scipy's normal quantile for the
    Bonferroni bar, statsmodels' Holm and its cluster-robust OLS on a constant, and a numpy CSCV
    written here from Bailey, Borwein, Lopez de Prado & Zhu (2017), not from the Rust code."""
    import itertools
    import statsmodels.api as sm
    from statsmodels.stats.multitest import multipletests
    from numpy.random import default_rng
    rng = default_rng(20261223)
    bonf = [{"tries": m, "t": float(stats.norm.ppf(1 - 0.05 / (2 * m)))} for m in (1, 18, 698)]
    p = [0.001, 0.2, 0.012, 0.03, 0.0004, 0.049, 0.6, 0.011]
    holm = multipletests(p, alpha=0.05, method="holm")[0].tolist()
    # 15 days of 4 trades, a shared shock per day.
    day = np.repeat(np.arange(15), 4)
    x = 0.1 + rng.standard_normal(15)[day] + 0.5 * rng.standard_normal(60)
    fit = sm.OLS(x, np.ones(60)).fit(cov_type="cluster", cov_kwds={"groups": day})
    # CSCV on 48 periods of 6 variants (one with a small edge), 6 groups: C(6, 3) = 20 splits.
    perf = rng.standard_normal((48, 6))
    perf[:, 2] += 0.3
    groups = np.array_split(np.arange(48), 6)
    sharpe = lambda m: m.mean(axis=0) / m.std(axis=0, ddof=1)
    lam = []
    for c in itertools.combinations(range(6), 3):
        tr = np.concatenate([groups[g] for g in c])
        te = np.concatenate([groups[g] for g in range(6) if g not in c])
        best = int(np.argmax(sharpe(perf[tr])))
        oos = sharpe(perf[te])
        w = (1 + int((oos < oos[best]).sum())) / 7
        lam.append(math.log(w / (1 - w)))
    return {"bonferroni": bonf, "holm_p": p, "holm": holm,
            "cluster_x": x.tolist(), "cluster_day": day.tolist(), "cluster_t": float(fit.tvalues[0]),
            "pbo_perf": perf.tolist(), "pbo_groups": 6, "pbo": float(np.mean(np.array(lam) <= 0))}


def learner_reference():
    """§27: the learner and its scorecard against independent implementations.
    RLS with forgetting λ from w₀ = 0, P₀ = δI has a closed form (exponentially weighted ridge):
    w_n = (λⁿ I/δ + Σ λ^(n−i) xᵢxᵢᵀ)⁻¹ Σ λ^(n−i) xᵢyᵢ, solved here with numpy. The scorecard's
    Brier, log loss, ROC AUC and Matthews correlation come from scikit-learn, the Wilson interval
    from statsmodels and Spearman's correlation from scipy."""
    from numpy.random import default_rng
    from sklearn.metrics import brier_score_loss, log_loss, matthews_corrcoef, roc_auc_score
    from statsmodels.stats.proportion import proportion_confint
    rng = default_rng(27)
    n, delta = 300, 1e4
    x = np.column_stack([np.ones(n), rng.standard_normal((n, 3)) * [0.01, 0.02, 0.5]])
    y = x @ np.array([0.0002, -0.05, 0.03, 0.001]) + rng.standard_normal(n) * 0.004
    rls = []
    for lam in (1.0, 0.995):
        w = lam ** np.arange(n - 1, -1, -1)
        a = (x.T * w) @ x + lam ** n * np.eye(4) / delta
        rls.append({"lambda": lam, "w": np.linalg.solve(a, (x.T * w) @ y).tolist()})
    pred = rng.normal(0, 0.002, 400)
    ret = 0.3 * pred + rng.normal(0, 0.004, 400)
    p = stats.norm.cdf(pred / 0.004)
    up, called = ret > 0, pred > 0
    hits = int((up == called).sum())
    low, high = proportion_confint(hits, len(up), alpha=0.05, method="wilson")
    return {"x": x.tolist(), "y": y.tolist(), "delta": delta, "rls": rls,
            "pred": pred.tolist(), "ret": ret.tolist(), "p": p.tolist(),
            "brier": float(brier_score_loss(up, p)), "log_loss": float(log_loss(up, p)),
            "auc": float(roc_auc_score(up, p)), "mcc": float(matthews_corrcoef(up, called)),
            "hits": hits, "wilson": [float(low), float(high)],
            "spearman": float(stats.spearmanr(pred, ret).statistic)}


def checks_reference():
    """Independent values for formulas that had no library check (0.37, #376): the deflated
    Sharpe (Bailey & Lopez de Prado 2014), the chance of a target before a stop (scale function of
    a Brownian motion with drift, confirmed by simulation here), the chance of a 10% fall of an
    account over a run of trades (simulated here with numpy, a different generator from the app's
    ChaCha8), and Wilder's ATR (seeded with the simple average of the first n true ranges)."""
    from numpy.random import default_rng
    euler = 0.5772156649015329
    dsr = []
    for sr, n, skew, kurt, trials, var in [(0.10, 1250, -0.3, 5.0, 50, 0.002), (0.05, 600, 0.0, 3.0, 10, 0.001),
                                           (0.20, 2500, -1.0, 8.0, 300, 0.004), (0.08, 900, 0.2, 4.0, 1, 0.0)]:
        sr0 = 0.0 if trials <= 1 else math.sqrt(var) * ((1 - euler) * stats.norm.ppf(1 - 1 / trials)
                                                       + euler * stats.norm.ppf(1 - 1 / (trials * math.e)))
        den = math.sqrt(1 - skew * sr + (kurt - 1) / 4 * sr * sr)
        dsr.append({"sr": sr, "n": n, "skew": skew, "kurt": kurt, "trials": trials, "var": var,
                    "dsr": float(stats.norm.cdf((sr - sr0) * math.sqrt(n - 1) / den))})
    rng = default_rng(20261222)
    tf = []
    for entry, stop, target, mu, sigma in [(100, 97, 109, 0.0, 0.02), (100, 96, 104, 0.001, 0.015),
                                           (250, 240, 280, -0.0005, 0.025), (50, 49, 53, 0.002, 0.01)]:
        a, b = math.log(target / entry), math.log(entry / stop)
        k = 2 * mu / sigma ** 2
        closed = b / (a + b) if abs(k * max(a, b)) < 1e-9 else (1 - math.exp(k * b)) / (math.exp(-k * a) - math.exp(k * b))
        # Euler steps of 1/100 day, 20,000 paths: the closed form must sit within the simulation error.
        dt, paths = 0.01, 20000
        x = np.zeros(paths); alive = np.ones(paths, bool); won = np.zeros(paths, bool)
        for _ in range(200000):
            if not alive.any():
                break
            x[alive] += mu * dt + sigma * math.sqrt(dt) * rng.standard_normal(alive.sum())
            hit_t, hit_s = alive & (x >= a), alive & (x <= -b)
            won |= hit_t; alive &= ~(hit_t | hit_s)
        tf.append({"entry": entry, "stop": stop, "target": target, "mu": mu, "sigma": sigma,
                   "closed": closed, "simulated": float(won.mean())})
    fall = []
    for p, r, risk, n in [(0.40, 2.0, 0.01, 50), (0.36, 3.0, 0.006, 100), (0.50, 1.0, 0.02, 60)]:
        paths = 200000
        u = rng.random((paths, n))
        steps = np.where(u < p, 1 + r * risk, 1 - risk)
        eq = np.cumprod(steps, axis=1)
        high = np.maximum.accumulate(np.concatenate([np.ones((paths, 1)), eq], axis=1), axis=1)[:, 1:]
        fell = (eq <= high * 0.9).any(axis=1)
        fall.append({"p": p, "r": r, "risk": risk, "n": n, "chance": float(fell.mean())})
    n, period = 80, 14
    close = 100 * np.exp(np.cumsum(rng.normal(0, 0.015, n)))
    high = close * (1 + np.abs(rng.normal(0, 0.008, n)))
    low = close * (1 - np.abs(rng.normal(0, 0.008, n)))
    prev = pd.Series(close).shift(1)
    tr = pd.concat([pd.Series(high - low), (pd.Series(high) - prev).abs(), (pd.Series(low) - prev).abs()], axis=1).max(axis=1)
    tr.iloc[0] = high[0] - low[0]
    atr = [float("nan")] * n
    atr[period - 1] = tr.iloc[:period].mean()
    for i in range(period, n):
        atr[i] = (atr[i - 1] * (period - 1) + tr.iloc[i]) / period
    return {"learner": learner_reference(), "evaluate": evaluate_reference(), "deflated_sharpe": dsr, "target_first": tf, "chance_of_fall": fall,
            "atr_wilder": {"period": period, "high": high.tolist(), "low": low.tolist(), "close": close.tolist(),
                           "atr": [None if math.isnan(v) else v for v in atr]}}


if __name__ == "__main__":
    import sys
    if "--checks" in sys.argv:
        # Only the new section: the existing reference values are left exactly as they are.
        path = FIXTURES / "reference.json"
        ref = json.loads(path.read_text())
        ref["checks"] = checks_reference()
        path.write_text(json.dumps(ref, indent=1, default=float) + "\n")
        print(json.dumps({k: (v if k != "atr_wilder" else "...") for k, v in ref["checks"].items()}, default=float)[:1500])
    else:
        main()
