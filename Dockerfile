FROM node:24-bookworm-slim AS web-builder
WORKDIR /workspace/apps/web
COPY apps/web/package.json apps/web/package-lock.json ./
RUN npm ci
COPY apps/web ./
# Empty base URL: the bundle calls the API on its own origin.
RUN VITE_API_BASE_URL= npm run build

# The GPUI app (apps/desktop) built for the browser: the same code as the desktop app.
FROM rust:1.96-bookworm AS app-web-builder
RUN rustup toolchain install nightly-2026-10-31 --profile minimal --target wasm32-unknown-unknown \
    && curl -fsSL https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/wasm-bindgen-0.2.130-x86_64-unknown-linux-musl.tar.gz \
       | tar xz -C /usr/local/bin --strip-components=1 wasm-bindgen-0.2.130-x86_64-unknown-linux-musl/wasm-bindgen
WORKDIR /workspace
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps/desktop ./apps/desktop
COPY scripts/build_web.sh ./scripts/
RUN scripts/build_web.sh /out

FROM rust:1.96-bookworm AS api-builder
WORKDIR /workspace
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --locked --release -p gm-api

FROM debian:bookworm-slim AS runtime
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /app --shell /usr/sbin/nologin gm
WORKDIR /app
COPY --from=api-builder /workspace/target/release/gm-api /usr/local/bin/gm-api
COPY --from=web-builder /workspace/apps/web/dist /app/web
# Served at /app/ until the React app is retired (#171).
COPY --from=app-web-builder /out /app/web/app
COPY migrations /app/migrations
COPY docker-entrypoint.sh /usr/local/bin/docker-entrypoint.sh
ENV GM_HOST=0.0.0.0 \
    GM_PORT=8000 \
    GM_CORS_ORIGINS=none \
    GM_MIGRATIONS=/app/migrations \
    WEB_ASSETS_DIR=/app/web
USER gm
EXPOSE 8000
CMD ["docker-entrypoint.sh"]
