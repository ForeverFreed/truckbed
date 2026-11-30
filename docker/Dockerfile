# syntax=docker/dockerfile:1
# Nitrate server image. Build from the repo root:
#   docker build -f docker/Dockerfile -t ghcr.io/foreverfreed/nitrate:dev .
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
RUN pnpm --filter @nitrate/ui build

# ---- server -------------------------------------------------------------------------------
FROM rust:1.100-bookworm AS server
WORKDIR /src
# Optional project TMDB key baked into the binary (--build-arg NITRATE_TMDB_API_KEY=...).
ARG NITRATE_TMDB_API_KEY=
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=ui /src/apps/ui/dist apps/ui/dist
RUN cargo build --release --locked -p nitrate-server --features embed-ui \
    && cp target/release/nitrate-server /usr/local/bin/nitrate-server

# ---- runtime ------------------------------------------------------------------------------
FROM debian:bookworm-slim
# ffmpeg/ffprobe: Debian's build (VAAPI, NVENC, libass, zscale). VAAPI drivers (AMD: Mesa,
# Intel: iHD) come from bookworm-backports, because bookworm's Mesa 22.3 doesn't know current
# GPUs. tini reaps child processes and forwards signals; setpriv (util-linux) drops root to
# PUID/PGID in the entrypoint.
RUN echo 'deb http://deb.debian.org/debian bookworm-backports main' \
        > /etc/apt/sources.list.d/backports.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini ffmpeg \
    && apt-get install -y --no-install-recommends -t bookworm-backports \
        mesa-va-drivers vainfo intel-media-va-driver \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1000 nitrate \
    && useradd --uid 1000 --gid 1000 --no-create-home --home-dir /data --shell /usr/sbin/nologin nitrate \
    && mkdir -p /config /data /cache \
    && chown nitrate:nitrate /config /data /cache

COPY --from=server /usr/local/bin/nitrate-server /usr/local/bin/nitrate-server
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh

ENV NITRATE_CONFIG_DIR=/config \
    NITRATE_DATA_DIR=/data \
    NITRATE_CACHE_DIR=/cache \
    NITRATE__SERVER__BIND=0.0.0.0:8420

VOLUME ["/config", "/data", "/cache"]
EXPOSE 8420
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["nitrate-server", "healthcheck"]

LABEL org.opencontainers.image.title="Nitrate" \
      org.opencontainers.image.description="Open-source media server" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/ForeverFreed/nitrate"

ENTRYPOINT ["tini", "--", "entrypoint.sh"]
CMD ["nitrate-server"]