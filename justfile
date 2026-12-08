# Development tasks. Run `just` to list them; see docs/development.md.
# CI runs the same recipes, so a failing CI step names the command to run here.

set dotenv-load

# `docker compose` (plugin) or `docker-compose` (standalone), whichever exists.
compose := if `docker compose version >/dev/null 2>&1 && echo plugin || echo standalone` == "plugin" { "docker compose" } else { "docker-compose" }
# The dev and test databases (services postgres and postgres-test).
dev_db := compose + " -f deploy/compose.dev.yaml"

# tusd receives uploads. In development it runs natively, next to the server:
# its file locking doesn't work on folders Docker shares from macOS.
tusd_version := "v2.10.4"
tusd := ".data/bin/tusd"

# List the tasks.
default:
    @just --list

# Create .env with a new secret key (if it doesn't exist yet) and install the web app's dependencies.
setup:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f .env ]; then
        key="$(openssl rand -base64 32)"
        hook="$(openssl rand -hex 32)"
        sed -e "s|^LEAFSHUTTER_SECRET_KEY=.*|LEAFSHUTTER_SECRET_KEY=${key}|" \
            -e "s|^LEAFSHUTTER_HOOK_SECRET=.*|LEAFSHUTTER_HOOK_SECRET=${hook}|" .env.example > .env
        echo "Created .env with a new secret key."
    fi
    mkdir -p .data/uploads .data/media
    npm --prefix web ci
    just _tusd

# Start the dev database, apply migrations, then run server, worker and web (--public: reachable from your network). Ctrl-C stops all.
dev *flags: _require-env db-up
    #!/usr/bin/env bash
    set -euo pipefail
    # Only the web app needs to be reachable: it forwards API, media and upload
    # requests to the server and tusd, which stay on the loopback interface.
    web_host=()
    for flag in {{flags}}; do
        case "$flag" in
            --public) web_host=(--host 0.0.0.0) ;;
            *) echo "Unknown option: $flag (known: --public)" >&2; exit 2 ;;
        esac
    done
    mkdir -p .data/uploads .data/media
    [ -d web/node_modules ] || npm --prefix web ci
    cargo build --bin leafshutter
    ./target/debug/leafshutter migrate
    trap 'kill $(jobs -p) 2>/dev/null || true' EXIT
    trap 'exit 0' INT TERM
    [ -x {{tusd}} ] || just _tusd
    ./target/debug/leafshutter serve &
    ./target/debug/leafshutter worker &
    {{tusd}} -host 127.0.0.1 -port 1080 -base-path /upload/ -behind-proxy \
        -upload-dir .data/uploads -disable-download -disable-cors \
        -show-greeting=false -expose-metrics=false \
        -hooks-http "http://127.0.0.1:8080/api/internal/tusd?secret=${LEAFSHUTTER_HOOK_SECRET}" \
        -hooks-enabled-events pre-create,pre-finish,post-finish,post-terminate \
        -hooks-http-timeout 300s -hooks-http-size-limit 65536 &
    # --ignore-lock keeps Astro in the foreground even when it detects a coding
    # agent, so Ctrl-C stops it together with the rest.
    npm --prefix web run dev -- --ignore-lock ${web_host[@]+"${web_host[@]}"} &
    wait

# Create the owner account in the dev database. Asks for name, username, email and password.
create-owner: _require-env db-up
    cargo run --quiet --bin leafshutter -- migrate
    cargo run --quiet --bin leafshutter -- create-owner

# Download tusd for this machine, checked against deploy/tusd.sha256.
_tusd:
    #!/usr/bin/env bash
    set -euo pipefail
    case "$(uname -s)-$(uname -m)" in
        Darwin-arm64) asset=tusd_darwin_arm64.zip ;;
        Darwin-x86_64) asset=tusd_darwin_amd64.zip ;;
        Linux-x86_64) asset=tusd_linux_amd64.tar.gz ;;
        Linux-aarch64) asset=tusd_linux_arm64.tar.gz ;;
        *) echo "error: no tusd download for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
    esac
    expected="$(grep " ${asset}$" deploy/tusd.sha256 | cut -d' ' -f1)"
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    curl -fsSL -o "$tmp/$asset" "https://github.com/tus/tusd/releases/download/{{tusd_version}}/$asset"
    actual="$(shasum -a 256 "$tmp/$asset" | cut -d' ' -f1)"
    if [ "$actual" != "$expected" ]; then
        echo "error: $asset has checksum $actual, expected $expected" >&2
        exit 1
    fi
    case "$asset" in
        *.zip) unzip -q -o "$tmp/$asset" -d "$tmp" ;;
        *) tar -xzf "$tmp/$asset" -C "$tmp" ;;
    esac
    mkdir -p "$(dirname {{tusd}})"
    install -m 755 "$(find "$tmp" -type f -name tusd | head -1)" {{tusd}}
    echo "Installed tusd {{tusd_version}} at {{tusd}}."

# Start the dev database and wait until it accepts connections.
db-up:
    {{dev_db}} up -d --wait postgres

# Stop the dev database and keep its data.
db-down:
    {{dev_db}} stop postgres

# Delete the dev database and all its data. Also stops the test database.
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
test: test-rust test-web test-scripts

# Run the Rust tests. Starts the throwaway test database unless TEST_DATABASE_URL points elsewhere.
test-rust: _test-db-up
    # The media tests run tools through the binary's sandbox subcommand.
    cargo build --bin leafshutter
    DATABASE_URL="${TEST_DATABASE_URL}" cargo test --workspace

# Run the web tests.
test-web:
    npm --prefix web test

# Test the CI scripts that tag and release images (Python standard library only).
test-scripts:
    python3 -m unittest discover -s scripts/ci

# Check dependency licences and security advisories.
deny:
    cargo deny check

# Build the release binary and the web app.
build:
    cargo build --release --bin leafshutter
    npm --prefix web run build

# Everything CI runs, in order.
check: lint check-config test deny build

# Check that docs/configuration.md lists every environment variable the code reads.
check-config:
    python3 scripts/ci/check_config_reference.py

# Stop the test database.
test-db-down:
    {{dev_db}} rm --stop --force postgres-test

# Stop the dev and test databases. Dev data is kept.
down:
    {{dev_db}} down

_require-env:
    @[ -f .env ] || { echo "error: .env is missing. Create it with: just setup" >&2; exit 1; }

# CI provides its own database and sets LEAFSHUTTER_CI.
_test-db-up:
    @[ -n "${LEAFSHUTTER_CI:-}" ] || {{dev_db}} up -d --wait postgres-test
