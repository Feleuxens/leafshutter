# Development tasks. Run `just` to list them; see docs/development.md.
# CI runs the same recipes, so a failing CI step names the command to run here.

set dotenv-load

# `docker compose` (plugin) or `docker-compose` (standalone), whichever exists.
compose := if `docker compose version >/dev/null 2>&1 && echo plugin || echo standalone` == "plugin" { "docker compose" } else { "docker-compose" }
dev_db := compose + " -f deploy/compose.dev.yaml"
test_db := compose + " -f deploy/compose.test.yaml"

# List the tasks.
default:
    @just --list

# Create .env with a new secret key (if it doesn't exist yet) and install the web app's dependencies.
setup:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f .env ]; then
        key="$(openssl rand -base64 32)"
        sed "s|^LEAFSHUTTER_SECRET_KEY=.*|LEAFSHUTTER_SECRET_KEY=${key}|" .env.example > .env
        echo "Created .env with a new secret key."
    fi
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

# Create the owner account in the dev database. Asks for name, username, email and password.
create-owner: _require-env db-up
    cargo run --quiet --bin leafshutter -- migrate
    cargo run --quiet --bin leafshutter -- create-owner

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

# Refresh the SQLx query data in .sqlx/ from the dev database. Run after changing a SQL query.
prepare: _require-env db-up
    # sqlx-cli applies the migrations, because the binary itself may not build
    # until the query data is refreshed.
    cargo sqlx migrate run
    SQLX_OFFLINE=false cargo sqlx prepare --workspace -- --all-targets

# Format Rust and web code.
fmt:
    cargo fmt --all
    npm --prefix web run format

# Check formatting, Clippy, types and lint rules, without changing files.
lint: lint-rust lint-web

# Check Rust formatting and Clippy warnings.
lint-rust:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings

# Check web formatting, types and lint rules.
lint-web:
    npm --prefix web run format:check
    npm --prefix web run check
    npm --prefix web run lint

# Run the Rust and web tests.
test: test-rust test-web

# Run the Rust tests. Starts the throwaway test database unless TEST_DATABASE_URL points elsewhere.
test-rust: _test-db-up
    # The media tests run tools through the binary's sandbox subcommand.
    cargo build --bin leafshutter
    DATABASE_URL="${TEST_DATABASE_URL}" cargo test --workspace

# Run the web tests.
test-web:
    npm --prefix web test

# Check dependency licences and security advisories.
deny:
    cargo deny check

# Build the release binary and the web app.
build:
    cargo build --release --bin leafshutter
    npm --prefix web run build

# Everything CI runs, in order.
check: lint test deny build

# Stop the test database.
test-db-down:
    {{test_db}} down

# Stop the dev and test databases. Dev data is kept.
down: db-down test-db-down

_require-env:
    @[ -f .env ] || { echo "error: .env is missing. Create it with: just setup" >&2; exit 1; }

# CI provides its own database and sets LEAFSHUTTER_CI.
_test-db-up:
    @[ -n "${LEAFSHUTTER_CI:-}" ] || {{test_db}} up -d --wait
