# Sandboxed Nitrate dev toolchain: Rust + Node/pnpm + ffmpeg (for the sample-media generator).
# Nothing is installed on the host. dev/nitrate shows how this image is run.
FROM node:24-trixie AS node

FROM rust:1.100-trixie

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && corepack enable --install-directory /usr/local/bin pnpm

# IPv6 from build containers is unreliable on this host; force IPv4 for apt.
# VAAPI drivers (AMD: Mesa; Intel: iHD, which Debian builds for amd64 only) and vainfo: only
# used when a GPU is passed in (NITRATE_DEV_VAAPI=1). The X/GTK/NSS libraries are what headless Chromium
# needs: the UI's Chromium 85 smoke test (dev/scripts/chromium85.sh) and Playwright.
RUN echo 'Acquire::ForceIPv4 "true";' > /etc/apt/apt.conf.d/99force-ipv4 \
    && apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg jq unzip \
        mesa-va-drivers vainfo \
        libnss3 libatk1.0-0t64 libatk-bridge2.0-0t64 libxcomposite1 libxdamage1 libxtst6 \
        libxrandr2 libxkbcommon0 libcups2t64 libatspi2.0-0t64 libgtk-3-0t64 libgbm1 \
        libasound2t64 fonts-dejavu-core \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
        apt-get install -y --no-install-recommends intel-media-va-driver; fi \
    && rm -rf /var/lib/apt/lists/*

# wasm32-wasip2: plugins (plugin-api/) are WebAssembly components.
RUN rustup component add rustfmt clippy && rustup target add wasm32-wasip2

# The container runs as the host uid, so the shared caches must be world-writable.
ENV CARGO_HOME=/state/home/.cargo \
    CARGO_TARGET_DIR=/state/target \
    PNPM_HOME=/state/home/.pnpm \
    npm_config_store_dir=/state/home/.pnpm-store \
    COREPACK_HOME=/state/home/.corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    PATH=/usr/local/cargo/bin:$PATH

WORKDIR /src