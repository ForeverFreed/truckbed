# syntax=docker/dockerfile:1
# MyFlix server image. Build from the repo root:
#   docker build -f docker/Dockerfile -t ghcr.io/foreverfreed/myflix:dev .
# Multi-arch (CI): docker buildx build --platform linux/amd64,linux/arm64 -f docker/Dockerfile .

# ---- web UI -------------------------------------------------------------------------------
FROM node:24-bookworm-slim AS ui
WORKDIR /src
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY apps/ui/package.json apps/ui/
COPY packages/api-client-ts/package.json packages/api-client-ts/
RUN pnpm install --frozen-lockfile
COPY apps/ui apps/ui
COPY packages packages
RUN pnpm --filter @myflix/ui build

# ---- server -------------------------------------------------------------------------------
FROM rust:1.100-bookworm AS server
WORKDIR /src
# Optional project TMDB key baked into the binary (--build-arg MYFLIX_TMDB_API_KEY=...).
ARG MYFLIX_TMDB_API_KEY=
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=ui /src/apps/ui/dist apps/ui/dist
RUN cargo build --release --locked -p myflix-server --features embed-ui \
    && cp target/release/myflix-server /usr/local/bin/myflix-server

# ---- runtime ------------------------------------------------------------------------------
FROM debian:bookworm-slim
# ffprobe/ffmpeg: Debian's build for now (stream analysis in Phase 1); Phase 2 replaces it with
# a pinned build with every HW backend. tini reaps child processes and forwards signals;
# setpriv (util-linux) drops root to PUID/PGID in the entrypoint.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini ffmpeg \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1000 myflix \
    && useradd --uid 1000 --gid 1000 --no-create-home --home-dir /data --shell /usr/sbin/nologin myflix \
    && mkdir -p /config /data /cache \
    && chown myflix:myflix /config /data /cache

COPY --from=server /usr/local/bin/myflix-server /usr/local/bin/myflix-server
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh

ENV MYFLIX_CONFIG_DIR=/config \
    MYFLIX_DATA_DIR=/data \
    MYFLIX_CACHE_DIR=/cache \
    MYFLIX__SERVER__BIND=0.0.0.0:8420

VOLUME ["/config", "/data", "/cache"]
EXPOSE 8420
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["myflix-server", "healthcheck"]

LABEL org.opencontainers.image.title="MyFlix" \
      org.opencontainers.image.description="Open-source media server" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/ForeverFreed/myflix"

ENTRYPOINT ["tini", "--", "entrypoint.sh"]
CMD ["myflix-server"]
