# The TruckBed dev image: Rust + Node/pnpm + ffmpeg + headless Chromium, for what depends on the
# machine (the real-tool tests, the browser tests, the licence notices) and for running any tool
# sandboxed. The quick check runs on the host toolchain. dev/truckbed shows how this image is run.
# The Rust and Node versions match rust-toolchain.toml and .node-version (check.sh compares them).
FROM node:26-trixie AS node

FROM rust:1.100-trixie

COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/corepack/dist/corepack.js /usr/local/bin/corepack \
    && ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
    && ln -s ../lib/node_modules/npm/bin/npx-cli.js /usr/local/bin/npx \
    && corepack enable --install-directory /usr/local/bin pnpm

# IPv6 from build containers is unreliable on this host; force IPv4 for apt.
# VAAPI drivers (AMD: Mesa; Intel: iHD, which Debian builds for amd64 only) and vainfo: only
# used when a GPU is passed in (TRUCKBED_DEV_VAAPI=1). The X/GTK/NSS libraries are what headless Chromium
# needs: the UI's Chromium 85 smoke test (dev/scripts/chromium85.sh) and Playwright. The MinGW-w64
# C compiler is for check.sh's Windows-target clippy: some build scripts compile C even for a check
# (only its win32-threads flavour: the gcc-mingw-w64-x86-64 package adds a second ~200 MB one).
RUN echo 'Acquire::ForceIPv4 "true";' > /etc/apt/apt.conf.d/99force-ipv4 \
    && apt-get update \
    && apt-get install -y --no-install-recommends ffmpeg jq unzip \
        mesa-va-drivers vainfo \
        libnss3 libatk1.0-0t64 libatk-bridge2.0-0t64 libxcomposite1 libxdamage1 libxtst6 \
        libxrandr2 libxkbcommon0 libcups2t64 libatspi2.0-0t64 libgtk-3-0t64 libgbm1 \
        libasound2t64 fonts-dejavu-core \
        gcc-mingw-w64-x86-64-win32 \
    && if [ "$(dpkg --print-architecture)" = amd64 ]; then \
        apt-get install -y --no-install-recommends intel-media-va-driver; fi \
    && rm -rf /var/lib/apt/lists/*

# wasm32-wasip2: plugins (plugin-api/) are WebAssembly components.
# x86_64-pc-windows-gnu (with the MinGW-w64 C compiler above): check.sh lints the workspace's
# Windows build.
RUN rustup component add rustfmt clippy && rustup target add wasm32-wasip2 x86_64-pc-windows-gnu

# cargo-deny checks dependency licences (deny.toml). A release binary, pinned by checksum.
ARG CARGO_DENY=0.22.3
RUN case "$(dpkg --print-architecture)" in \
        amd64) triple=x86_64-unknown-linux-musl sum=f035cdae94653ba549241b4ef9e442b35649e9f7f5c1ee462381571763a9ff8c ;; \
        arm64) triple=aarch64-unknown-linux-musl sum=7058ed596d0c395c793f8b9da2a5f9c1701bcf80988bead0e3774b30fc15b68d ;; \
        *) echo "no cargo-deny build for this architecture" >&2; exit 1 ;; \
    esac \
    && curl -4 -sSfL -o /tmp/cargo-deny.tar.gz \
        "https://github.com/EmbarkStudios/cargo-deny/releases/download/${CARGO_DENY}/cargo-deny-${CARGO_DENY}-${triple}.tar.gz" \
    && echo "${sum}  /tmp/cargo-deny.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/cargo-deny.tar.gz -C /usr/local/cargo/bin --strip-components=1 \
        "cargo-deny-${CARGO_DENY}-${triple}/cargo-deny" \
    && rm /tmp/cargo-deny.tar.gz

# cargo-about collects the licence texts of the server's crates (dev/scripts/notices.sh). A release
# binary, pinned by checksum; docker/Dockerfile installs the same one.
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

# The container runs as the host uid, so the shared caches must be world-writable.
# RUSTUP_TOOLCHAIN: the repo's rust-toolchain.toml names a channel (major.minor), not the installed
# toolchain (major.minor.patch); without it rustup would try to install that channel into the read-only
# RUSTUP_HOME. dev/truckbed mounts the host's pnpm store and points npm_config_store_dir at it.
ENV RUSTUP_TOOLCHAIN=${RUST_VERSION} \
    CARGO_HOME=/state/home/.cargo \
    CARGO_TARGET_DIR=/state/target \
    PNPM_HOME=/state/home/.pnpm \
    npm_config_store_dir=/state/home/.pnpm-store \
    COREPACK_HOME=/state/home/.corepack \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    PATH=/usr/local/cargo/bin:$PATH

WORKDIR /src