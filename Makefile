.PHONY: gate gate-live fmt fmt-check clippy test audit check web browser-smoke perf-check check-all run-api run-worker app app-local app-bundle docker-build docker-up docker-down migrate smoke-api verify-postgres release-check

gate:
	scripts/check.sh

gate-live:
	scripts/check.sh --live

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

clippy:
	cargo clippy --workspace --all-targets --all-features -- -D warnings

test:
	cargo test --workspace --all-features

audit:
	cargo audit --deny warnings

check: fmt-check clippy test audit

# The web app: the GPUI app (apps/desktop) compiled to WebAssembly, into target/web.
web:
	scripts/build_web.sh target/web

# Checks a running server's web app starts in Chromium and WebKit (URL=http://127.0.0.1:8000/).
browser-smoke:
	cd tests/browser && npm ci && node smoke.mjs $${URL:-http://127.0.0.1:8000/}

perf-check:
	cargo test -p gm-domain --test decision_perf --all-features

check-all: gate

run-api:
	cargo run -p gm-api -- --host $${GM_HOST:-127.0.0.1} --port $${GM_PORT:-8000}

# The Mac app against production. The access token comes from GM_ACCESS_TOKEN, or else from
# Railway (needs `railway login` and `railway link` in this folder); it is never printed.
app:
	@T="$${GM_ACCESS_TOKEN:-$$(railway variable list --service gm-api --json 2>/dev/null | jq -r '.GM_ACCESS_TOKEN // empty' 2>/dev/null)}"; \
	if [ -z "$$T" ]; then echo "No access token: set GM_ACCESS_TOKEN, or run 'railway login' then 'railway link' here."; exit 1; fi; \
	cd apps/desktop && GM_ACCESS_TOKEN="$$T" cargo run --release

# The Mac app against an API on this computer (no token needed); the API stops when the app closes.
app-local:
	@cargo build -q -p gm-api
	@target/debug/gm-api --host 127.0.0.1 --port 8000 & API=$$!; trap "kill $$API" EXIT; \
	until curl -sf http://127.0.0.1:8000/health >/dev/null; do sleep 1; done; \
	cd apps/desktop && GM_API_URL=http://127.0.0.1:8000 cargo run --release

# Builds the Mac app once; then start it straight away with apps/desktop/target/release/gm-desktop.
app-bundle:
	cd apps/desktop && cargo build --release

run-worker:
	cargo run -p gm-worker -- check

docker-up:
	docker compose -f infra/docker-compose.yml up -d

docker-down:
	docker compose -f infra/docker-compose.yml down

docker-build:
	docker build -t market-intelligence-core:local .

migrate:
	cargo run -p gm-worker -- migrate --database-url $${DATABASE_URL:-postgres://gm:gm@localhost:5432/gm} --migrations migrations

smoke-api:
	scripts/smoke_api.sh

verify-postgres:
	scripts/verify_postgres.sh

release-check: check-all perf-check verify-postgres docker-build
