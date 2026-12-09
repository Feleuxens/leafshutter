# Development

At the end of this guide you have Leafshutter running on your computer: the API
server, the background worker and the web app, with a disposable PostgreSQL
database. You also know which checks to run before you commit.

## What you need

- **Rust** through [rustup](https://rustup.rs). The repository's
  `rust-toolchain.toml` selects the right toolchain the first time you build.
- **OpenSSL** headers, for passkeys (webauthn-rs links OpenSSL). On macOS:
  `brew install openssl@3 pkg-config`. On Debian or Ubuntu:
  `sudo apt install libssl-dev pkg-config`.
- **Node.js** in the version from `web/.nvmrc`. With a version manager such as
  fnm or nvm, run `fnm use` or `nvm use` in `web/`.
- **Docker** with Compose, for the development database. Docker Desktop,
  OrbStack and colima all work, and so does the standalone `docker-compose`
  command.
- **[just](https://just.systems)** to run the development tasks.
- **vips**, **exiftool** and **FFmpeg**, which the worker runs on uploaded
  files. On macOS: `brew install vips exiftool ffmpeg`. On Debian or Ubuntu:
  `sudo apt install libvips-tools libimage-exiftool-perl libheif-plugin-aomenc libheif-plugin-libde265 ffmpeg`
  (the two plugins add AVIF output and HEIC input).
- **A current exiftool**, for Apple HDR photos. Homebrew's is new enough.
  Debian 13 and Ubuntu 24.04 ship an older one, which deletes the gain curve of
  Photomator and iPhone JPEGs when it removes metadata: removals and
  full-resolution downloads of these photos then fail with "the gain map image
  can't be read", and so do the tests for them. Install the release the
  `Dockerfile` names (`EXIFTOOL_VERSION`) instead, as the CI workflow does.
- **FFmpeg 8.0 or later**, for HDR videos: it is the first version that
  tone-maps them. Homebrew's is new enough. Debian 13 and Ubuntu 24.04 ship an
  older one; the server image builds its own (see the `Dockerfile`). With an
  older FFmpeg, SDR videos work, HDR videos fail with a message that names the
  version, and the HDR video tests are skipped with a message. HDR10 and
  Dolby Vision videos are tone-mapped with FFmpeg's `libplacebo` filter, which
  needs a Vulkan driver usable without a graphics device, such as Mesa's
  lavapipe. The server image has both. Homebrew's FFmpeg has no libplacebo;
  these videos are then tone-mapped by the scaler, darker and, for Dolby
  Vision profile 5, with wrong colours.
- **HDR tools**, for HDR photos: vips 8.18 or later built with libultrahdr,
  `ultrahdr_app` and `heif-dec`. On macOS, `brew install vips` brings all of
  them (libultrahdr and libheif are dependencies). Debian 13 and Ubuntu 24.04
  ship an older vips and no libultrahdr; the server image builds both (see the
  `Dockerfile`). Without these tools, HDR photos are processed as SDR photos
  and the HDR tests are skipped with a message.
- **sqlx-cli** and **cargo-deny**, for the database query check and the
  dependency check:

  ```sh
  cargo install --locked sqlx-cli --no-default-features --features rustls,postgres
  cargo install --locked cargo-deny
  ```

## Start Leafshutter

1. Create your local configuration and install the web app's dependencies:

   ```sh
   just setup
   ```

   You should see `Created .env with a new secret key.` and
   `Installed tusd v2.10.4 at .data/bin/tusd.` The `.env` file holds your
   local settings; each variable is explained in `.env.example`. The defaults
   work as they are.

2. Start everything:

   ```sh
   just dev
   ```

   The first run downloads the PostgreSQL image and compiles the server, which
   takes a few minutes. When it's ready, the output contains
   `server listening`, `worker started` and the web app's address.

3. Open <http://localhost:4321>. On a new database you should see **Set up
   Leafshutter**: every page shows this until an owner account exists.

4. Check that the server reaches the database:

   ```sh
   curl http://localhost:4321/api/ready
   ```

   You should see `{"status":"ready"}`.

5. Create your owner account. Until it exists, every page shows the setup
   instructions instead. In a second terminal, run:

   ```sh
   just create-owner
   ```

   Answer the questions for name, username, email address and password. You
   should see `Created the owner account …`. Reload the page in your browser.
   You should now see **Leafshutter** and **No albums are public yet.**

6. Open <http://localhost:4321/login> and log in with that username or email
   address and password. You should see the start page again, with your
   profile picture at the top right. Its menu leads to **Settings**: under
   **Albums**, choose **New album**; under **Upload**, drop photos onto the page. Each
   file's status changes to **Done** once the worker has made its sizes.

To stop everything, press Ctrl-C in the terminal running `just dev`. The
database keeps running in the background, so the next start is faster. To stop
it, and the test database that `just test` starts, run `just down`. Your
development data is kept.

## Test on a phone or another device

At the end of this section you can open the development site from a phone on
the same network, for example to try touch gestures.

1. Start everything with the web app reachable from your network:

   ```sh
   just dev --public
   ```

   Astro's output now lists a **Network** address next to the local one, such as
   `http://192.168.1.20:4321/`.

2. On the phone, open that **Network** address. You should see the same start
   page as on your computer.

Only the web app listens on your network. It forwards API, media and upload
requests to the server and tusd, which stay on `127.0.0.1`. Use the IP address
Astro shows: names such as `my-mac.local` are refused by the development
server.

You can browse public albums this way, but you can't sign in or unlock
password-protected albums. Their cookies are only accepted over HTTPS or on
`localhost`, and the network address is plain HTTP. To test signed-in pages
on a phone, make the album public for the test, or use a browser's device
emulation on your computer.

Anyone on the same network can open the site while `just dev --public` runs.
Stop it with Ctrl-C when you are done, or use it only on a network you trust.

## How the parts connect

| Part | Address | Started by |
|---|---|---|
| Web app (Astro, development mode) | <http://localhost:4321> | `just dev` |
| API server (`leafshutter serve`) | <http://127.0.0.1:8080> | `just dev` |
| Worker (`leafshutter worker`) | no port | `just dev` |
| PostgreSQL 17 | `127.0.0.1:54329` | `just dev` or `just db-up` |
| PostgreSQL 17 for tests | `127.0.0.1:54330` | `just test` |
| tusd (uploads) | `127.0.0.1:1080` | `just dev` |

In development, the web app forwards `/api` and `/media` to the API server and
`/upload` to tusd, so the browser talks to one address, as it does behind a
reverse proxy in production.

tusd runs as a program on your computer, not in Docker: its file locking
doesn't work in folders that Docker shares from macOS. `just setup` downloads
the version pinned in the `justfile` and checks it against
`deploy/tusd.sha256`. Uploads land in `.data/uploads`, which Git ignores. The databases listen on ports 54329 and 54330 instead of 5432, so
they don't collide with another PostgreSQL on your computer.

The test database is separate from your development data. Each integration
test creates its own database there and drops it afterwards, and everything is
kept in memory, so stopping it with `just test-db-down` deletes it.

## Everyday tasks

Run `just` to list every task.

| Command | What it does |
|---|---|
| `just dev` | Starts the database, applies migrations, then runs the server, worker and web app |
| `just create-owner` | Creates the owner account in the dev database |
| `just gen` | Regenerates the OpenAPI schema and the web app's API types |
| `just prepare` | Refreshes the SQLx query data in `.sqlx/` |
| `just fmt` | Formats Rust and web code |
| `just lint` | Checks formatting, Clippy warnings, TypeScript types and lint rules |
| `just test` | Starts the test database, then runs the Rust, web and CI script tests |
| `just deny` | Checks dependency licences and security advisories |
| `just build` | Builds the release binary and the web app |
| `just check` | Runs `lint`, `test`, `deny` and `build`, in that order |
| `just db-up` | Starts only the database |
| `just db-down` | Stops the database and keeps its data |
| `just db-reset` | Deletes the database and all its data |
| `just test-db-down` | Stops and deletes the test database |
| `just down` | Stops the dev and test databases; dev data is kept |

`just db-reset` cannot be undone. Your development data is gone afterwards;
the next `just dev` creates an empty database and applies the migrations again.

## Add a UI text

Texts live in `web/src/i18n/`, in English and German. Texts that public
pages' scripts use (album, photo view, video player, profile menu) are in
`public.en.json` and `public.de.json`, so visitors' browsers load only those;
all others are in `en.json` and `de.json`. Add a new text to both files of
its pair. `npm run check` reports a public script that uses a text outside
the public files, and the tests report a text that is missing in one
language or is in both pairs.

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

## Change a SQL query

SQL queries are checked against the database schema at compile time. So that
building needs no running database, the checked queries are stored in `.sqlx/`
and `.env` sets `SQLX_OFFLINE=true`.

After you add or change a query, or add a migration:

1. Refresh the stored query data:

   ```sh
   just prepare
   ```

   This starts the dev database, applies the migrations and rewrites `.sqlx/`.

2. Commit the changes in `.sqlx/` together with your change. CI fails when
   they are out of date.

## Before you commit

Run the checks in this order and fix what each one reports before going on:

1. `just gen`, if you changed an API route or its types.
2. `just prepare`, if you changed a SQL query or added a migration.
3. `just fmt` formats the code, so formatting never fails the next step.
4. `just lint` finds type errors, Clippy warnings and lint problems.
5. `just check-config`, if you added or removed an environment variable.
6. `just test` runs the tests.
7. `just deny`, if you added or updated a dependency.
8. `just build` makes sure the release build and the web build succeed.

`just check` runs steps 4 to 8 in one go.

## Continuous integration

Every push to `main` and every pull request runs the same checks on GitHub
(`.github/workflows/ci.yml`). Each step's name contains the command that
reproduces it locally, for example **Tests (run `just test-rust`)**.

After the checks, the same workflow builds the two container images from the
`Dockerfile`. Pull requests only build them; pushes to `main` publish them.
To build an image locally:

```sh
docker buildx build --target server --tag leafshutter:local --load .
```

Use `--target web` for the web app's image. Publishing and releases are
described in [Releases](releases.md).

CI also fails when:

- `openapi/openapi.json` or `web/src/api/schema.d.ts` differ from what
  `just gen` produces;
- `.sqlx/` differs from what `just prepare` produces;
- a dependency has a licence that isn't allowed in `deny.toml`, or a known
  security advisory.
- the code reads an environment variable that
  [Configuration](configuration.md) doesn't list, or the page lists one that
  nothing reads. Add or remove the row there.

To accept a new licence, add it to `allow` in `deny.toml`. Leafshutter is
AGPL-3.0, and the list holds only permissive licences and MPL-2.0 on purpose.
To accept an advisory, add its ID to `ignore` with a comment saying why.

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

- **`error: .env is missing`:** run `just setup`.
- **`LEAFSHUTTER_SECRET_KEY is not set`:** your `.env` is older than the
  secret key. Add a line `LEAFSHUTTER_SECRET_KEY=` followed by the output of
  `openssl rand -base64 32`.
- **`cannot listen on 127.0.0.1:8080` or the web app picks another port:**
  another program uses the port. Stop it, or change `LEAFSHUTTER_LISTEN` and
  `LEAFSHUTTER_API_URL` in `.env` to a free port.
- **Media tests fail with `vips is installed` or `ffmpeg is installed`:**
  install vips, exiftool and FFmpeg (see [What you need](#what-you-need)).
- **Media tests say the sandbox binary is missing:** run them through
  `just test-rust`, which builds it first.
- **`cannot reach the database at DATABASE_URL`:** the database isn't running.
  Start it with `just db-up` and check that Docker is running.
- **`no cached data for this query` when building:** a query changed without
  refreshing `.sqlx/`. Run `just prepare`.
