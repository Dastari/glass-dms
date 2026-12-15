FROM node:24-bookworm-slim AS ui
WORKDIR /app
COPY package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --no-audit --no-fund --fetch-retries=4 --maxsockets=5 --prefer-offline
COPY index.html vite.config.ts tsconfig.json ./
COPY public public
COPY src src
RUN npm run build
FROM rust:1.97.1-bookworm AS gateway
WORKDIR /build
COPY server/Cargo.* ./
COPY server/vendor vendor
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git --mount=type=cache,target=/build/target mkdir src && echo 'fn main() {}' >src/main.rs && cargo build --release --locked
COPY server/src src
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/usr/local/cargo/git --mount=type=cache,target=/build/target touch src/main.rs && cargo build --release --locked && cp target/release/glass-dms /gateway
FROM debian:bookworm-slim
ENV DATA_DIR=/data
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl libssl3 && rm -rf /var/lib/apt/lists/* && useradd -u 10001 -M mailapp && install -d -o mailapp /data
COPY --from=gateway /gateway /app/glass-dms
COPY --from=ui /app/dist /app/dist
USER mailapp
EXPOSE 8080
HEALTHCHECK --start-period=5s --start-interval=1s --interval=30s --timeout=4s CMD curl -fsS http://localhost:8080/healthz
STOPSIGNAL SIGINT
CMD ["/app/glass-dms"]
