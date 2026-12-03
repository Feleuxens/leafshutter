# Development tasks. Run `just` to list them; see docs/development.md.

set dotenv-load

# `docker compose` (plugin) or `docker-compose` (standalone), whichever exists.
compose := if `docker compose version >/dev/null 2>&1 && echo plugin || echo standalone` == "plugin" { "docker compose" } else { "docker-compose" }
dev_db := compose + " -f deploy/compose.dev.yaml"

# List the tasks.
default:
    @just --list

# Install the web app's dependencies.
setup:
    npm --prefix web ci

# Start the dev database, apply migrations, then run server, worker and web. Ctrl-C stops all.
dev: _require-env db-up
    #!/usr/bin/env bash
    set -euo pipefail
    [ -d web/node_modules ] || npm --prefix web ci
    cargo build --bin leafshutter
    ./target/debug/leafshutter migrate
    trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
    trap 'exit 0' INT TERM
    ./target/debug/leafshutter serve &
    ./target/debug/leafshutter worker &
    # --ignore-lock keeps Astro in the foreground even when it detects a coding
    # agent, so Ctrl-C stops it together with the rest.
    npm --prefix web run dev -- --ignore-lock &
    wait

# Start the dev database and wait until it accepts connections.
db-up:
    {{dev_db}} up -d --wait

# Stop the dev database and keep its data.
db-down:
    {{dev_db}} down

# Delete the dev database and all its data.
db-reset:
    {{dev_db}} down --volumes

# Regenerate the OpenAPI schema and the web app's API types. Run after changing an API route or its types.
gen:
    mkdir -p openapi
    cargo run --quiet --bin leafshutter -- openapi > openapi/openapi.json
    cd web && npx openapi-typescript ../openapi/openapi.json --output src/api/schema.d.ts

# Format Rust and web code.
fmt:
    cargo fmt --all
    npm --prefix web run format

# Check formatting, Clippy, types and lint rules, without changing files.
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    npm --prefix web run format:check
    npm --prefix web run check
    npm --prefix web run lint

# Run the Rust and web tests.
test:
    cargo test --workspace
    npm --prefix web test

# Build the release binary and the web app.
build:
    cargo build --release --bin leafshutter
    npm --prefix web run build

# Everything CI runs, in order.
check: lint test build

_require-env:
    @[ -f .env ] || { echo "error: .env is missing. Create it with: cp .env.example .env" >&2; exit 1; }
