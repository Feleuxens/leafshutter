# syntax=docker/dockerfile:1
#
# Leafshutter's two images, built from one file:
#
#   --target server   The `leafshutter` binary (serve, worker, migrate, …)
#                     with libvips and libultrahdr (compiled here), heif-dec,
#                     ffmpeg and exiftool.
#   --target web      The web app (Astro on Node.js).
#
# Both run as an unprivileged user. CI builds them for linux/amd64.

# --- libvips ---------------------------------------------------------------------
#
# Compiled from the release: Debian 13 ships 8.16, and 8.19 is about 10 %
# faster for the worker's derivatives (benchmarked against Debian's package
# and Alpine's). To update, change both lines below; the checksum is the
# SHA-256 of the release's vips-X.Y.Z.tar.xz.
ARG VIPS_VERSION=8.19.0
ARG VIPS_SHA256=a2eb91459bd12bbe25c5a76e186efb410f56291bec4b8939a40f80228c153464

# --- libultrahdr ------------------------------------------------------------------
#
# Gain-map JPEGs (Ultra HDR, ISO 21496-1): read and written by libvips, and
# `ultrahdr_app` joins HDR derivatives. Debian 13 doesn't package it. To
# update, change both lines; the checksum is the SHA-256 of GitHub's
# vX.Y.Z.tar.gz source archive.
ARG UHDR_VERSION=2.0.2
ARG UHDR_SHA256=aa8d193bb887c348c419780511dd03b374f4e07af8812b6d3f80c8537cf1ef2c

# --- libplacebo -------------------------------------------------------------------
#
# FFmpeg's libplacebo filter tone-maps HDR10 and Dolby Vision videos, and
# applies the colour data Dolby Vision profile 5 needs. FFmpeg 9.1 needs libplacebo 7.351 or later; Debian 13 ships
# 7.349. 7.351 builds against Debian's Vulkan headers (it was made for 1.4.310,
# Debian has 1.4.309); later releases need newer headers. To update, change
# both lines; the checksum is the SHA-256 of code.videolan.org's
# libplacebo-vX.Y.Z.tar.gz archive.
ARG PLACEBO_VERSION=7.351.0
ARG PLACEBO_SHA256=4efe1c8d4da3c61295eb5fdfa50e6037409d8425eb3c15dd86788679c4ce59ee

# --- FFmpeg -----------------------------------------------------------------------
#
# Videos: read with ffprobe, posters and renditions made with ffmpeg. HDR
# videos are tone-mapped by the scaler's colour management, which FFmpeg 8.0
# introduced; Debian 13 ships 7.1. HDR10 and Dolby Vision videos go
# through the libplacebo filter instead, on Mesa's CPU Vulkan driver
# (lavapipe). Built without network protocols. To
# update, change both lines; the checksum is the SHA-256 of
# ffmpeg-X.Y.tar.xz from ffmpeg.org/releases (check its .asc signature).
ARG FFMPEG_VERSION=9.1
ARG FFMPEG_SHA256=1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433

# --- exiftool ---------------------------------------------------------------------
#
# Reads metadata and removes it from originals and downloads. Debian 13 ships
# 13.25, which can't keep Apple's APP10 (AROT) segment while removing other
# metadata: it deletes the segment without moving the MPF offsets, and the
# gain map of Photomator and iPhone JPEGs can't be found any more. It also
# reports the gain curve under another group than the HDR check looks for.
# To update, change both lines; use a production release (see the Changes
# file), and the checksum is the SHA-256 of GitHub's X.Y.tar.gz source
# archive. CI installs the same release, read from these two lines.
ARG EXIFTOOL_VERSION=13.66
ARG EXIFTOOL_SHA256=6441c87a9b169e67fbad46b27b37899da8f0aee9484bdf53d70fcd5fd756aeb8

# --- Rust ---------------------------------------------------------------------

FROM rust:1-slim-trixie AS rust-build
WORKDIR /src
# Passkeys (webauthn-rs) link OpenSSL.
RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*
# The toolchain named in rust-toolchain.toml.
COPY rust-toolchain.toml ./
RUN rustup toolchain install --profile minimal
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY migrations migrations
COPY .sqlx .sqlx
# Queries compile against the committed query data; no database needed.
ENV SQLX_OFFLINE=true
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/src/target,sharing=locked \
    cargo build --release --locked --bin leafshutter \
    && cp target/release/leafshutter /usr/local/bin/leafshutter

# --- libvips build -----------------------------------------------------------

# Staged in /opt/vips, installed into /usr/local in the image: the worker's
# sandbox lets tools read /usr, so they can load it there.
FROM debian:trixie-slim AS vips-build
ARG VIPS_VERSION
ARG VIPS_SHA256
ARG UHDR_VERSION
ARG UHDR_SHA256
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl xz-utils build-essential meson ninja-build pkg-config cmake \
        libglib2.0-dev libexpat1-dev libjpeg62-turbo-dev libpng-dev libspng-dev \
        libwebp-dev libtiff-dev libheif-dev libexif-dev liblcms2-dev libhwy-dev \
        libimagequant-dev libcgif-dev libarchive-dev \
    && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /tmp/uhdr.tar.gz \
        "https://github.com/google/libultrahdr/archive/refs/tags/v${UHDR_VERSION}.tar.gz" \
    && echo "${UHDR_SHA256}  /tmp/uhdr.tar.gz" | sha256sum -c - \
    && tar xzf /tmp/uhdr.tar.gz -C /tmp \
    && cmake -S "/tmp/libultrahdr-${UHDR_VERSION}" -B /tmp/uhdr-build -G Ninja \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/opt/vips -DCMAKE_INSTALL_LIBDIR=lib \
        -DUHDR_BUILD_EXAMPLES=ON -DUHDR_BUILD_TESTS=OFF -DUHDR_BUILD_DEPS=OFF \
    && cmake --build /tmp/uhdr-build \
    && cmake --install /tmp/uhdr-build
ENV PKG_CONFIG_PATH=/opt/vips/lib/pkgconfig
RUN curl -fsSL -o /tmp/vips.tar.xz \
        "https://github.com/libvips/libvips/releases/download/v${VIPS_VERSION}/vips-${VIPS_VERSION}.tar.xz" \
    && echo "${VIPS_SHA256}  /tmp/vips.tar.xz" | sha256sum -c - \
    && tar xJf /tmp/vips.tar.xz -C /tmp \
    && cd "/tmp/vips-${VIPS_VERSION}" \
    && meson setup build --prefix=/opt/vips --libdir=lib --buildtype=release \
        -Dmodules=disabled -Dintrospection=disabled -Ddeprecated=false \
    && meson compile -C build \
    && meson install -C build \
    && rm -rf /opt/vips/include /opt/vips/lib/pkgconfig /opt/vips/share /opt/vips/lib/*.a

# --- libplacebo build ------------------------------------------------------------

# Vulkan only (no OpenGL), shaders compiled with shaderc, Dolby Vision
# support built in. Staged in /opt/placebo.
FROM debian:trixie-slim AS placebo-build
ARG PLACEBO_VERSION
ARG PLACEBO_SHA256
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl build-essential meson ninja-build pkg-config \
        python3 python3-jinja2 libvulkan-dev libshaderc-dev \
    && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /tmp/placebo.tar.gz \
        "https://code.videolan.org/videolan/libplacebo/-/archive/v${PLACEBO_VERSION}/libplacebo-v${PLACEBO_VERSION}.tar.gz" \
    && echo "${PLACEBO_SHA256}  /tmp/placebo.tar.gz" | sha256sum -c - \
    && tar xzf /tmp/placebo.tar.gz -C /tmp \
    && cd "/tmp/libplacebo-v${PLACEBO_VERSION}" \
    && meson setup build --prefix=/opt/placebo --libdir=lib --buildtype=release \
        -Dvulkan=enabled -Dvulkan-registry=/usr/share/vulkan/registry/vk.xml \
        -Dshaderc=enabled -Dglslang=disabled -Dopengl=disabled -Dd3d11=disabled \
        -Dlcms=disabled -Dlibdovi=disabled -Ddovi=enabled -Dxxhash=disabled -Dunwind=disabled \
        -Ddemos=false -Dtests=false \
    && ninja -C build install

# --- FFmpeg build ------------------------------------------------------------

# Only what Leafshutter uses: FFmpeg's own decoders, dav1d for AV1, x264 for
# SDR renditions, x265 (Debian's build has 10-bit) for HDR renditions, and
# the hardware encoders: VAAPI (Intel, AMD), NVENC (NVIDIA, headers only; the
# driver comes from the host) and Intel Quick Sync through oneVPL.
# FFmpeg's libraries are linked in; nothing is autodetected. libplacebo and
# Vulkan are for HDR10 and Dolby Vision videos (see above).
FROM debian:trixie-slim AS ffmpeg-build
ARG FFMPEG_VERSION
ARG FFMPEG_SHA256
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates curl xz-utils build-essential nasm pkg-config \
        zlib1g-dev libx264-dev libx265-dev libdav1d-dev \
        libva-dev libdrm-dev libffmpeg-nvenc-dev libvpl-dev \
        libvulkan-dev libshaderc-dev \
    && rm -rf /var/lib/apt/lists/*
COPY --from=placebo-build /opt/placebo /usr/local
RUN curl -fsSL -o /tmp/ffmpeg.tar.xz \
        "https://ffmpeg.org/releases/ffmpeg-${FFMPEG_VERSION}.tar.xz" \
    && echo "${FFMPEG_SHA256}  /tmp/ffmpeg.tar.xz" | sha256sum -c - \
    && tar xJf /tmp/ffmpeg.tar.xz -C /tmp \
    && cd "/tmp/ffmpeg-${FFMPEG_VERSION}" \
    && ./configure --prefix=/opt/ffmpeg \
        --enable-gpl --enable-libx264 --enable-libx265 --enable-libdav1d --enable-zlib \
        --enable-vaapi --enable-libdrm --enable-ffnvcodec --enable-nvenc --enable-libvpl \
        --enable-vulkan --enable-libplacebo \
        --disable-autodetect --disable-network --disable-ffplay \
        --disable-doc --disable-debug \
    && make -j"$(nproc)" \
    && make install

# --- exiftool download ---------------------------------------------------------

# Plain Perl: the script and its modules, unpacked into /opt/exiftool.
FROM debian:trixie-slim AS exiftool-build
ARG EXIFTOOL_VERSION
ARG EXIFTOOL_SHA256
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
RUN curl -fsSL -o /tmp/exiftool.tar.gz \
        "https://github.com/exiftool/exiftool/archive/refs/tags/${EXIFTOOL_VERSION}.tar.gz" \
    && echo "${EXIFTOOL_SHA256}  /tmp/exiftool.tar.gz" | sha256sum -c - \
    && tar xzf /tmp/exiftool.tar.gz -C /tmp \
    && mkdir -p /opt/exiftool \
    && cp -R "/tmp/exiftool-${EXIFTOOL_VERSION}/exiftool" "/tmp/exiftool-${EXIFTOOL_VERSION}/lib" /opt/exiftool/

FROM debian:trixie-slim AS server
# The tools the worker runs on uploads (always in its sandbox): libvips (from
# the stage above) with the runtime libraries it was built against, HEIC and
# AVIF codecs, libultrahdr's `ultrahdr_app`, libheif's `heif-dec` (reads the
# gain maps of HEIC photos), exiftool and ffmpeg. OpenSSL is for passkeys
# (webauthn-rs), in the server process. For hardware video encoding: libva
# with Mesa's drivers (AMD, older Intel), Intel's media driver from Debian's
# non-free component (full encoding on current Intel graphics) and the oneVPL
# GPU runtime for Quick Sync. libplacebo and Mesa's Vulkan drivers are for
# HDR10 and Dolby Vision videos (lavapipe runs on the CPU, inside the
# sandbox).
RUN sed -i 's/^Components: main$/Components: main non-free/' /etc/apt/sources.list.d/debian.sources \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates libssl3t64 \
        libglib2.0-0t64 libexpat1 libjpeg62-turbo libpng16-16t64 libspng0 \
        libwebp7 libwebpmux3 libwebpdemux2 libtiff6 libheif1 libexif12 liblcms2-2 \
        libhwy1t64 libimagequant0 libcgif0 libarchive13t64 \
        libheif-plugin-aomenc \
        libheif-plugin-libde265 \
        libheif-examples \
        perl \
        zlib1g libx264-164 libx265-215 libdav1d7 \
        libva2 libva-drm2 libdrm2 mesa-va-drivers \
        libvpl2 libmfx-gen1.2 intel-media-va-driver-non-free \
        libshaderc1 libvulkan1 mesa-vulkan-drivers \
    && rm -rf /var/lib/apt/lists/*
COPY --from=vips-build /opt/vips /usr/local
COPY --from=placebo-build /opt/placebo/lib/libplacebo.so* /usr/local/lib/
COPY --from=ffmpeg-build /opt/ffmpeg/bin/ffmpeg /opt/ffmpeg/bin/ffprobe /usr/local/bin/
# exiftool finds its modules next to the script, following the link.
COPY --from=exiftool-build /opt/exiftool /usr/local/lib/exiftool
RUN ln -s /usr/local/lib/exiftool/exiftool /usr/local/bin/exiftool
# Every library libvips needs must be installed: fail the build otherwise.
RUN ldconfig \
    && if ldd /usr/local/lib/libvips.so.42 /usr/local/bin/vips | grep "not found"; then exit 1; fi \
    && vips --version \
    && vips -l | grep -q heifsave \
    && vips -l | grep -q uhdrsave \
    && command -v ultrahdr_app heif-dec \
    && if ldd /usr/local/bin/ffmpeg /usr/local/bin/ffprobe | grep "not found"; then exit 1; fi \
    && ffmpeg -hide_banner -h filter=scale | grep -q intent \
    && ffmpeg -hide_banner -h filter=libplacebo | grep -q apply_dolbyvision \
    && ffmpeg -hide_banner -h encoder=libx265 | grep -q yuv420p10le \
    && ffmpeg -hide_banner -encoders | grep -q hevc_vaapi \
    && ffmpeg -hide_banner -encoders | grep -q hevc_nvenc \
    && ffmpeg -hide_banner -encoders | grep -q hevc_qsv \
    && exiftool -listd | grep -qw AROT
# User and group 10001, the default of LEAFSHUTTER_UID and LEAFSHUTTER_GID.
RUN groupadd --system --gid 10001 leafshutter \
    && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent --shell /usr/sbin/nologin leafshutter \
    && mkdir -p /data/media /data/uploads \
    && chown leafshutter:leafshutter /data/media /data/uploads
COPY --from=rust-build /usr/local/bin/leafshutter /usr/local/bin/leafshutter
# Starts as root only to give the data folders to Leafshutter's user
# (LEAFSHUTTER_UID, LEAFSHUTTER_GID; 10001 by default), then runs Leafshutter
# as that user. With Compose `user:`, it runs as that user from the start.
COPY --chmod=755 deploy/entrypoint.sh /usr/local/bin/leafshutter-entrypoint
ENV LEAFSHUTTER_MEDIA_DIR=/data/media \
    LEAFSHUTTER_UPLOAD_DIR=/data/uploads \
    LEAFSHUTTER_LISTEN=0.0.0.0:8080 \
    LEAFSHUTTER_HEARTBEAT_FILE=/tmp/leafshutter-worker.heartbeat
EXPOSE 8080
# `serve`: asks /api/ready. `worker`: checks its heartbeat file.
HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 \
    CMD ["leafshutter-entrypoint", "healthcheck"]
ENTRYPOINT ["leafshutter-entrypoint"]
CMD ["serve"]

# --- Web ------------------------------------------------------------------------

FROM node:26-trixie-slim AS web-build
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN --mount=type=cache,target=/root/.npm npm ci
COPY web/ ./
RUN npm run build && npm prune --omit=dev

FROM node:26-trixie-slim AS web
ENV NODE_ENV=production \
    HOST=0.0.0.0 \
    PORT=4321
WORKDIR /app
COPY --from=web-build /web/package.json ./
COPY --from=web-build /web/node_modules node_modules
COPY --from=web-build /web/dist dist
USER node
EXPOSE 4321
HEALTHCHECK --interval=30s --timeout=10s --start-period=20s --retries=3 \
    CMD ["node", "-e", "fetch('http://127.0.0.1:4321/health').then((r) => process.exit(r.ok ? 0 : 1), () => process.exit(1))"]
CMD ["node", "dist/server/entry.mjs"]
