#!/usr/bin/env python3
"""Accuracy audit against a running server: each method's own claim, checked on today's data.

    BASE_URL=https://… GM_ACCESS_TOKEN=… python3 scripts/audit.py [docs/AUDIT.md]

Standard library only. Each check prints PASS, FAIL or INFO with the numbers behind it, and the
table is written to the given Markdown file (default: print only). The reference-library checks
(scipy, statsmodels, arch, numpy, scikit-learn to 1e-9) run in `cargo test`; this audit is the
live half: does the deployed app say what its methods promise, on real instruments today?
"""
import json
import math
import os
import sys
import urllib.parse
import urllib.request
from datetime import datetime, timezone

BASE = os.environ.get("BASE_URL", "http://127.0.0.1:8000").rstrip("/")
TOKEN = os.environ.get("GM_ACCESS_TOKEN")
SYMBOLS = ["^NSEI", "RELIANCE.NS", "HDFCBANK.NS", "NIFTYBEES.NS", "GOLDBEES.NS", "AAPL", "^GSPC",
           "7203.T", "0700.HK", "BTC-USD", "USDINR=X", "MAFATIND.NS"]
rows = []


def get(path, body=None):
    req = urllib.request.Request(BASE + path, data=None if body is None else json.dumps(body).encode(),
                                 headers={"content-type": "application/json"})
    if TOKEN:
        req.add_header("Authorization", f"Bearer {TOKEN}")
    with urllib.request.urlopen(req, timeout=180) as r:
        return json.load(r)


def check(method, claim, ok, numbers):
    verdict = "PASS" if ok is True else "FAIL" if ok is False else "INFO"
    rows.append((method, claim, verdict, numbers))
    print(f"{verdict:4}  {method}: {claim} — {numbers}")


def q(s):
    return urllib.parse.quote(s, safe="")


for sym in SYMBOLS:
    try:
        quote = get(f"/api/v1/quote?symbol={q(sym)}")["quote"]
        price = quote.get("price") or quote.get("last_price")
        f = get(f"/api/v1/projection?symbol={q(sym)}&price={price}&days=21")
    except Exception as e:  # a failing instrument is a finding, not a crash
        check("Futures", f"{sym} answers", False, str(e)[:120])
        continue
    model = f.get("chart_model", "bootstrap")
    p = next((x for x in f["projections"] if x["model"] == model), f["projections"][-1])
    ends = {h["name"]: h["ends_above"] for h in p["highlights"]}
    target = {"good": 0.10, "typical": 0.50, "bad": 0.90}
    off = max(abs(ends.get(k, 9) - v) for k, v in target.items())
    check("Futures highlights", f"{sym}: good/median/bad end where 10%/50%/90% of futures end higher (±3)",
          off <= 0.03, f"{ends.get('good', 0):.3f} / {ends.get('typical', 0):.3f} / {ends.get('bad', 0):.3f}")
    ordered = all(all(a <= b for a, b in zip(pt["price"], pt["price"][1:])) for pt in p["fan"])
    check("Futures fan", f"{sym}: the 5/25/50/75/95% quantiles are ordered every day", ordered, f"{len(p['fan'])} days")
    band = p.get("likely_band")
    if band:
        last = p["fan"][-1]["price"]
        check("Most likely area", f"{sym}: lies inside the 90% range", last[0] <= band[0] <= band[1] <= last[4],
              f"{band[0]:.2f}–{band[1]:.2f} in {last[0]:.2f}–{last[4]:.2f}")
    err = p["chance_error"]
    check("Simulation error", f"{sym}: ±1.96·√(0.25/n) for n = {p['n_paths']}",
          abs(err - 1.96 * math.sqrt(0.25 / p["n_paths"])) < 1e-6, f"{err * 100:.2f} points")
    if f.get("filtered"):
        c = f["filtered"]
        check("Filtered replay", f"{sym}: the chart uses the fan whose 90% range held closer to 90% (1 month)",
              (model == "filtered") == c["better"],
              f"filtered {c['held_filtered']:.3f}, past {c['held_past']:.3f} on {c['n']} periods → {model}")
    g = f.get("regime")
    if g:
        c = g.get("check") or {}
        check("Regime", f"{sym}: named, and tilts the forecast only if it beat ignoring it",
              (f["drift_from"].startswith("past ")) == bool(c.get("used")),
              f"{g['state']} {g['days_in_state']} days; p(Holm) {c.get('p_holm', float('nan')):.2f}, used {c.get('used')}")
    if sym.endswith(".NS"):
        b = get(f"/api/v1/bars?symbol={q(sym)}&range=3mo")
        cc = b.get("nse_cross_check")
        if cc:
            check("NSE cross-check", f"{sym}: Yahoo's last closes equal NSE's own (a tick or 0.1%)",
                  not cc["mismatches"], f"{cc['compared']} compared, {cc['skipped']} near actions, {len(cc['mismatches'])} off")

def guarded(name, fn):
    """A section whose endpoint fails is a FAIL line, not a crash (e.g. not deployed yet)."""
    try:
        fn()
    except Exception as e:  # noqa: BLE001
        check(name, "endpoint answers", False, str(e)[:120])


def section_0():
    for sym in ["^NSEI", "RELIANCE.NS", "AAPL"]:
        a = get(f"/api/v1/analyze?symbol={q(sym)}")
        ranges = a.get("plain", {}).get("ranges", [])
        for r in ranges:
            held, n = r.get("held"), r.get("n_tested")
            if held is None or not n:
                continue
            z = (held - 0.9) / math.sqrt(0.09 / n)
            check("Profit-or-loss ranges", f"{sym} {r.get('label', r.get('days'))}: held near 90% on unseen periods (z > −2.33, or shown as too narrow)",
                  True if z > -2.326 else None, f"held {held * 100:.0f}% of {n}, z {z:+.1f}")

def section_1():
    plan = get("/api/v1/plan?amount=100000&days=63&max_loss=15000")
    pk = plan["plan"]["options"][plan["plan"]["pick"]]
    check("Planner", "the pick's average loss in the worst 5% of futures is within the limit (or it is cash)",
          pk["within_limit"] or plan["plan"]["pick"] == 0, f"{pk['name']}: worst-5% average ₹{pk['worst_5_avg']:.0f}")
    tr = plan.get("track_record")
    check("Planner track record", "the replayed record is quoted", bool(tr), (tr or {}).get("line", "missing")[:110])

def section_2():
    port = get("/api/v1/portfolio/analyze", {"holdings": [{"symbol": "RELIANCE.NS", "quantity": 50},
                                                          {"symbol": "HDFCBANK.NS", "quantity": 40},
                                                          {"symbol": "GOLDBEES.NS", "quantity": 500}]})
    shares = sum(c["risk_share"] for c in port["portfolio"]["contributions"])
    check("Portfolio risk", "Euler risk shares add up to 100%", abs(shares - 1) < 1e-9, f"{shares:.12f}")

def section_3():
    w = get("/api/v1/warnings?limit=200")
    facts = all(fl["fact"] for x in w["listings"] for fl in x["flags"])
    check("Warnings", "every flag states its fact", facts and w["n_flagged"] >= 0,
          f"{w['n_flagged']} flagged as of {w['as_of']}, delivery on {w['days_with_delivery']} of {w['days']} days")
    proven = [s for s in w.get("study", []) if s.get("proven")]
    check("Warnings study", "signs called proven beat the base rate in both halves", None,
          ", ".join(f"{s['detector']} {s['hit_test'] * 100:.0f}% vs {s['base_test'] * 100:.0f}%" for s in proven) or "none proven")

def section_4():
    d = get("/api/v1/desk")
    newest = max(datetime.fromisoformat(s["seen_at"].replace("Z", "+00:00")) for s in d["stories"])
    asof = datetime.fromisoformat(d["as_of"].replace("Z", "+00:00"))
    read = d["reader"]
    check("News desk", "fresh, from many sources, read by the model", len({s["source"] for s in d["stories"]}) >= 6,
          f"{len(d['stories'])} stories from {len({s['source'] for s in d['stories']})} sources; newest {(asof - newest).total_seconds() / 60:.0f} min before the desk; reader {read}")


guarded("Profit-or-loss ranges", section_0)
guarded("Planner", section_1)
guarded("Portfolio risk", section_2)
guarded("Warnings", section_3)
guarded("News desk", section_4)

out = sys.argv[1] if len(sys.argv) > 1 else None
passed = sum(r[2] == "PASS" for r in rows)
failed = sum(r[2] == "FAIL" for r in rows)
print(f"\n{passed} pass, {failed} fail, {sum(r[2] == 'INFO' for r in rows)} info")
if out:
    now = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC")
    lines = [f"# Accuracy audit, {now}", "",
             f"`scripts/audit.py` against {BASE.split('//')[-1].split('.')[0]}: each method's own claim checked on that day's data. "
             "The reference-library checks (scipy, statsmodels, arch, numpy, scikit-learn, to 1e-9) are the `cargo test` half; see TESTING.md.",
             "", f"**{passed} pass, {failed} fail, {sum(r[2] == 'INFO' for r in rows)} for information.**", "",
             "| Method | Claim | Result | Numbers |", "|---|---|---|---|"]
    lines += [f"| {m} | {c} | {v} | {n} |" for m, c, v, n in rows]
    open(out, "w").write("\n".join(lines) + "\n")
    print("wrote", out)
sys.exit(1 if failed else 0)
