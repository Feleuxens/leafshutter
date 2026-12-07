# Configuration reference

This page lists every environment variable Leafshutter reads, with its default
and an example. Use it when you want to change a value the
[installation guide](install.md) doesn't mention.

## Environment or admin area

Environment variables hold what the server needs before it can reach its
database, and what an admin in the browser must not be able to change: the
database connection, paths, secrets, the encryption key, trusted proxies and
listen addresses.

Everything else is in the admin area under **Settings**: site name and
branding, colours and fonts, email, worker settings. These values live in the
database and take effect without a restart.

Secrets entered in the admin area, such as the SMTP password, are stored
encrypted with `LEAFSHUTTER_SECRET_KEY`. A database dump alone reveals no
credentials.

The worker limits under [Limits](#limits) can be set in both places. When the
environment variable is set, it fixes the value, and **Settings → Server**
shows it read-only. Without it, an admin changes the value there, starting from
the default.

## Where to set variables

With Docker Compose, put each variable in `.env` next to `compose.yaml`.
`compose.yaml` passes only the variables it names to the containers. The
variables in the [Compose file](#compose-file) group, and these, are already
there:

- `LEAFSHUTTER_SECRET_KEY`, `LEAFSHUTTER_HOOK_SECRET` and
  `LEAFSHUTTER_PUBLIC_URL`;
- `LEAFSHUTTER_TRUSTED_PROXIES`.

To set any other variable, add it to `.env` and to the `environment` list under
`x-leafshutter` in `compose.yaml`. For example, to keep each tool run under one
minute:

```yaml
x-leafshutter: &leafshutter
  # …
  environment:
    # … the existing lines …
    LEAFSHUTTER_TOOL_TIMEOUT: ${LEAFSHUTTER_TOOL_TIMEOUT}
```

Then apply the change:

```sh
docker compose up -d --wait
```

Compose recreates the containers whose settings changed. Run
`docker compose exec worker env | grep LEAFSHUTTER_TOOL_TIMEOUT` to check that
the worker got the value.

## Compose file

Only `compose.yaml` reads these. They choose the images, the database password
and the ports on `127.0.0.1`.

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_VERSION` | Required | `0.1.0` | Image tag for both images. [Releases](releases.md#images-and-tags) explains the tags. |
| `POSTGRES_PASSWORD` | Required | Output of `openssl rand -hex 24` | Password of the `leafshutter` database user. PostgreSQL sets it when it creates the database volume; changing it later in `.env` doesn't change the database. |
| `LEAFSHUTTER_SERVER_PORT` | `8080` | `8081` | Port of the API server on `127.0.0.1`. Change the proxy snippet to match. |
| `LEAFSHUTTER_WEB_PORT` | `4321` | `4322` | Port of the web app on `127.0.0.1`. |
| `LEAFSHUTTER_TUSD_PORT` | `1080` | `1081` | Port of tusd, which receives uploads, on `127.0.0.1`. |

## Database

| Variable | Default | Example | What it does |
|---|---|---|---|
| `DATABASE_URL` | Required | `postgres://leafshutter:secret@postgres:5432/leafshutter` | PostgreSQL connection for the server, the worker and the `migrate` step. `compose.yaml` builds it from `POSTGRES_PASSWORD`. |

## Paths and storage

The container image sets these to folders inside the container, and
`compose.yaml` mounts the Docker volumes there. Change them only when you run
Leafshutter without the image.

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_MEDIA_DIR` | `/data/media` | `/srv/leafshutter/media` | Where originals and derivatives are stored. Back it up with the database; see [Backups](backups.md). |
| `LEAFSHUTTER_UPLOAD_DIR` | `/data/uploads` | `/srv/leafshutter/uploads` | Where tusd stores incoming uploads. tusd, the server and the worker must all see the same folder. |
| `LEAFSHUTTER_HEARTBEAT_FILE` | Not set; the image sets `/tmp/leafshutter-worker.heartbeat` | `/tmp/worker.heartbeat` | A file the worker touches every 30 seconds. `leafshutter healthcheck` reports the worker as unhealthy when the file is older than two minutes. |
| `LEAFSHUTTER_UID` | `10001` | `1000` | The user ID Leafshutter runs as in its containers, and tusd too. On start, the containers give the media and uploads folders to this user. Choose your own user's ID to work with the files on the host. Never `0`. |
| `LEAFSHUTTER_GID` | `10001` | `1000` | The group ID Leafshutter runs as, like `LEAFSHUTTER_UID`. |

To keep the media on a folder of the host instead of a Docker volume, mount
the folder at `/data/media` in `compose.override.yaml`, for the `migrate`,
`server` and `worker` services alike:

```yaml
services:
  migrate:
    volumes: [/srv/leafshutter/media:/data/media]
  server:
    volumes: [/srv/leafshutter/media:/data/media]
  worker:
    volumes: [/srv/leafshutter/media:/data/media]
```

The folder needs no preparing: on start, the containers give it to
`LEAFSHUTTER_UID` and `LEAFSHUTTER_GID`, and you should see
`Giving /data/media to user 10001 and group 10001` in their logs the first
time. If you set `user:` for a service yourself, it runs as that user and
leaves the folders as they are.

## Security

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_SECRET_KEY` | Required | Output of `openssl rand -base64 32` | 32 random bytes in base64. Encrypts secret settings, such as the SMTP password, in the database. Keep it with your backups; see [Backups](backups.md#the-secret-key). |
| `LEAFSHUTTER_HOOK_SECRET` | Not set | Output of `openssl rand -hex 32` | tusd sends it with every upload notification, so the server knows the notification is real. The server refuses uploads while it isn't set. |
| `LEAFSHUTTER_ARGON2_MEMORY_KIB` | `19456` | `65536` | Memory per password hash, in KiB. |
| `LEAFSHUTTER_ARGON2_ITERATIONS` | `2` | `3` | Passes over that memory. |
| `LEAFSHUTTER_ARGON2_PARALLELISM` | `1` | `2` | Parallel lanes per hash. |

The three Argon2 values set the cost of hashing a password at sign-in. Higher
values make stolen hashes harder to crack and each sign-in slower. The defaults
follow the OWASP recommendation. Existing hashes keep their cost until the user
next sets a password.

## Network and proxies

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_PUBLIC_URL` | Not set | `https://photos.example.com` | The address visitors open, without a trailing slash. Links in emails, canonical URLs, link previews, passkeys (they work only on this address) and the JSON feed of albums use it, and photos name it as their copyright address unless the site settings name another. Without it, no email is sent. |
| `LEAFSHUTTER_TRUSTED_PROXIES` | Empty; `compose.yaml` sets `10.0.0.0/8,172.16.0.0/12,192.168.0.0/16` | `127.0.0.1,172.16.0.0/12` | Addresses or networks, comma-separated, whose `X-Forwarded-For` header names the visitor. List your reverse proxy and the web app. Request limits and the counters' recognition of repeat visits rely on it. [Reverse proxy](reverse-proxy.md#trusted-proxies) explains what goes wrong when it is wrong. |
| `LEAFSHUTTER_LISTEN` | `0.0.0.0:8080` | `0.0.0.0:9000` | Address and port the API server listens on, inside its container. `leafshutter healthcheck` asks this address. With Compose, keep the default and change `LEAFSHUTTER_SERVER_PORT` instead. |
| `LEAFSHUTTER_API_URL` | `http://127.0.0.1:8080` | `http://server:8080` | Where the web app reaches the API server. `compose.yaml` sets it to the server's container. |

## Limits

These apply to the worker. Each can also be changed under
**Settings → Server** when the variable isn't set.

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_WORKER_CONCURRENCY` | `process_media=2`, every other kind `1` | `process_media=4,send_email=1` | Jobs of each kind the worker runs at the same time. Kinds: `process_media`, `encode_video`, `regenerate_media`, `prepare_download`, `build_archive`, `remove_metadata`, `refresh_tags`, `import_check`, `import_run`, `process_avatar`, `process_branding`, `send_email`. Kinds you list are fixed; the others stay editable. |
| `LEAFSHUTTER_TOOL_TIMEOUT` | `120` | `300` | Seconds one run of `vips`, `exiftool` or another media tool may take before it is stopped. Video encodes get this plus 30 seconds per second of video, 120 seconds for HDR renditions. |
| `LEAFSHUTTER_TOOL_MEMORY_MIB` | `2048` | `4096` | Memory one tool run may use, in MiB. Enforced on Linux. Below `3072`, videos larger than 1080p are encoded with fewer threads, which is slower. Below `4096`, HDR videos get HDR renditions up to 1080p only. |
| `LEAFSHUTTER_MAX_PIXELS` | `200000000` | `100000000` | Largest image accepted, in pixels, checked before any tool decodes it. |
| `LEAFSHUTTER_VIDEO_ENCODER` | `software` | `qsv` | The video encoder: `software`, `vaapi` (Intel and AMD), `qsv` (Intel Quick Sync) or `nvenc` (NVIDIA). The worker's container needs the graphics device; see [Hardware video encoding](install.md#hardware-video-encoding). |
| `LEAFSHUTTER_VAAPI_DEVICE` | `/dev/dri/renderD128` | `/dev/dri/renderD129` | The render device VAAPI and Intel Quick Sync use, for servers with more than one graphics card. Environment only. |
| `LIBVA_DRIVER_NAME` | Chosen by libva | `iHD` | The VAAPI driver, when libva picks the wrong one: `iHD` for current Intel graphics, `i965` for older Intel, `radeonsi` for AMD. Environment only. |
| `LEAFSHUTTER_WORKER_SHUTDOWN_GRACE` | `30` | `120` | Seconds running jobs may take to finish when the worker stops. After that they are cancelled and go back to the queue. |

If photos or videos fail with a message that a tool took too long or reached
its memory limit, raise the timeout or the memory, or let the worker run fewer
`process_media` jobs at once. Each `encode_video` job uses every core it can,
so keep it at `1` unless the server has many.

## Chevereto import

The worker reads these for imports started under **Settings → Import**, and
`leafshutter import-chevereto --dry-run` reads them as an alternative to its
options. [Import from Chevereto](chevereto-import.md) explains how to set them
up with Compose.

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_CHEVERETO_DATABASE_URL` | Not set | `mysql://leafshutter:secret@db:3306/chevereto` | Chevereto's database. A user that may only read it is enough; the import's connection is read-only. |
| `LEAFSHUTTER_CHEVERETO_IMAGES` | Not set | `/chevereto` | Chevereto's `images` folder inside the worker's container, which holds the year folders. |
| `LEAFSHUTTER_CHEVERETO_TABLE_PREFIX` | `chv_` | `cv_` | The prefix of Chevereto's tables. |
| `LEAFSHUTTER_CHEVERETO_USERS` | Empty | `anna=anna,ben=ben.mueller` | Chevereto users whose albums go to another Leafshutter user than the owner: Chevereto name `=` Leafshutter name. |

## Logging

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_LOG_FORMAT` | `json` | `pretty` | `json` writes one JSON object per line, for log collectors. `pretty` is easier to read in a terminal. |
| `RUST_LOG` | `info` | `leafshutter_server=debug,info` | Which messages are logged. The example adds debug messages from Leafshutter itself. |

Read the logs with `docker compose logs server worker`.

## Development only

| Variable | Default | Example | What it does |
|---|---|---|---|
| `LEAFSHUTTER_TUSD_URL` | `http://127.0.0.1:1080` | `http://127.0.0.1:1081` | Where the web app's development server sends uploads. The built web app doesn't read it. |

The development `.env` uses a few more variables for the tools around
Leafshutter, such as `TEST_DATABASE_URL` and `SQLX_OFFLINE`. They are described
in `.env.example` and [Development](development.md).
