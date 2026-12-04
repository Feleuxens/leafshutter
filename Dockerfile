# syntax=docker/dockerfile:1
#
# Leafshutter's two images, built from one file:
#
#   --target server   The `leafshutter` binary (serve, worker, migrate, …)
#                     with vips, ffmpeg and exiftool for the worker.
#   --target web      The web app (Astro on Node.js).
#
# Both run as an unprivileged user. CI builds them for linux/amd64.

# --- Rust ---------------------------------------------------------------------

FROM rust:1-slim-trixie AS rust-build
WORKDIR /src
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

FROM debian:trixie-slim AS server
# The tools the worker runs on uploads (always in its sandbox): vips with
# HEIC/AVIF support, exiftool and ffmpeg.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        libvips-tools \
        libheif-plugin-aomenc \
        libheif-plugin-libde265 \
        libimage-exiftool-perl \
        ffmpeg \
    && rm -rf /var/lib/apt/lists/*
RUN useradd --system --uid 10001 --user-group --home-dir /nonexistent --shell /usr/sbin/nologin leafshutter \
    && mkdir -p /data/media /data/uploads \
    && chown leafshutter:leafshutter /data/media /data/uploads
COPY --from=rust-build /usr/local/bin/leafshutter /usr/local/bin/leafshutter
USER leafshutter
ENV LEAFSHUTTER_MEDIA_DIR=/data/media \
    LEAFSHUTTER_UPLOAD_DIR=/data/uploads \
    LEAFSHUTTER_LISTEN=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["leafshutter"]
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
CMD ["node", "dist/server/entry.mjs"]
