#!/usr/bin/env bash
set -euo pipefail

# Usage: BASE_URL=https://host GM_ACCESS_TOKEN=... scripts/smoke_api.sh
# SMOKE_MARKET_DATA=0 skips the /api/v1 checks (they need Yahoo to be reachable).
BASE_URL="${BASE_URL:-http://127.0.0.1:8000}"
AUTH=()
if [ -n "${GM_ACCESS_TOKEN:-}" ]; then
  AUTH=(-H "Authorization: Bearer $GM_ACCESS_TOKEN")
  # The gate must actually block requests without the token.
  code="$(command curl -s -o /dev/null -w '%{http_code}' "$BASE_URL/version")"
  [ "$code" = "401" ] || { echo "access gate not enforced: /version without token returned $code" >&2; exit 1; }
fi
# bash 3.2 (macOS) treats an empty array as unbound under `set -u`, hence the ${AUTH[@]+...} form.
curl() { command curl ${AUTH[@]+"${AUTH[@]}"} "$@"; }

health="$(curl -fsS "$BASE_URL/health")"
python3 - "$health" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["status"] == "ok", payload
assert payload["service"] == "gm-api", payload
PY

ready="$(curl -fsS "$BASE_URL/ready")"
python3 - "$ready" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["status"] == "ready", payload
assert payload["service"] == "gm-api", payload
assert "persistence" in payload, payload
PY

version="$(curl -fsS "$BASE_URL/version")"
python3 - "$version" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["service"] == "gm-api", payload
assert payload["version"], payload
assert payload["model_version"], payload
PY

openapi="$(curl -fsS "$BASE_URL/openapi.json")"
python3 - "$openapi" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["openapi"] == "3.1.0", payload
assert "/decide" in payload["paths"], payload
assert "/ready" in payload["paths"], payload
assert "/payments/state" in payload["paths"], payload
assert "/payments/orders" in payload["paths"], payload
assert "/payments/verify" in payload["paths"], payload
assert "/payments/webhooks/razorpay" in payload["paths"], payload
PY

payment_state="$(curl -fsS "$BASE_URL/payments/state")"
python3 - "$payment_state" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["mode"] == "TEST_MODE", payload
assert payload["live_billing_enabled"] is False, payload
assert payload["provider"]["name"] == "razorpay-test", payload
assert payload["provider"]["mode"] == "TEST_MODE", payload
PY

payment_order_request='{
  "account_id": "acct_release_smoke",
  "amount_paise": 49900,
  "currency": "INR",
  "description": "MV access",
  "success_url": "https://example.test/payments/success"
}'

payment_order="$(curl -fsS -X POST "$BASE_URL/payments/orders" -H "Content-Type: application/json" -d "$payment_order_request")"
python3 - "$payment_order" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["provider"] == "razorpay-test", payload
assert payload["key_id"], payload
assert payload["order_id"].startswith("order_test_"), payload
assert payload["test_payment_id"].startswith("pay_test_"), payload
assert payload["test_signature"], payload
PY

payment_verify_request="$(python3 - "$payment_order" <<'PY'
import json
import sys

order = json.loads(sys.argv[1])
print(json.dumps({
    "order_id": order["order_id"],
    "payment_id": order["test_payment_id"],
    "signature": order["test_signature"],
}))
PY
)"

payment_verification="$(curl -fsS -X POST "$BASE_URL/payments/verify" -H "Content-Type: application/json" -d "$payment_verify_request")"
python3 - "$payment_verification" "$payment_order" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
order = json.loads(sys.argv[2])
assert payload["verified"] is True, payload
assert payload["order_id"] == order["order_id"], payload
assert payload["payment_id"] == order["test_payment_id"], payload
PY

webhook_body='{"event":"payment.captured","payload":{"payment":{"entity":{"id":"pay_test_webhook","order_id":"order_test_webhook","amount":49900,"currency":"INR","captured":true}}}}'
webhook_signature="$(RAZORPAY_WEBHOOK_SECRET="${RAZORPAY_WEBHOOK_SECRET:-local_webhook_signing_key}" RAW_BODY="$webhook_body" python3 - <<'PY'
import hashlib
import hmac
import os

print(hmac.new(
    os.environ["RAZORPAY_WEBHOOK_SECRET"].encode(),
    os.environ["RAW_BODY"].encode(),
    hashlib.sha256,
).hexdigest())
PY
)"

webhook_verification="$(curl -fsS -X POST "$BASE_URL/payments/webhooks/razorpay" -H "Content-Type: application/json" -H "x-razorpay-signature: $webhook_signature" -d "$webhook_body")"
python3 - "$webhook_verification" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["verification"]["verified"] is True, payload
assert payload["verification"]["event"] == "payment.captured", payload
assert payload["event"]["provider_order_id"] == "order_test_webhook", payload
assert payload["event"]["provider_payment_id"] == "pay_test_webhook", payload
PY

# /decide is retired (#65): it must answer 410 and point to validated advice.
decide_code="$(curl -s -o /tmp/gm_decide.json -w '%{http_code}' -X POST "$BASE_URL/decide" -H "Content-Type: application/json" -d '{}')"
test "$decide_code" = "410" || { echo "/decide returned $decide_code, expected 410"; exit 1; }
grep -q "/api/v1/analyze" /tmp/gm_decide.json

if [ "${SMOKE_MARKET_DATA:-1}" = "1" ]; then
  search="$(curl -fsS "$BASE_URL/api/v1/instruments/search?q=reliance")"
  python3 - "$search" <<'PY'
import json
import sys

hits = json.loads(sys.argv[1])["results"]
assert any(h["symbol"] == "RELIANCE.NS" for h in hits), hits
assert all("country" in h for h in hits), hits
PY

  bse="$(curl -fsS "$BASE_URL/api/v1/instruments/search?q=reliance&country=India&exchange=BSE")"
  python3 - "$bse" <<'PY'
import json
import sys

hits = json.loads(sys.argv[1])["results"]
assert any(h["symbol"] == "RELIANCE.BO" for h in hits), hits
assert all(h["exchange"] == "BSE" for h in hits), hits
PY

  for symbol in RELIANCE.NS TCS.NS %5ENSEI; do
    bars="$(curl -fsS "$BASE_URL/api/v1/bars?symbol=$symbol&range=1y")"
    python3 - "$bars" "$symbol" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
bars = payload["chart"]["bars"]
assert len(bars) > 200, (sys.argv[2], len(bars))
assert [b["date"] for b in bars] == sorted(b["date"] for b in bars), "bars out of order"
assert payload["quality"]["passed"] is True, payload["quality"]
assert payload["chart"]["source"] == "yahoo-chart-v8", payload["chart"]["source"]
PY
  done

  quote="$(curl -fsS "$BASE_URL/api/v1/quote?symbol=RELIANCE.NS")"
  python3 - "$quote" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
assert payload["quote"]["last_price"] > 0, payload
assert payload["quote"]["currency"] == "INR", payload
assert isinstance(payload["quote"]["market_open"], bool), payload
PY

  # Intraday for the live chart: crypto trades round the clock, so 1-minute bars always exist.
  intraday="$(curl -fsS "$BASE_URL/api/v1/intraday?symbol=BTC-USD&range=1d")"
  python3 - "$intraday" <<'PY'
import json
import sys

chart = json.loads(sys.argv[1])["chart"]
assert chart["interval"] == "1m", chart["interval"]
# Crypto's day starts at 00:00 UTC: just after midnight there are only minutes of bars.
from datetime import datetime, timezone
now = datetime.now(timezone.utc)
minutes = now.hour * 60 + now.minute
assert len(chart["points"]) > min(100, minutes - 10), (len(chart["points"]), minutes)
assert [p["t"] for p in chart["points"]] == sorted(p["t"] for p in chart["points"]), "points out of order"
assert chart["previous_close"] > 0, chart["previous_close"]
PY

  # News from several sources: at least one must answer, and Google News should for Reliance.
  news="$(curl -fsS "$BASE_URL/api/v1/news?symbol=RELIANCE.NS")"
  python3 - "$news" <<'PY'
import json
import sys

body = json.loads(sys.argv[1])
sources = {s["name"]: s for s in body["sources"]}
assert any(s["ok"] for s in sources.values()), sources
for s in sources.values():
    print(f"  news source {s['name']}: {'ok ' + str(s['count']) if s['ok'] else 'failed: ' + (s['error'] or '')[:80]}")
assert body["query"] == "Reliance Industries", body["query"]
PY

  # Speed: a warm 10-year analysis of a company (rules, news and maths) answers within 3 s.
  curl -fsS -o /dev/null "$BASE_URL/api/v1/analyze?symbol=RELIANCE.NS"
  took="$(curl -fsS -o /dev/null -w '%{time_total}' "$BASE_URL/api/v1/analyze?symbol=RELIANCE.NS")"
  echo "  warm analyze RELIANCE.NS: ${took}s"
  python3 -c "import sys; t=float(sys.argv[1]); assert t < 3, f'warm analyze took {t}s'" "$took"

  # Today's list: the whole universe answers, few instruments fail (first scan can take ~1 min).
  curl -fsS --max-time 180 "$BASE_URL/api/v1/today?extra=BTC-USD" -o /tmp/gm_today.json
  python3 - /tmp/gm_today.json <<'PY'
import json, sys
items = json.load(open(sys.argv[1]))["items"]
failed = [i["symbol"] for i in items if "error" in i]
calls = [f"{i['symbol']} {i['advice']['stance']}" for i in items if i.get("advice") and i["advice"]["stance"] != "hold"]
assert len(items) >= 60 and len(failed) <= 5, (len(items), failed)
print(f"  today: {len(items)} instruments, {len(failed)} unavailable, calls: {', '.join(calls) or 'none'}")
PY

  # The live brief: sell / buy / watch / moving now, rebuilt every 2 minutes, with a lead.
  curl -fsS --max-time 180 "$BASE_URL/api/v1/brief" -o /tmp/gm_brief.json
  python3 - /tmp/gm_brief.json <<'PY'
import json, sys
b = json.load(open(sys.argv[1]))
titles = [s["title"] for s in b["sections"]]
assert titles == ["Sell now (if you own it)", "Sell or trim (if you own it)", "Buy now", "Watch", "What's moving now", "Invest in (3+ years)", "1 day · 3 days · day trading"], titles
assert all(s["bullets"] for s in b["sections"]), b["sections"]
assert b["lead"], b
from datetime import datetime, timezone
age = (datetime.now(timezone.utc) - datetime.fromisoformat(b["as_of"].replace("Z", "+00:00"))).total_seconds()
# Rebuilt every 2 minutes (a fresh deploy builds its first one on the first request).
assert age < 600, f"brief is {age:.0f}s old"
import time, urllib.request, os
req = urllib.request.Request(os.environ["BASE_URL"] + "/api/v1/brief", headers={"Authorization": "Bearer " + os.environ.get("GM_ACCESS_TOKEN", "")})
t0 = time.time(); urllib.request.urlopen(req, timeout=30).read(); took = time.time() - t0
# Served from the cache (and the data volume after a restart): never a rebuild on the request.
assert took < 2.0, f"brief took {took:.1f}s"
print(f"  brief: served in {took:.2f}s, {age:.0f}s old; lead by {b['writer']}{' (' + b['note'] + ')' if b.get('note') else ''}: {b['lead'][:100]}")
PY

  # Whole exchange and funds: they fill in the background after a deploy, so only shape is required.
  curl -fsS "$BASE_URL/api/v1/universe?view=all&limit=3" -o /tmp/gm_universe.json
  curl -fsS "$BASE_URL/api/v1/funds?use=index&limit=3" -o /tmp/gm_funds.json
  python3 - /tmp/gm_universe.json /tmp/gm_funds.json <<'PY'
import json, sys
u, f = json.load(open(sys.argv[1])), json.load(open(sys.argv[2]))
assert "items" in u and "n_listings" in u, u
assert "items" in f and f["use"] == "index", f
print(f"  universe: {u['n_listings']} listings, {u['days_of_history']} days, {u.get('n_consider')} fit to consider; funds: {f['n']} index schemes as of {f['as_of']}")
PY

  # Planner: ₹10,000 for 3 days should park the money (no market choice wins after costs).
  curl -fsS "$BASE_URL/api/v1/plan?amount=10000&days=3&max_loss=500" -o /tmp/gm_plan.json
  python3 - /tmp/gm_plan.json <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))["plan"]
pick = p["options"][p["pick"]]
assert len(p["options"]) >= 3, p
print(f"  plan: Rs 10,000 for 3 days -> {pick['name']} (typical {pick['median']:+.0f}, {len(p['options'])} choices)")
PY

  # Calibration run: reports whether it is recording, and if so what it holds.
  curl -fsS "$BASE_URL/api/v1/calibration" -o /tmp/gm_calibration.json
  python3 - /tmp/gm_calibration.json <<'PY'
import json, sys
body = json.load(open(sys.argv[1]))
if body["recording"]:
    assert body["n_records"] >= 0 and "after_5_sessions" in body, body
    print(f"  calibration: {body['n_records']} headlines, {body['company_events']} company and {body['market_events']} market events")
else:
    print("  calibration: recorder off (no GM_DATA_DIR)")
PY

  # News desk: at least one source answers and some stories are read.
  curl -fsS "$BASE_URL/api/v1/desk" -o /tmp/gm_desk.json
  python3 - /tmp/gm_desk.json <<'PY'
import json, sys
body = json.load(open(sys.argv[1]))
ok = [s for s in body["sources"] if s["ok"]]
# Most feeds must answer from the server's network; each one that doesn't is named.
assert len(ok) * 2 >= len(body["sources"]), body["sources"]
for s in body["sources"]:
    if not s["ok"]:
        print(f"  desk source {s['name']} failed: {(s['error'] or '')[:80]}")
assert body["stories"] and len(body["leans"]) == 14, (len(body["stories"]), len(body["leans"]))
from datetime import datetime
newest = max(datetime.fromisoformat(s["seen_at"].replace("Z", "+00:00")) for s in body["stories"])
asof = datetime.fromisoformat(body["as_of"].replace("Z", "+00:00"))
by = {}
for s in body["stories"]:
    by[s["source"]] = by.get(s["source"], 0) + 1
print(f"  desk freshness: newest story {(asof - newest).total_seconds() / 60:.0f} min before the desk; by source {by}")
print(f"  desk: {len(ok)}/{len(body['sources'])} sources, {len(body['stories'])} stories, leaning: "
      + ", ".join(l["label"] + (" up" if l["lean"] > 0 else " down") for l in body["leans"] if l["lean"]))
PY

  # Live fan: recomputed from a price near the last close; fast once the daily fit is cached.
  close="$(curl -fsS "$BASE_URL/api/v1/bars?symbol=RELIANCE.NS&range=10y" | python3 -c 'import json,sys; print(json.load(sys.stdin)["chart"]["bars"][-1]["adj_close"])')"
  live="$(python3 -c "print(round($close * 1.01, 2))")"
  curl -fsS -o /dev/null "$BASE_URL/api/v1/projection?symbol=RELIANCE.NS&price=$live"
  took="$(curl -fsS -o /tmp/gm_projection.json -w '%{time_total}' "$BASE_URL/api/v1/projection?symbol=RELIANCE.NS&price=$live")"
  echo "  live projection RELIANCE.NS: ${took}s"
  python3 - /tmp/gm_projection.json "$live" "$took" <<'PY'
import json, sys
body, live, took = json.load(open(sys.argv[1])), float(sys.argv[2]), float(sys.argv[3])
# The compute is milliseconds; from India a round trip to Railway is ~0.5 s and the body is
# ~130 KB, so 2 s leaves room for the network.
assert took < 2.0, f"live projection took {took}s"
assert [p["model"] for p in body["projections"]] == ["gbm", "garch_t", "bootstrap", "filtered"]
median = body["projections"][2]["fan"][0]["price"][2]
assert abs(median / live - 1) < 0.02, (median, live)
PY

  # The engine on three markets: US stock (auto S&P 500), Japanese stock (auto Nikkei), crypto (none).
  for spec in "AAPL:^GSPC" "7203.T:^N225" "BTC-USD:"; do
    symbol="${spec%%:*}"; bench="${spec#*:}"
    analysis="$(curl -fsS "$BASE_URL/api/v1/analyze?symbol=$symbol&paths=500")"
    python3 - "$analysis" "$symbol" "$bench" <<'PY'
import json
import sys

payload, symbol, bench = json.loads(sys.argv[1]), sys.argv[2], sys.argv[3]
report = payload["report"]
assert report["symbol"] == symbol, report["symbol"]
assert report["n_returns"] > 1000, report["n_returns"]
assert report["volatility"]["garch"] is not None, "GARCH not fitted"
models = [p["model"] for p in report["projections"]]
assert models == ["gbm", "garch_t", "bootstrap", "filtered"], models
assert all(len(p["fan"]) == 63 and len(p["sample_paths"]) == 30 for p in report["projections"])
assert report["findings"], "no findings"
v = report["validation"]
assert v and v["n_forecasts"] > 500 and len(v["models"]) == 3, v and v["n_forecasts"]
assert all(len(p["typical_path"]) == 63 for p in report["projections"])
garch_earns = any(m["model"] == "garch_t" and m["verdict"].startswith("Earns") for m in v["models"])
assert report["lead_model"] == ("garch_t" if garch_earns else "bootstrap"), report["lead_model"]
assert [c["horizon_days"] for c in v["chance_of_gain"]] == [1, 3, 5, 21, 63], v["chance_of_gain"]
tr = report["track_record"]
assert tr and len(tr["episodes"]) == 3, tr and tr["episodes"]
# The holder rule never holds more than fully invested, so its worst fall is no deeper than holding's.
assert tr["app"]["worst_fall"] >= tr["hold"]["worst_fall"] - 0.02, tr
assert payload["signals"]["n_tests"] in (36, 42), payload["signals"]["n_tests"]
print(f"  {symbol}: holder rule worst fall {tr['app']['worst_fall']:.0%} vs {tr['hold']['worst_fall']:.0%} holding; growth {tr['app']['growth']:.1%} vs {tr['hold']['growth']:.1%}")
lr = report["long_run"]
assert [l["years"] for l in lr] == [1, 3, 5] and all(len(l["resampled"]) == 101 for l in lr), lr and [l["years"] for l in lr]
# A single stock's long-run growth is its market's; indices and crypto use their own.
expected_from = {"AAPL": "^GSPC", "7203.T": "^N225"}.get(symbol, "own history")
assert lr[1]["drift_from"] == expected_from, (symbol, lr[1]["drift_from"])
# The range from past stretches has been tested on past dates; plain words never say a bare "Hold".
assert all(0.6 < c["range_held"] <= 1.0 and c["range_now"][0] < c["range_now"][4] for c in v["chance_of_gain"]), v["chance_of_gain"]
pl = payload["plain"]
assert len(pl["answers"]) == 3 and pl["headline"].strip().lower() != "hold" and len(pl["ranges"]) == 5, pl
assert all(len(r["percentiles"]) == 101 and len(r["dip_percentiles"]) == 101 for r in pl["ranges"]), "percentiles"
sb = payload["scoreboard"]
assert len(sb) >= 6 and all(c["verdict"] in ("real", "not_real", "too_little_data") for c in sb), sb
assert pl["ranges"][-1]["model"] in ("jump-diffusion", "past stretches"), pl["ranges"][-1]["model"]
print(f"  {symbol}: {pl['headline']} | maths real: {sum(c['verdict'] == 'real' for c in sb)} of {len(sb)}")
c = v["chance_of_gain"][-1]
print(f"  {symbol}: leads {report['lead_model']}; 3-month gain said {c['mean_forecast']:.0%}, rose {c['realised']:.0%} over {c['n']} checks, skill vs coin {c['skill_vs_coin']:+.2f} (p={c['vs_coin']['p_value']:.2f})")
if bench:
    assert payload["benchmark"]["symbol"] == bench and payload["benchmark"]["used"], payload["benchmark"]
    assert 0.0 < report["benchmark"]["beta"] < 3.0, report["benchmark"]
else:
    assert payload["benchmark"] is None, payload["benchmark"]
PY
  done

  comparison="$(curl -fsS "$BASE_URL/api/v1/compare?symbols=AAPL,MSFT,RELIANCE.NS,7203.T")"
  python3 - "$comparison" <<'PY'
import json
import sys

payload = json.loads(sys.argv[1])
c = payload["comparison"]
assert c["symbols"] == ["AAPL", "MSFT", "RELIANCE.NS", "7203.T"], c["symbols"]
assert c["n_common_days"] > 900, c["n_common_days"]
assert len(c["pairs"]) == 6 and len(c["correlation_weekly"]) == 4
assert any("different times of day" in n for n in payload["notes"]), payload["notes"]
assert c["findings"], "no findings"
PY

  code="$(curl -s -o /dev/null -w '%{http_code}' "$BASE_URL/api/v1/quote?symbol=NOTAREALTICKER.NS")"
  [ "$code" = "404" ] || { echo "unknown symbol returned $code, expected 404" >&2; exit 1; }

  # The stream must answer with an event-stream; BTC trades 24/7 so a tick is expected.
  stream="$(curl -sN --max-time 15 "$BASE_URL/api/v1/stream?symbols=BTC-USD" | head -c 2000 || true)"
  case "$stream" in
    *"event: tick"*) ;;
    *) echo "no tick on /api/v1/stream within 15 s: ${stream:0:200}" >&2; exit 1 ;;
  esac
fi

echo "API smoke test passed against $BASE_URL"
