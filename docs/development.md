# Development

At the end of this guide you have Leafshutter running on your computer: the API
server, the background worker and the web app, with a disposable PostgreSQL
database. You also know which checks to run before you commit.

## What you need

- **Rust** through [rustup](https://rustup.rs). The repository's
  `rust-toolchain.toml` selects the right toolchain the first time you build.
- **Node.js** in the version from `web/.nvmrc`. With a version manager such as
  fnm or nvm, run `fnm use` or `nvm use` in `web/`.
- **Docker** with Compose, for the development database. Docker Desktop,
  OrbStack and colima all work, and so does the standalone `docker-compose`
  command.
- **[just](https://just.systems)** to run the development tasks.

## Start Leafshutter

1. Create your local configuration from the example:

   ```sh
   cp .env.example .env
   ```

   The defaults work as they are. Each variable is explained in `.env.example`.

2. Install the web app's dependencies:

   ```sh
   just setup
   ```

3. Start everything:

   ```sh
   just dev
   ```

   The first run downloads the PostgreSQL image and compiles the server, which
   takes a few minutes. When it's ready, the output contains
   `server listening`, `worker started` and the web app's address.

4. Open <http://localhost:4321>. You should see **Leafshutter** and
   **API: ok**.

5. Check that the server reaches the database:

   ```sh
   curl http://localhost:4321/api/ready
   ```

   You should see `{"status":"ready"}`.

To stop everything, press Ctrl-C in the terminal running `just dev`. The
database keeps running in the background and keeps its data; stop it with
`just db-down`.

## How the parts connect

| Part | Address | Started by |
|---|---|---|
| Web app (Astro, development mode) | <http://localhost:4321> | `just dev` |
| API server (`leafshutter serve`) | <http://127.0.0.1:8080> | `just dev` |
| Worker (`leafshutter worker`) | no port | `just dev` |
| PostgreSQL 17 | `127.0.0.1:54329` | `just dev` or `just db-up` |

In development, the web app forwards `/api` and `/media` to the API server, so
the browser talks to one address, as it does behind a reverse proxy in
production. The database listens on port 54329 instead of 5432, so it doesn't
collide with another PostgreSQL on your computer.

## Everyday tasks

Run `just` to list every task.

| Command | What it does |
|---|---|
| `just dev` | Starts the database, applies migrations, then runs the server, worker and web app |
| `just gen` | Regenerates the OpenAPI schema and the web app's API types |
| `just fmt` | Formats Rust and web code |
| `just lint` | Checks formatting, Clippy warnings, TypeScript types and lint rules |
| `just test` | Runs the Rust and web tests |
| `just build` | Builds the release binary and the web app |
| `just check` | Runs `lint`, `test` and `build`, in that order |
| `just db-up` | Starts only the database |
| `just db-down` | Stops the database and keeps its data |
| `just db-reset` | Deletes the database and all its data |

`just db-reset` cannot be undone. Your development data is gone afterwards;
the next `just dev` creates an empty database and applies the migrations again.

## Change the API

The web app talks to the server only through a generated client, so an API
change and its callers can't drift apart.

1. Change the route or its types in `crates/server/src/api/`. Every route is
   registered with `routes!(…)` and described with `#[utoipa::path(…)]`.
2. Regenerate the schema and the web app's types:

   ```sh
   just gen
   ```

   This writes `openapi/openapi.json` and `web/src/api/schema.d.ts`. Never edit
   these two files by hand.

3. Run `just lint`. A type error in `web/` means the change broke a caller:
   fix the caller, not the generated file.

Commit the generated files together with the change. CI fails when they are
out of date.

## Before you commit

Run the checks in this order and fix what each one reports before going on:

1. `just gen`, if you changed an API route or its types.
2. `just fmt` formats the code, so formatting never fails the next step.
3. `just lint` finds type errors, Clippy warnings and lint problems.
4. `just test` runs the tests.
5. `just build` makes sure the release build and the web build succeed.

`just check` runs steps 3 to 5 in one go.

## Use the binary directly

`just dev` runs the `leafshutter` binary with the variables from `.env`. To run
a single subcommand yourself, load `.env` first:

```sh
set -a; . ./.env; set +a
cargo run --bin leafshutter -- migrate
```

`leafshutter --help` lists the subcommands, and `leafshutter serve --help`
lists each setting with its environment variable.

## When something doesn't work

- **`error: .env is missing`:** run `cp .env.example .env`.
- **`cannot listen on 127.0.0.1:8080` or the web app picks another port:**
  another program uses the port. Stop it, or change `LEAFSHUTTER_LISTEN` and
  `LEAFSHUTTER_API_URL` in `.env` to a free port.
- **`cannot reach the database at DATABASE_URL`:** the database isn't running.
  Start it with `just db-up` and check that Docker is running.
