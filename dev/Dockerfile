# Sandboxed Nitrate dev toolchain: Rust + Node/pnpm + ffmpeg (for the sample-media generator).
# Nothing is installed on the host. dev/mf shows how this image is run.
FROM node:24-bookworm AS node

FROM rust:1.100-bookworm

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && corepack enable --install-directory /usr/local/bin pnpm

# IPv6 from build containers is unreliable on this host; force IPv4 for apt.
# VAAPI drivers come from bookworm-backports: bookworm's Mesa 22.3 predates current GPUs
# (e.g. RDNA 3.5 laptops). Only used when a GPU is passed in (MF_VAAPI=1).
RUN echo 'Acquire::ForceIPv4 "true";' > /etc/apt/apt.conf.d/99force-ipv4 \
    && echo 'deb http://deb.debian.org/debian bookworm-backports main' \
        > /etc/apt/sources.list.d/backports.list \
    && apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg jq \
    && apt-get install -y --no-install-recommends -t bookworm-backports \
        mesa-va-drivers vainfo intel-media-va-driver \
    && rm -rf /var/lib/apt/lists/*

RUN rustup component add rustfmt clippy

# The container runs as the host uid, so the shared caches must be world-writable.
ENV CARGO_HOME=/state/home/.cargo \
    CARGO_TARGET_DIR=/state/target \
    PNPM_HOME=/state/home/.pnpm \
    npm_config_store_dir=/state/home/.pnpm-store \
    COREPACK_HOME=/state/home/.corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    PATH=/usr/local/cargo/bin:$PATH

WORKDIR /src