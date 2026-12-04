# syntax=docker/dockerfile:1
# TruckBed server image. Build from the repo root:
#   docker build -f docker/Dockerfile -t ghcr.io/foreverfreed/truckbed:dev .
# Multi-arch (CI): docker buildx build --platform linux/amd64,linux/arm64 -f docker/Dockerfile .

# ---- web UI -------------------------------------------------------------------------------
FROM node:24-trixie-slim AS ui
WORKDIR /src
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY apps/ui/package.json apps/ui/
COPY packages/api-client-ts/package.json packages/api-client-ts/
RUN pnpm install --frozen-lockfile
COPY apps/ui apps/ui
COPY packages packages
RUN pnpm --filter @truckbed/ui build

# ---- server -------------------------------------------------------------------------------
FROM rust:1.100-trixie AS server
WORKDIR /src
# TruckBed ships with its project TMDB key; --build-arg TRUCKBED_TMDB_API_KEY=... replaces it
# (e.g. for a fork with its own key).
ARG TRUCKBED_TMDB_API_KEY=
# cargo-about collects the licence texts of the server's crates (dev/scripts/notices.sh). A release
# binary, pinned by checksum; dev/Dockerfile installs the same one.
ARG CARGO_ABOUT=0.9.3
RUN case "$(dpkg --print-architecture)" in \
        amd64) triple=x86_64-unknown-linux-musl sum=3ad1e94ea1e63d69d1961f4fb15ccbbe9575d906111f96d2cb4dce6df48f71b4 ;; \
        arm64) triple=aarch64-unknown-linux-musl sum=eb4d9ff6ebd2518152a8308729431a04b3836e71d2bd5ead7aea69f91a71162e ;; \
        *) echo "no cargo-about build for this architecture" >&2; exit 1 ;; \
    esac \
    && curl -4 -sSfL -o /tmp/cargo-about.tar.gz \
        "https://github.com/EmbarkStudios/cargo-about/releases/download/${CARGO_ABOUT}/cargo-about-${CARGO_ABOUT}-${triple}.tar.gz" \
    && echo "${sum}  /tmp/cargo-about.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/cargo-about.tar.gz -C /usr/local/cargo/bin --strip-components=1 \
        "cargo-about-${CARGO_ABOUT}-${triple}/cargo-about" \
    && rm /tmp/cargo-about.tar.gz
COPY Cargo.toml Cargo.lock about.toml ./
COPY crates crates
# The plugin host generates its bindings from plugin-api/wit at compile time.
COPY plugin-api/wit plugin-api/wit
COPY dev/scripts/notices.sh dev/scripts/third-party-server.hbs dev/scripts/
COPY --from=ui /src/apps/ui/dist apps/ui/dist
# The crates' licence notices go into the UI build before the binary embeds it.
RUN dev/scripts/notices.sh \
    && cargo build --release --locked -p truckbed-server --features embed-ui \
    && cp target/release/truckbed-server /usr/local/bin/truckbed-server

# ---- runtime ------------------------------------------------------------------------------
FROM debian:trixie-slim
# ffmpeg/ffprobe: Debian's build (VAAPI, NVENC, libass, zscale), plus the VAAPI drivers (AMD:
# Mesa; Intel: iHD, which Debian builds for amd64 only). tini reaps child processes and forwards
# signals; setpriv (util-linux) drops root to PUID/PGID in the entrypoint.
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini ffmpeg \
        mesa-va-drivers vainfo \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
        apt-get install -y --no-install-recommends intel-media-va-driver; fi \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 1000 truckbed \
    && useradd --uid 1000 --gid 1000 --no-create-home --home-dir /config --shell /usr/sbin/nologin truckbed \
    && mkdir -p /config /cache \
    && chown truckbed:truckbed /config /cache

COPY --from=server /usr/local/bin/truckbed-server /usr/local/bin/truckbed-server
COPY docker/entrypoint.sh /usr/local/bin/entrypoint.sh

# One volume for all state: settings, database, images and plugins all live in /config.
# /cache (transcodes) is disposable and deliberately not a volume: mount a tmpfs there.
ENV TRUCKBED_CONFIG_DIR=/config \
    TRUCKBED_DATA_DIR=/config \
    TRUCKBED_CACHE_DIR=/cache \
    TRUCKBED__SERVER__BIND=0.0.0.0:8420

VOLUME ["/config"]
EXPOSE 8420
HEALTHCHECK --interval=30s --timeout=5s --start-period=20s --retries=3 \
    CMD ["truckbed-server", "healthcheck"]

LABEL org.opencontainers.image.title="TruckBed" \
      org.opencontainers.image.description="Open-source media server" \
      org.opencontainers.image.licenses="GPL-3.0-or-later" \
      org.opencontainers.image.source="https://github.com/ForeverFreed/truckbed"

ENTRYPOINT ["tini", "--", "entrypoint.sh"]
CMD ["truckbed-server"]