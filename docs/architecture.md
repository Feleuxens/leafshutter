# Architecture

Leafshutter is a self-hosted photo portfolio. This page describes how its parts
fit together. Privacy rules that every part must keep are in
[Privacy and security](privacy-security.md); the visual design is in
[Design](design.md).

## Overview

```
                ┌──────────────── your reverse proxy (TLS) ────────────────┐
browser ──────▶ │  /api/*, /media/*  ──▶ server   (leafshutter serve, :8080) │
                │  /upload/*         ──▶ tusd     (resumable uploads)        │
                │  everything else   ──▶ web      (Astro, server-rendered)   │
                └───────────────────────────────────────────────────────────┘
                     web ──(server-side API calls)──▶ server
                     tusd ──(upload hooks)──────────▶ server
                     server, worker ──▶ PostgreSQL
                     server, worker ──▶ storage (originals, derivatives)
                     worker ──▶ vips, ffmpeg, exiftool, ultrahdr_app, heif-dec (subprocesses)
                                ffmpeg (decoding) ──pipe──▶ ffmpeg (GPU encoding)
```

Leafshutter does not ship a reverse proxy. It expects one in front of it that
terminates TLS and routes by path. The repository provides configuration
snippets for Caddy, nginx and Traefik.

The site's logo and icons are served by the server under `/media/site/`, so
the proxy needs no extra route for them.

For `/upload/`, the proxy must pass the original host and scheme to tusd
(`Host`, or `X-Forwarded-Host` and `X-Forwarded-Proto`). tusd runs with
`-behind-proxy` and builds the upload URLs it returns from them; with the
wrong host, browsers send the rest of each upload to another origin and the
upload fails. The development server's proxy does the same.

## Components

| Component | What it does |
|---|---|
| **server** (`leafshutter serve`) | HTTP API, authentication, access decisions, media delivery, upload hooks |
| **worker** (`leafshutter worker`) | Background jobs: image and video processing, metadata extraction, imports, exports, cleanup |
| **web** | Astro app with TypeScript. Renders the public pages and the settings area (`/settings`) on the server; interactive parts are React islands |
| **PostgreSQL** | All data except media files, plus the job queue and full-text search |
| **tusd** | Receives resumable uploads and notifies the server through hooks |

`server` and `worker` are the same Rust binary and the same container image,
started with different subcommands. Further subcommands: `migrate`,
`import-chevereto`, `maintenance`, and other maintenance commands.

Maintenance mode (`crate::maintenance`, #106) is a setting both halves
read. The server answers API and media requests without a session or token
with 503 and `Retry-After`, except signing in, invitations, password resets,
`/api/v1/site` and health checks; it keeps the setting for five seconds, so
`leafshutter maintenance on|off` applies within that time. The web app's
middleware asks `lib/maintenance.ts` whether a page shows the site, the site
with a banner (admins and editors), or the maintenance page with 503.

## Repository layout

```
Cargo.toml              Cargo workspace
crates/core/            Domain types and rules: visibility, metadata policy,
                        capture time, view models. Pure logic, no I/O.
crates/server/          The binary: API (Axum), worker, CLI, database access (SQLx)
migrations/             SQL migrations
openapi/openapi.json    Generated from the server code and committed
web/                    Astro + TypeScript; API client generated from openapi.json
deploy/                 Compose file and reverse-proxy snippets
docs/                   Reference documentation
justfile                Development tasks
```

`crates/core` holds every rule that decides what a visitor may see. It has no
database or HTTP dependencies, so its rules can be tested exhaustively. Other
crates are split off only when they are needed.

## Requests and pages

Everything runs under one domain. The proxy sends `/api/*` and `/media/*` to the
server and everything else to `web`, so the site itself makes no cross-origin
requests. The only CORS configuration is for the JSON feed of the newest
albums, which allows requests from the domains listed in the settings.

Astro renders each page on the server for every request, because visibility,
unlisted links and passwords are checked per request. It calls the API on the
server side and passes the visitor's session cookie through. In the browser,
React islands call `/api` directly for interactive parts such as the uploader,
bulk editing and endless scrolling.

Public pages ship as little JavaScript as possible. Photo pages work without
JavaScript; the overlay viewer is an enhancement on top.

A photo opened from an album appears as an overlay and the address bar changes
to the photo's own URL. Opening that URL directly renders a full photo page with
link previews.

## Media delivery

The server delivers every media file itself: derivatives, video playlists and
segments, and downloads for albums that allow them. Access is checked on each
request, and files are streamed with range requests, ETags and cache headers.
The proxy may cache public derivatives but makes no access decisions.

Media URLs look like `/media/{key}/{version}-{generation}/{size}.{format}`:

- **Media key:** one secret per photo or video, shared by all of its files, so
  the relative segment URLs of an HLS playlist work. It is renewed when an
  unlisted link is renewed or an album becomes stricter; the old URLs then
  return 404.
- **Version:** increases when the photo is replaced or metadata is removed from
  its original.
- **Generation:** increases when the derivatives are regenerated.

Sizes are the long edge in pixels, `preview` for link previews, and `full`
for the full-resolution version, which is never among the sizes browsers pick
from and is served only in albums that allow full-resolution downloads.
Downloads are `/media/{key}/{version}-{generation}/download/{kind}` (`original`,
`jpeg`, `web`), sent as attachments with a readable name.

HDR photos get a second JPEG per size with an ISO 21496-1 gain map, at
`/media/{key}/{version}-{generation}/{size}-hdr.jpeg`. Pages offer it with
`media="(dynamic-range: high)"`, so only HDR displays load it. Admins can turn
HDR delivery off for the whole site (**Settings → Site**, card **Photos**) or
for single photos in their album. The HDR files are then neither listed nor
served, but kept, so turning it back on needs no processing.

A video's HLS files are at `/media/{key}/{version}-{set}/hls/{name}`:
`master.m3u8`, and below it each rendition's `index.m3u8`, `init.mp4` and
segments. `{set}` is the rendition set's own generation, so a new poster
doesn't change the video's URLs. The playlists refer to each other and to the
segments by relative URLs, so one key and version cover them all. The access
rules are those of images. Because a player asks for a segment every few
seconds, the server keeps each set's file list and album settings, and the
access decision per session, in memory for five seconds: a stricter album or
a renewed key applies to running players within that time. Decisions that
rest on a share or an unlocked album password are never kept.

The photo view shows a video's poster with a play button. Nothing of the
video loads before the visitor presses it, and neither does hls.js: browsers
that play HLS themselves (Safari) get the master playlist directly, the
others hls.js's light build, loaded on demand. The quality menu offers Auto
and every rendition; with native playback, a fixed quality plays that
rendition's own playlist.

Public files get a long browser cache lifetime (`immutable`), because their URL
changes whenever their content does. Shared caches keep them for at most a day
(`s-maxage`), so files of an album that became stricter leave proxy caches
soon. Non-public files are sent with `Cache-Control: private`.

## Authentication

- Accounts are created by invitation only. There is no registration page.
- Sessions are HTTP-only cookies issued by the server and stored in PostgreSQL.
  State-changing requests require a CSRF token.
- Passwords are hashed with Argon2id. Passkeys (webauthn-rs) and TOTP are
  second factors (`crate::second_factor`). After a right password, an
  account with one gets a pending sign-in (`pending_sign_ins`) instead of a
  session, and the session only after the second step; WebAuthn ceremony
  state waits in `passkey_challenges`. Removing a second factor needs a
  recent `sessions.reauthenticated_at`.
- API tokens are for integrations: `Authorization: Bearer lsh_…`. Each token
  belongs to a user and has scopes; only its hash is stored. Every route
  names the scopes it accepts in its `#[utoipa::path(security(...))]`, and
  `auth::require_token_scope` enforces that list, read from the generated
  OpenAPI description, so the two can't drift apart. Token requests need no
  CSRF token and skip the bot check. See [Use the API from a
  script](api-tokens.md).
- Roles: owner, admin, editor (manages own albums), viewer (sees private albums
  shared with them).
- Visitors who type an album's password get the cookie `__Host-ls_visit`,
  whose hash `album_unlocks` stores with the album for at most 24 hours
  (`crate::unlocks`). `open_album` passes the visitor's unlocks to
  `leafshutter_core::visibility::can_open`, and media requests ask
  `unlocks::covers` for the album path. Neither answer is cached.
- Private albums are shared with users in `album_shares`, as viewer or
  editor. The nearest share on the album path applies
  (`leafshutter_core::permissions::effective_share`); `crate::shares` loads
  them for every access check, and the HLS cache never keeps a decision that
  rests on one.

## Background jobs

Jobs live in a PostgreSQL table. Workers claim them with
`SELECT … FOR UPDATE SKIP LOCKED`, so no separate queue service is needed. Each
job has a kind, a payload, an attempt counter and a lease. A job whose lease
expires is picked up again, so a crashed worker does not lose work.

Idle workers don't wait for their next poll: a trigger on the `jobs` table
sends a notification on the channel `leafshutter_jobs` whenever a job becomes
queued and due, whichever code queued it, and workers `LISTEN` on it. They
still poll every two seconds, for jobs held until later (`run_after`),
expired leases, and while the notification connection is down.

Untrusted files are only ever opened by the worker, and only through `vips`,
`ffmpeg`, `exiftool`, `ultrahdr_app` and `heif-dec` running as separate processes
with limited time and memory. A crash or an exploit in a decoder stays inside that process.

HDR photos are found on upload: Apple gain maps (JPEG and HEIC), Ultra HDR and
ISO 21496-1 gain maps (JPEG), and PQ or HLG images (HEIC, AVIF). Every HDR photo
is delivered as a gain-map JPEG. Apple gain maps are re-encoded for the ISO
formula, and PQ and HLG images get an SDR version tone-mapped by libultrahdr
and a computed gain map. All SDR derivatives of an HDR photo are made from its
SDR image, so they are tone-mapped, not clipped. `crates/server/src/media/hdr.rs`
describes the details; the approach comes from the prototype in
`scripts/hdr-prototype/`.

Videos are read with `ffprobe` first: length, size, frame rate, rotation,
codecs and transfer (SDR, HLG or PQ, Dolby Vision included). Videos above the
length or resolution limit fail at this point, before any encoding. The
poster is one frame (one second in, or a moment the editor chooses), turned
upright and made into the same sizes and formats as a photo. HDR frames are
tone-mapped to SDR. PQ videos (HDR10 and Dolby Vision) go through FFmpeg's
`libplacebo` filter when the worker found it working in the sandbox at start
(`media::video::libplacebo_works`): the BT.2390 curve, which keeps HDR10's
reference white near SDR white and rolls highlights off up to the mastering
display's peak, with Dolby Vision's colour data applied. Peak detection and
contrast recovery are off, so every frame is mapped alike. It runs on Mesa's
CPU Vulkan driver (lavapipe), because the decoding process may not open
graphics devices; the server image includes both. HLG videos, and PQ videos
without a working `libplacebo`, are tone-mapped by FFmpeg's scaler
(`intent=perceptual`, FFmpeg 8.0 or later), which is told the source's
colours explicitly because Dolby Vision profile 5 carries no colour tags.
The renditions use the same filter as the poster, so the poster matches the
video.
`crates/server/src/media/video.rs` describes the details.

Once the poster is there, an `encode_video` job makes the HLS renditions:
H.264 High with AAC stereo, fitting 1280 × 720, 1920 × 1080 and 3840 × 2160
(turned for portrait videos), never larger than the source. Segments are fMP4
of four seconds, with keyframes every two seconds by the clock, so they line
up across renditions. Each rendition is a separate ffmpeg run with a time
budget that grows with the video's length. The master playlist lists each
rendition with the peak and average bitrate it actually reached. The quality
target is constant; the setting `media.video_bitrates_kbps` caps each
rendition's bitrate.

HDR videos (HLG or PQ, not Dolby Vision profile 5) also get HEVC Main 10
renditions of the 1080 and 2160 sizes in their own transfer (#51), in
folders `1080-hdr` and `2160-hdr`, with the same keyframes as the SDR ones;
the 2160 one only with 4096 MiB per tool run, which x265 needs at that size.
`master.m3u8` lists the SDR renditions, `master-hdr.m3u8` the HDR ones first
and then the SDR ones, each with its `VIDEO-RANGE`. The photo API hands out
`master-hdr.m3u8` while HDR delivery is on for the site and the video
(`media_items.hdr_enabled`), and the HLS route serves HDR files only then.
With a hardware encoder (`crate::media::hardware`, #50; setting
`worker.video_encoder` or `LEAFSHUTTER_VIDEO_ENCODER`), each rendition is
two sandboxed ffmpeg runs joined by a pipe (`tools::run_piped`): the first
reads the upload under the usual limits, scales and tone-maps it with the
same filter as software encoding, and writes raw frames (NV12, or 10-bit
planar YUV: NUT turns P010 into RGB) and AAC as NUT; the
second reads only the pipe, may open the graphics devices, has no
address-space limit, converts the frames to the GPU's NV12 or P010, and
writes the rendition with the same keyframes and colour tags as software. Tone mapping never runs on the GPU: VAAPI's and
Quick Sync's filters accept HDR10 only, and the pipe doesn't carry the
mastering display they need. When a hardware encode fails, that rendition
and the job's remaining ones are encoded in software and the worker logs a
warning. **Test encoder** queues a
`test_video_encoder` job that sends a generated clip through the same path
and records the outcome in `encoder_tests`.

In the browser, hls.js allows HDR renditions only where
`(dynamic-range: high)` matches and the browser plays HEVC; Safari chooses
by itself. Downloads use SDR renditions only. Encodes run one at a time, by default, so photo
processing never waits behind them. Every playlist and segment is a
`media_files` row named by its path relative to the master playlist
(`720/seg-00003.m4s`); a new encode replaces the old set only when it is
complete. `crates/server/src/media/encode.rs` describes the details.

Imports run as jobs too. An import is one row in `imports`, whatever its source (only Chevereto
so far): an `import_check` job reads the source and writes its report, and an
`import_run` job copies each file and creates its item like an upload, so
the usual processing jobs follow. `import_items` records how long copying,
processing and encoding took for each file, for the statistics under
**Settings → Import**. Pausing an import stops the copy job at the next file
and sets the queued processing jobs of its files to `held`, which workers
never claim; resuming queues them again. Albums an import created are listed
in `imported_albums` with their ID in the source, photos and videos keep it in
`media_items.external_id`, so a second import skips what is there.
`crates/server/src/imports.rs` and `crates/server/src/chevereto/` describe the
details.

Running the processing job again on a processed item, for a new poster moment
for example, makes its derivatives as a new generation and deletes the old
files once the new ones are in place, so the item always has an image.

Replacing a photo or video (the album's photo list, **Replace file**) is an
upload that names the item instead of an album. The file goes through the
same checks as a new upload, a photo only for a photo and a video only for
a video, and waits as the item's `replacement` file; a newer replacement
supersedes it. The processing job removes the metadata chosen for uploads
from it, reads the capture time again (unless it was set by hand) and makes
its derivatives for the next version. Only then, in one transaction, does it
become the original of that version, with the new checksum and generation,
so visitors see the previous version until the new one is complete. The
previous original and its derivatives are deleted afterwards. A video keeps
playing its previous renditions until the new encode is done. The item keeps
its ID, short ID, media key, album, position, title, description, tags and
category; its media URLs change with the version.

Regeneration (`crates/server/src/regenerate.rs`) builds on that. An admin
starts a run for a photo, an album with the albums in it, or the whole
instance (in the settings, or `leafshutter regenerate`); it is a row in
`regenerations` and one `regenerate_media` job per item, at priority −10
and one at a time, so new uploads go first. The job is the processing job
again; it also drops the web-size and JPEG downloads of the old generation
and, for videos, queues a new encode at the same priority. A run's progress
is the share of its jobs (found by the run ID in their payload) that are
gone.

Each worker reads its limits (parallel jobs per kind, time and memory per tool
run, largest image) at start and every half minute: from an environment
variable when one is set, otherwise from the settings. It reports what it uses
in the `workers` table, which the **Settings → Server** section shows, so a
changed limit applies without a restart.

Removal requests (`crate::removals`, #90) are rows in `removal_requests`
with the photo, its album, the visitor's name, contact and reason. Hiding
a photo from a request sets `media_items.hidden_at`; the queries that show
photos to visitors (and the `album_stats` view) leave hidden items out,
and media requests check it through `can_load_media`. The worker's
housekeeping deletes closed requests after their retention period.

The check for new releases (`crate::updates`, #105) runs in the worker's
housekeeping too, once a day while the admin has it on: it stores GitHub's
stable releases in `update_check`, and `GET /api/v1/admin/updates` compares
them with the running version through `leafshutter_core::releases`.

Job kinds include: process image or video, encode video, regenerate derivatives, purge
media, send email, build album archive, export user data, import from
Chevereto.

Single downloads (`crates/server/src/media/downloads.rs`) are made by a
`prepare_download` job on the first request and kept. The request itself
waits up to four seconds for the file, so most downloads start without the
browser polling. Downloads that take real work (the full-size JPEG of HEIC
photos, the web size of HDR photos, photo originals) can also be made ahead
of time (`downloads/ahead.rs`, setting `downloads.prepare`): after
processing, or in a nightly `prepare_downloads` job held until the time
the admin picked and queueing the next night when it finishes. Those files
come from `prepare_download_ahead` jobs at a lower priority, a kind of their
own, so a backlog never delays a visitor's request.

Album archives (`crates/server/src/archives.rs`): a visitor's request
adds a row to `album_archives` and a `build_archive` job, which makes the
album's missing downloads like single download requests do and writes them
into a ZIP without compression. The row is keyed by a hash of the album's
current content, so a changed album never gets an outdated archive; the
worker's regular housekeeping deletes outdated and expired archives, and
purging photos or albums deletes the archives that hold them.

Data exports (`crates/server/src/exports.rs`, #91): a user's request in
their profile, or an admin's under **Settings → Users**, adds a row to
`user_exports` and an `export_user_data` job. The job writes the user's
albums as nested folders with their originals and an `album.json` each,
`without-album/` and `account.json` into a ZIP without compression, like
album archives, and emails whoever asked. One export per user is built at a
time, and a finished one replaces the user's older ones. The worker's
housekeeping deletes exports seven days after they are ready; purging items
or albums, and removing metadata from an original, deletes their owner's
exports. The JSON format is in [Export your data](data-export.md).

Email goes through the operator's SMTP server, set up under **Settings → Email**. A
request that sends email (an invite, "Forgot password") only queues an
encrypted `send_email` job; the worker delivers it, with retries, so a slow
mail server never holds up a request. The test email in the settings is the
one exception: it is sent at once, so the admin sees the mail server's answer.
Without a mail server, or without `LEAFSHUTTER_PUBLIC_URL` for the links, the
admin area shows each link instead.

## Album settings and site defaults

Album settings that have a site-wide default store the album's own choice,
or NULL to follow the default: time zone, sort order, downloads, videos in
archives, search engines and the metadata shown. A changed default applies
at once to every album that follows it. Sort order, downloads and videos in
archives are resolved in SQL (`album_sort_order`, `album_downloads`,
`album_archive_videos`), so the photo order view and media requests read
them in the same query; their fallbacks match the defaults in
`crates/server/src/settings`, which a test checks. The metadata shown
follows the nearest choice on the album path before the site's default
(see [Privacy and security](privacy-security.md#metadata)). Admins edit the
defaults under **Settings → Site → Album defaults** and **Settings →
Privacy**; album settings show each default as **Site default (…)**.

## Photos without an album

`media_items.album_id` is null for photos and videos in no album. They
belong to `media_items.owner_id` alone: `api::media::item_for` checks
`leafshutter_core::permissions::check_unfiled` instead of the album, and
media requests treat them as a private album that is shared with nobody
(`UNFILED_VISIBILITY`). Queries that list or show photos to visitors join
`albums`, so these items never reach them; queries that must handle them
(media delivery, processing, the trash) use a left join. They are listed by
`GET /api/v1/unfiled-media`, uploaded with the upload metadata `album: none`,
taken out of an album with the batch change `unfile`, and kept when an album
is deleted with `keep_media` (`albums::unfile_media`). Without an album, the
site's defaults apply for time zone, metadata and downloads.

## Capture time corrections

Editors shift the capture time of selected photos, or of every photo of
one camera in the album, with the batch change `shift_capture_seconds`
(#34). `captured_at` holds the shifted time and
`media_items.capture_shift_seconds` the sum of all shifts, so
`undo_capture_shift` restores the time read from the file. The original
file never changes, and processing again (a replacement, regeneration)
keeps a shifted time like one set by hand. Cameras are grouped by make,
model and body serial number in `leafshutter_core::metadata::camera_groups`
(`GET /api/v1/albums/{id}/cameras`); the serial number tells bodies apart
and never leaves `crate::db::metadata`.

## Categories

A category groups photos across albums. A photo's effective category is its
own (`media_items.category_id`); or none, when it is set to have none
(`media_items.category_none`); otherwise its album's default
(`albums.default_category_id`). Only explicit choices are stored on photos,
so changing an album's default changes every photo that inherits it, and a
moved photo keeps its own choice but otherwise takes the new album's.
Deleting a category sends its photos back to their album's default. Category
pages (`/c/{slug}`), the public category list and the start page's category
filter cross albums, so they contain photos from effectively public albums
only, never behind a password or in the trash (`crates/server/src/categories.rs`).

## Tags

Tags describe what's in a photo. Editors add and remove them on a selection
in the album's photo list; a name no tag has yet makes a new tag. Camera and
lens tags are made automatically when a photo is processed, from the same
filtered view model the photo view uses (`leafshutter_core::tags`), so they
carry exactly the names visitors would see. `tag_sources` remembers which
camera or lens name leads to which tag: after an admin renames or merges a
tag, new photos from that lens get the tag the admin chose.

A tag's kind is `manual`, `camera` or `lens`, the last two named after the
metadata field they reveal. Visitors see an automatic tag only where the
album's metadata policy shows that field, and only while **Settings → Tags →
Camera and lens tags** is on. Tag pages (`/t/{slug}`) cross albums like
category pages: photos from effectively public albums only
(`crates/server/src/tags.rs`).

## Pages

Admins write pages such as a legal notice or a privacy policy under
**Settings → Pages** (#83, `crates/server/src/pages.rs`). A page has one slug
(`/p/{slug}`) and a title and Markdown text per UI language; visitors get
their language, else the site's. The server stores the Markdown as written.
The web app renders it on the server with markdown-it (`web/src/lib/markdown.ts`)
with raw HTML off, so HTML in the text shows as text, and links only to
`http(s)`, `mailto`, `tel` and paths on the site. Header and footer links, the
legal notice and the privacy policy point to a page by its path; a renamed
page keeps its old path as a redirect (`redirects.target_kind = 'page'`), so
those links keep working. A new instance has no pages.

## Storage

Media is stored through a storage interface. Local disk is the default; other
backends (S3-compatible) can be added later and chosen per user.

- **Originals** keep their image data unchanged. Only two things rewrite an
  original: replacing the photo (overwrites it and increments its version) and
  removing metadata on request (deletes tags without re-encoding).
  Photographers can remove metadata already during upload, before the original
  is stored.
- **Derivatives** (sizes, formats, video renditions, previews, and
  full-resolution downloads) are generated from the originals and can be
  regenerated at any time. A full-resolution download is the original with the
  fields the album hides removed by `exiftool`, without re-encoding. HEIC and
  HEIF originals also get a full-resolution JPEG with a converted gain map,
  made on first download and kept like the other derivatives. Backups only
  need the originals and the database.
- Files are stored under random storage paths, never under names, dates, IDs or
  media keys. Storage paths never appear in URLs, so renewing a media key moves
  no files.
- Each file records its storage target, so files can move between targets without
  changing any URL.

## Identifiers and URLs

| Kind | Format | Used for |
|---|---|---|
| Primary key | UUIDv7 | Internal only, never in URLs |
| Short ID | 10 random base62 characters | Photo pages and album API paths, where the server checks access |
| Secret | 22 random base62 characters (~131 bits) | Unlisted links, media keys |
| Slug | Readable, flat (`/a/stadtlauf-2026`) | Album URLs |

| Path | What it shows |
|---|---|
| `/a/{slug}` | Public or private album |
| `/a/{slug}~{secret}` | Album reached through an unlisted album: its own secret, or that of the unlisted ancestor |
| `/a/{slug}/{shortId}`, `/a/{slug}~{secret}/{shortId}` | Photo or video in that album |
| `/u/{username}` | Profile, only for users with public albums |
| `/c/{slug}`, `/t/{slug}` | Category and tag pages |
| `/p/{slug}` | Editable pages |
| `/media/…` | Media files (see [Media delivery](#media-delivery)) |
| `/feed.atom`, `/embed.js` | The newest public albums for feed readers and other websites; the JSON feed is `/api/v1/feeds/albums` |
| `/api/v1/…` | API |
| `/api/health`, `/api/ready` | Health checks, unversioned |
| `/upload/…` | tusd |

Nested albums still use flat slugs, so moving an album never changes its URL.
Renamed slugs and imported Chevereto URLs are kept in a generic redirect table.
Each redirect records when it was last used, so unused ones can be removed.
A photo URL whose album part is outdated (album renamed, photo moved) redirects
to the current URL when the visitor may see the photo there.

## Configuration

- **Environment variables:** database connection, paths, secrets, encryption
  key, trusted proxies, listen addresses.
- **Database, edited in the admin area:** branding, theme, metadata defaults,
  search engines, SMTP, storage targets, encoder settings, everything else.
- Secrets entered in the admin area (SMTP password, storage keys) are encrypted
  with the key from the environment. A database dump alone reveals no credentials.

## Search

Search uses PostgreSQL only:

- Full-text search with the `simple` configuration (no stemming, because titles
  and descriptions often mix German and English) and prefix matching.
- Trigram similarity (`pg_trgm`) for typos and parts of words.
- `unaccent` on both the index and the query, through an immutable wrapper
  function.

Search applies its own filter from `crates/core` (`visibility::searchable`):
public content for visitors who aren't signed in; for signed-in users also
their own albums, all albums for admins, and private albums shared with them.
Other users' unlisted albums never appear, and albums behind a password only
for their owner and admins. See [Privacy and security](privacy-security.md#visibility).

- The input is cleaned in `crates/core` (`search::Query`): split into words of
  letters and digits, lower-cased, at most 8 words of 40 characters. Words of
  three or more characters also match as the start of a word.
- `search_text()` (a migration) lowers and removes accents with a fixed
  dictionary, so it can be indexed; titles and descriptions of photos and
  albums have full-text and trigram indexes on it.
- Every word must match. Photos match each word on their title and
  description, their tags (camera and lens tags only where the album's policy
  shows them) or their category's names, in any combination; albums on their
  title and description.
- A word matches as a whole word, as a prefix, or through trigrams, which
  find typos. Trigrams compare each word on its own, so "Turm Linde" doesn't
  find "Turm Eiche".
- Results are ranked by their weakest word: every word as a whole word, then
  as prefixes, then trigram matches; newer photos first within a tier.
- With 10,000 photos, a search for a bib number takes about 50 ms on the test
  database (`crates/server/src/search/tests.rs` checks it stays under 200 ms).

## Counters

`crate::counters` counts views, downloads and share-button uses. Album and
photo pages report their views from Astro's server side
(`POST /api/v1/albums/{id}/events`, never awaited), the overlay and the
share button from the browser; downloads count where they are sent. The
event route needs no CSRF token: a cross-site request carries neither the
session nor the bot-check cookie, so it never counts.

Each request that may count is decided in a spawned task and reduced to a
hash that recognises repeats within 30 minutes (see [Privacy and
security](privacy-security.md#counters)). Counts collect in memory per
album or item and are added to `album_counts` and `media_counts`, one row
per item and day, every 5 seconds and when the server stops. An album's own
counts are its page views, archive downloads and share-button uses; its
photos have their own rows. The rules that need no clock or randomness
(which user agents are programs, the day in the site's time zone, an
album's choice over the site's) are in `leafshutter_core::counts`.

Numbers for the whole site take the same way into `site_counts`, one row per
day and kind (`SiteKind`). Astro's server side reports views of the start
page, categories, tags, profiles, search and own pages
(`POST /api/v1/events`); the bot check counts itself. While
`counts.sources` is on, views and solved bot checks also carry the address
of the page that led here, which `crate::counters::source` shortens before
it goes into `source_counts`. A new kind needs a migration that adds it to
the table's `CHECK`. `GET /api/v1/admin/counts` returns everything the
Status section shows, by day or by month.

## Translations

UI texts come from one translation file per language. German and English are
maintained with the code; adding a language means adding a file. The default
language is an admin setting; visitors get their browser language when available.

The API speaks English. A message that reaches people as written, such as why
an upload was refused, comes with a stable `code` and the values in it
(`params`, such as the file name) next to the English `message`. The web app
shows the translation of `notice.<code>` with those values, and the English
message when a code has no translation yet. Error bodies use the same fields:
`error` (the code), `message` and, where there are values, `params`.

## API and generated code

The server describes its API with utoipa. `just gen` writes
`openapi/openapi.json` and generates the TypeScript client in `web/` from it.
Both are committed, and CI fails if they are out of date. The web app uses only
this client; integrations use the same API with tokens.

The API is served under `/api/v1/`, so a later breaking change can live next to
the old version. The health routes `/api/health` and `/api/ready` stay
unversioned, because Compose health checks and monitoring call them.

## Releases and deployment

- One version number for the whole project, following semantic versioning.
- Container images are published to GitHub Container Registry, for amd64 for
  now; arm64 follows. See [Releases](releases.md).
- The Compose file (`deploy/compose.yaml`) runs server, worker, web, tusd and
  PostgreSQL, with a migration step before the server starts. Reverse proxy
  snippets are in [Reverse proxy](reverse-proxy.md). Hardware video
  encoding (Intel Quick Sync/VAAPI, NVIDIA) is enabled by passing the device to the
  worker; the Compose file contains the lines commented out.
- Backups consist of a PostgreSQL dump and the originals directory.
