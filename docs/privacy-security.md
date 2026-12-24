# Privacy and security

Leafshutter publishes photos of people, often at public events and sometimes of
children. This page lists the rules every part of the code keeps. If a change
would break one of them, change the rule here first, with a reason.

## Principles

- **Private by default.** New albums are private unless the photographer
  chooses another level when creating one. Metadata that identifies places,
  devices or times precisely is hidden unless the photographer shows it.
- **One place decides.** Visibility and metadata rules live in `crates/core`.
  Everything public is built from its filtered view models; nothing renders
  database rows or raw metadata directly.
- **No tracking, no third parties.** Public pages load nothing from other
  servers. Counters work without cookies or stored IP addresses.

## Visibility

Each album is **public**, **unlisted** or **private**:

| Level | Who sees it | Listed? |
|---|---|---|
| Public | Everyone | Yes: overview, categories, profiles, search, feeds, sitemaps |
| Unlisted | Anyone with the secret link | Never |
| Private | The album owner and admins; other users once the album is shared with them | Only to them, including in their search |

- **The most restrictive level along the album path wins.** A public album inside
  a private album is private. An unlisted album inside a public album stays
  unlisted.
- **Albums below an unlisted album.** An album that is unlisted only because of
  an ancestor opens with that ancestor's secret
  (`/a/{child-slug}~{secret}`) and is listed when the ancestor is opened.
  An album whose own level is unlisted is never listed, not even inside an
  unlisted parent, and opens only with its own secret.
- An album can additionally require a password (see [Album
  passwords](#album-passwords)).
- Photos inherit visibility from their album. A photo reached through an
  unlisted album carries the album's secret in its URL
  (`/a/{slug}~{secret}/{shortId}`).
- **Photos without an album** are private to their owner: only the owner
  (while an editor or above) and admins see them, under **Settings →
  Without album**. Nobody else learns they exist (404), shares and
  passwords don't apply, and they have no photo page and appear in no list,
  search, feed or sitemap. Their files load under the rules of a private
  album shared with nobody (`leafshutter_core::permissions::check_unfiled`,
  `UNFILED_VISIBILITY`). A photo gets there by uploading to **No album**,
  by **Move to → Without album** in its album (owner and admins only, so an
  album editor never loses a photo they don't own), or by deleting its album
  with **Keep the photos**. Each of these renews its media key, so links
  shared before stop working; moving it into an album later follows the
  usual rule for moved photos.
- Lists that cross albums contain photos and albums from **public** albums only.
  This covers the overview, category pages, user profiles, "most viewed",
  feeds, sitemaps, and counts shown next to any of them.
- **Search** is the one exception. Visitors who aren't signed in find public
  content only. Signed-in users also find their own albums, every album if they
  are admins, and private albums shared with them. Other users' unlisted albums
  never appear. Albums behind a password appear only to their owner and
  admins, since search can't ask for the password.
- **Tags** follow the metadata policy too: camera and lens tags appear on a
  photo, on tag pages and in search only where the album shows the camera or
  the lens, and nowhere while automatic tags are turned off.
- **Sharing.** The owner of a private album (or an admin) shares it with
  other users, as viewer or editor (the album's settings, card
  **Sharing**). A share covers the album's child albums too, unless a child
  is shared with the same user itself: the nearest share on the album path
  applies. Shares count only while the album is effectively private; they
  are kept when it becomes public or unlisted and count again when it is
  private. Viewers see the album, its photos and videos, without its
  password. Editors also upload, edit, move and remove photos and videos if
  their own role is Editor or above, but never change the album's settings,
  visibility or sharing, and never delete it. Every request checks the
  shares again, media files and running videos included, so removing a
  share takes effect at once. Users find albums shared with them under
  **Settings → Shared with me** and in search.
- **Profiles** exist only for users with at least one public album. For everyone
  else, `/u/{username}` returns the same 404 as an unknown username, so the
  instance reveals no list of its accounts.

## Two-step sign-in

- Users add passkeys (WebAuthn) and an authenticator app (TOTP) under
  **Settings → Profile**, card **Two-step sign-in**. Accounts with one
  sign in with the password first, then with a passkey, a code from the app
  or a recovery code (`crates/server/src/second_factor.rs`,
  `leafshutter_core::second_factor`).
- Between the two steps, the browser holds the cookie `__Host-ls_pending`
  (HttpOnly, Secure, SameSite=Strict): a random 256-bit token whose SHA-256
  is stored. It lasts five minutes and ends after five wrong codes; then
  the sign-in starts again with the password. No session exists before the
  second step.
- Each TOTP code works once (the last used time step is stored), within
  one step of the server's clock. The TOTP secret is encrypted with
  `LEAFSHUTTER_SECRET_KEY`, like secret settings.
- Adding the first second factor makes ten recovery codes, shown once.
  They carry 80 random bits each and are stored as SHA-256; a used code is
  deleted. Removing the last second factor deletes the codes.
- Passkeys need user verification (the device's PIN, face or fingerprint)
  and work only on the site's public address (`LEAFSHUTTER_PUBLIC_URL`);
  without it, the site offers the authenticator app only.
- Removing a second factor or making new recovery codes needs the password
  or a passkey confirmed in the last ten minutes.
- **Requiring a second factor:** **Settings → Users**, card **Two-step
  sign-in**, makes it required for admin and owner accounts. An account
  without one adds it at its next sign-in, before it gets a session;
  sessions already open stay. The last required second factor can't be
  removed. The user list shows each user's second factors.
- **Last way back in:** `leafshutter reset-password <user>
  --remove-second-factors` sets a new password and removes the account's
  passkeys, authenticator app and recovery codes.
- API tokens are unaffected: they act for their user without a second
  step, so make them only where you need them.

## Album passwords

- The album's owner or an admin sets a password in the album's settings
  (card **Password**), 4 to 200 characters. Only its Argon2id hash is
  stored. A password anywhere on the album path applies: an album inside
  a protected album needs its password too, and its own as well if it has
  one.
- Visitors see a password page instead of the album or photo. Its link
  preview carries the album's title and the site's name, nothing else: no
  description, no cover.
- A right password is remembered for the visitor's browser session: the
  cookie `__Host-ls_visit` (HttpOnly, Secure, SameSite=Lax, no expiry, so
  it ends when the browser is closed) holds a random 256-bit token, and the
  table `album_unlocks` only its SHA-256 and the album. Each unlock also
  ends after 24 hours. The cookie exists only after someone typed a right
  password, identifies nothing else and is never counted
  (`crates/server/src/unlocks.rs`).
- Owners, admins and users the album is shared with never need the
  password.
- Media files of a protected album load only for those who may open it,
  and are sent with `Cache-Control: private`. Unlocks are checked on every
  request, video segments included, and never kept in a cache.
- Changing or removing the password deletes every unlock of the album, so
  access ends with the next request. Setting a password where none applied
  renews the media keys of the photos behind it.
- Wrong passwords are limited per client address and album (**Settings →
  Privacy → Request limits**, 10 per 15 minutes by default). Over the
  limit, even the right password waits.
- Albums behind a password never appear in lists that cross albums except
  the start page's top-level albums, never in feeds, sitemaps or search
  engines, and in search only for their owner and admins.

## API tokens

- Users make tokens for scripts and tools under **Settings → Profile**,
  with a name, scopes (`albums:read`, `albums:write`, `media:upload`,
  `media:originals`) and an optional expiry. A token starts with `lsh_` and carries about 256 random
  bits; it is shown once, and only its SHA-256 hash is stored.
- A token acts for its user with the user's current role, limited to its
  scopes, so it never has more rights than the user and loses them with
  the user: a lower role, a deactivated account or a revoked token takes
  effect with the next request.
- Each route lists the scopes it accepts in the OpenAPI description, and
  the server enforces exactly that list. Routes that list none (account,
  tokens, users, settings) refuse tokens. A request with a token is that
  token's user only, never the user of a cookie sent along.
- Requests with a token need no CSRF token: browsers never send the
  `Authorization` header on their own, so another site can't make such a
  request. They skip the bot check.
- The user sees when each token was last used and revokes it there.
- `media:originals` is the one scope that reaches past an album's metadata
  policy: see "Originals for their owner" below. No other scope includes it.

## Secrets in URLs

- Unlisted links and media keys are 22 random base62 characters (~131 bits)
  from a cryptographically secure random generator.
- They are never derived from IDs, timestamps, counters or UUIDv7.
- Changing an unlisted link revokes the old one immediately.
- Redirects from old links (renamed albums, or album links of a site
  Leafshutter replaced) lead on only if the visitor may open the album. An
  old link carries no secret, so it never leads to an unlisted album. The
  Chevereto import therefore creates no redirects for unlisted albums: their
  old codes are short and guessable.
- Each photo or video has one media key, used in all of its media URLs. The key
  is renewed for every affected item when an unlisted link is renewed, and when
  an album's effective visibility becomes stricter (public to unlisted or
  private, unlisted to private). Old media URLs then return 404, and shared
  caches keep public files for at most a day.
- Short IDs (10 random characters) are used only where the server checks access on
  every request; guessing one gets nothing.
- Invite and password reset links carry 256 random bits; only their SHA-256
  hash is stored. They work once. A reset link sent by email works for an hour,
  one made by an admin for a day, and using one ends every session of the
  account.
- "Forgot password" answers the same whether or not an account has the address,
  and does its work after answering, so neither the answer nor its timing tells.
  Requests are limited per client address and per typed address.

## Metadata

Leafshutter reads all metadata on upload (EXIF, XMP, IPTC, maker notes, and
the QuickTime tags of videos) and keeps it privately. A video's location
(Apple's QuickTime keys, `©xyz`) is GPS data like a photo's, under the same
allowlist. What visitors see is decided by an **allowlist**: a site-wide
default (**Settings → Privacy**) with per-album overrides (the album's
settings, card **Metadata**).

- An album without its own list shows its parent's, and at the top the
  site's default. The nearest list on the album path applies. Unlike
  visibility, a child album may show more than its parent: a landscape
  series can show the location inside an album that hides it.
- The nearest list is stored with the album's other effective settings
  (`albums.effective_metadata_shown`); an album without one on its path
  reads the site's default on every request. A change to either takes
  effect at once and regenerates no file.
- GPS position and serial numbers are marked as sensitive wherever the
  lists are edited.
- Capture times count as metadata wherever they appear: the photo view
  shows the date and time only as the list allows, an album's date range is
  left out without the capture date and shows only the day without the
  capture time, and the album's photo list gives visitors exact capture
  times only when both are shown.

| Field | Default |
|---|---|
| Camera, lens, aperture, shutter, ISO, focal length | Shown |
| Capture date and time | Shown |
| GPS position | Hidden |
| Camera and lens serial numbers | Hidden |
| Software, editing history, maker notes | Hidden |

The allowlist applies everywhere metadata leaves the server:

- photo view and API responses;
- automatic camera and lens tags;
- search and link previews;
- downloads.

Derivatives, including web-size downloads, carry only the colour profile, HDR
data and copyright metadata (creator, copyright notice, usage terms, copyright
URL). The copyright URL is a site setting, never the photo's own page, so a file
never carries an unlisted album's secret.

## Downloads and original files

- Albums decide what visitors may download: nothing, the web size, or full
  resolution. An album without its own choice follows the site's default
  (**Settings → Site → Album defaults**), which is nothing until an admin
  changes it; a changed default applies at once to every album that
  follows it, never to albums that chose for themselves. Downloads are made
  in the worker on the first request, kept, and handed out only while the
  album still allows them (`crates/server/src/media/downloads.rs`). With
  **Settings → Server → Downloads** set to make them ahead of time, the
  worker makes them after upload or every night, but only for photos that
  are not hidden or in the trash, in albums that offer the download, with
  the album's metadata policy at that moment. They are the same files a
  request would make, and they go with the photo like every other file.
- A full-resolution download is the original image data, not re-encoded, with
  every field the album's metadata policy hides removed. Colour profile and HDR
  gain maps (including Apple's gain-map parameters in maker notes or XMP)
  survive.
- For HEIC and HEIF originals, visitors can also download a full-resolution
  JPEG with the gain map converted to ISO 21496-1. It is offered next to the
  original, never instead of it. It is a derivative: it carries only the
  colour profile, HDR data and copyright metadata, like web-size downloads.
- The original download keeps only the fields the album shows, plus what the
  image needs to look right and copyright (the same rules as removing
  "everything" from an original); the result is checked like a removal. It is
  stored per policy, so a changed policy makes a new file. When the check
  fails, the download job fails: visitors are told that the download can't
  be prepared, and no new job is queued until an admin tries the failed job
  again or discards it in the overview. Capture date and
  time are one timestamp in the file: they stay only when the album shows
  both. Videos' header times are set to zero when they don't. MKV and WebM
  originals aren't offered.
- Downloaded JPEGs of HDR photos (web size, and the full-size JPEG of HEIC
  originals) get an SDR image adapted to the HDR version: in linear light,
  the brightest channel goes through a curve that leaves everything up to
  0.8 alone and rolls brighter values off into white, every channel scaled
  alike to keep hues, and the gain map is recalculated so HDR displays show
  the same picture (`crates/server/src/media/hdr.rs`, `adapted`).
- Web-size videos are the largest rendition up to 1080p, remuxed from its
  segments into one MP4 without metadata.
- File names are the album's and the photo's title.
- **Album archives.** Where an album allows downloads, visitors download
  it as one ZIP file (**Download all**). The archive holds exactly what
  single downloads give: the web size, or the originals without the fields
  the album hides; videos at the same choice, unless the album leaves them
  out (album settings, **Include videos in "Download all"**). Only the
  album's own photos and videos. Entries are stored unchanged and carry no
  times. Every request checks the album's rules again, as for its page:
  visibility, secret link, sharing, bot check and download setting.
- An archive is built by the worker on request and reused while its
  content key matches, a hash of everything that decides its content
  (download setting, metadata policy, titles, each item's version and
  generation). When the album changes, the old archive is no longer served
  and the worker deletes it; archives nobody asked for within
  **Settings → Server → Album archives** (24 hours by default) go too.
  Archives above the size limit there (4096 MB by default) are refused
  with a message saying so (`crates/server/src/archives.rs`).
- **Originals for their owner.** The owner of an album, and admins, can
  download its originals exactly as stored, with every metadata field,
  through `GET /api/v1/media/{id}/original` (`crates/server/src/api/media.rs`,
  rule in `leafshutter_core::permissions::check_original`). API tokens need
  the scope `media:originals`. This is the same file the owner's data
  export contains, one at a time, for tools that analyse photos. The
  album's download setting, metadata policy and the download limit don't
  apply, the request isn't counted, and the answer is never cached
  (`Cache-Control: private, no-store`). Album editors, viewers and everyone
  else get 404, because the file holds what the album hides from them.
  Metadata removed from an original is gone from this file too: the route
  serves the current version only.
- Very large photos can be loaded in full resolution in the photo view, only
  in albums that allow full-resolution downloads (anyone who can view the
  file can save it). That file is a derivative like the others.
- Photographers can also remove metadata from the stored originals, on upload
  (for the whole batch, with a site default in **Settings → Privacy**) or
  later (for a selection in the album). Removed fields are deleted from the
  file **and** from the metadata stored in the database.
- Removing metadata never changes image data, colour profile or HDR gain maps.
  Capture time, camera and lens stay stored for sorting and display.

### Removing metadata from originals

The groups and the exiftool arguments for them are defined in
`crates/core/src/metadata/removal.rs`; the worker runs them in
`crates/server/src/media/removal.rs`.

| Group | What exiftool deletes |
|---|---|
| GPS position | Every tag whose name starts with `GPS`, in every group (EXIF, XMP, QuickTime) |
| Serial numbers | Every tag whose name ends with `SerialNumber`, maker notes included |
| Software and editing history | Software, creator tool, host device, XMP history and document IDs, Camera Raw settings, modify dates |
| Everything | All metadata, then copies back camera, lens, exposure, capture time, orientation, colour space and copyright; then the three groups above |

"Everything" keeps what the image needs to look right: the ICC profile, the
MPF index and trailer of JPEGs with a gain map, Apple's APP10 segment with
the HDR gain curve, the XMP namespaces that describe gain maps, and Apple's
maker notes on photos whose HDR headroom is stored there (other maker notes
go). HEIC auxiliary images, the gain map among them, are images, not
metadata, and stay.

- exiftool works on a copy in the job's work directory. The copy replaces
  the original only when its decoded pixels are identical, its colour
  profile and HDR markers are the same, and a JPEG's gain map image is
  byte for byte the same; for videos, when the media data has the same
  size. Otherwise the job fails and the original stays.
- On upload, removal runs first in the processing job, before any metadata
  is read into the database.
- The cleaned file becomes the original of the next version and the old
  file is deleted. Derivatives carry none of the removed fields, so they
  move to the new version unchanged; their URLs change with it, so caches
  load them again.
- The upload's checksum stays, so the same file uploaded again is still
  recognized as a duplicate.
- MKV and WebM files can't be written by exiftool: removal fails for them
  with a message, and the original stays as it was.
- exiftool deletes every APP segment it can't name when it removes
  everything, the ISO 21496-1 segment (`urn:iso:std:iso:ts:21496:-1`)
  included. JPEGs whose primary image announces the gain map only there,
  without `hdrgm` XMP, would lose HDR in Chrome, so removing everything and
  the original download fail for them, and the original stays. Removing
  location, serial numbers or software works.

## Search engines and crawlers

- Each album has an "allow search engines" setting, with a site-wide default
  (off). Only public albums without a password are ever indexed.
- Allowed crawlers (Google, Bing, each switchable) are recognized by their
  **published IP ranges**, which the worker downloads once a day, and only
  while some album may be indexed. A user agent alone proves nothing
  (`crates/server/src/crawlers.rs`).
- Verified crawlers skip the bot check on album pages they may index and see
  the **preview size**, the same file every visitor sees in the grid. Photo
  pages and larger files stay behind the check. Crawlers never get a different
  version of a file than visitors (no cloaking).
- Everything not allowed carries `noindex`. Individual photo pages and media are
  always `noindex`. The overview may be indexed when the site's default allows
  search engines.
- `robots.txt` excludes known AI crawlers by default, including `Google-Extended`.
  `sitemap.xml` lists the overview (when allowed) and the albums that may be
  indexed, nothing else.

## Requests the server sends

The server and worker contact other sites only for these, and only while
the setting that needs them is on:

- **Search engines' crawler addresses** (see above): once a day, while an
  album allows search engines.
- **New releases** (#105, **Settings → Server → Updates**, off by
  default): once a day, an anonymous `GET` of
  `https://api.github.com/repos/Feleuxens/leafshutter/releases` with the
  user agent `Leafshutter`. It carries no version, address, ID or other
  data about the instance; GitHub sees the server's IP address.
- **Email**, through the operator's own mail server, when one is set up.

## Feeds and embeds

- The JSON feed (`/api/v1/feeds/albums`), the Atom feed (`/feed.atom`) and
  the embed (`/embed.js`) list the start page's albums: top-level albums
  that are effectively public, without a password and not in the trash
  (`crates/server/src/api/feeds.rs`, with
  `leafshutter_core::visibility::in_cross_album_lists`). They are the same
  for everyone, signed in or not.
- They name an album's title, description, date (its own, or the day it
  was created; never capture times), counts, link and cover. Covers are
  the preview and the SDR sizes up to the preview size, which load without
  the bot check.
- Browsers on the websites listed under **Settings → Site → Show albums on
  other websites** (`feeds.allowed_origins`) may read the JSON feed from
  scripts: the answer names the request's `Origin` in
  `Access-Control-Allow-Origin` only when it is listed exactly. Cookies are
  never allowed along (no `Access-Control-Allow-Credentials`).
- The embed builds its tiles with DOM methods in a shadow root, never from
  HTML strings, and only follows `http` and `https` links.

## Bot protection

Album pages, photo pages, downloads and media above the preview size are
protected by a proof-of-work check in Altcha's format
(`crates/server/src/check.rs`):

1. The page shows the check. The browser fetches a challenge (a salt with an
   expiry, and the SHA-256 of salt and a secret number, signed with HMAC),
   tries numbers in a worker until the hash matches, and sends the solution.
   The server checks the signature, the hash and the expiry, accepts each
   challenge once, and sets the cookie `__Host-ls_check`: an expiry and an
   HMAC over it, valid for 6 hours by default (**Settings → Privacy → Bot
   check**). It identifies nobody.
2. Without the cookie, the API routes of an album, its photos and its
   downloads answer `check_required` (with the page's link preview), media
   files above the preview size answer `403`, which also stops hotlinking,
   and video playlists and segments answer `403`.
3. Pages that show larger images without asking for the check first (the
   start page, categories, tags, search, profiles), or that stay open
   longer than the cookie lasts, solve it in the background when a media
   image answers `403`, once, and then load the failed images again, without
   a reload (`web/src/lib/recover.ts`). A video that stops playing for the
   same reason solves it, too, and starts again where it was. It is the
   same proof of work.

Exempt: everything up to the preview size (800 px on the long edge by
default), so thumbnails on the overview, category and tag pages and in search
work before any check, and so do link previews; signed-in users; and verified
crawlers on album pages they may index. The check page carries the same
OpenGraph tags as the page behind it, so messengers show link previews without
solving the check. Requests with an API token skip it too, like signed-in
users. The album feeds and the embed need no check: they hold only public
albums and covers up to the preview size. An admin can turn the check off.

Requests are limited per client address (`crates/server/src/limits.rs`, in
memory, per server process): every API request, sign-in, search, downloads
and bot checks, each configurable under **Settings → Privacy → Request
limits**. Over a limit, the answer is `429` with `Retry-After`, and the server
logs it. The client address comes from forwarded headers only when the
request comes from a configured trusted proxy; without trusted proxies, the
server logs once when it sees forwarded headers. Wrong album passwords
are limited per address and album (see [Album
passwords](#album-passwords)), and so are sent removal requests (see
[Deletion and personal data](#deletion-and-personal-data)).

## Counters

Views, downloads and share-button uses are counted on the server
(`crates/server/src/counters.rs`), so counting needs no script and no cookie.

- **What counts.** A view of an album page or a photo (its page, or the
  overlay, which reports the view with a small request), a single-file
  download or a **Download all** archive, and a use of the share or copy-link
  button. A share count means "button used"; what happens afterwards is
  invisible to the server.
- **No identifiers.** The database holds one row per item and day with three
  numbers (`album_counts`, `media_counts`), and one row per day and kind for
  the numbers of the whole site (`site_counts`). It never holds visitors'
  addresses, user agents, cookies or hashes of them; a test checks every
  table for them.
- **The whole site.** Per day, nothing about who or which album:
  - the bot check: how often it was asked for (once per visitor in 30
    minutes), solved and rejected;
  - views of the start page, categories, tags, profiles, search and own pages.
    These open without the bot check, so they count without it, and bots that
    pose as browsers can be among them. Signed-in admins don't count. What
    visitors search for is never stored;
  - pages opened by verified Google and Bing crawlers;
  - phone, tablet or computer, read from the user agent of visitors who
    passed the bot check or are signed in.
- **Where visitors come from** is counted only while an admin turns it on
  (**Settings → Privacy → Counters**, off by default). `source_counts` then
  holds, per day, the address of the page that linked here and a number, not
  the album that was opened.
  - Everything after `?` or `#`, user names and passwords in the address are
    removed, because they can identify people.
  - Addresses that contain `~` keep only the site's name, so the secret of an
    unlisted album is never stored.
  - Apps, IP addresses and names of local networks count as "Other". So does
    everything beyond 200 different addresses per day.
  - The numbers are kept forever unless an admin sets a number of months; the
    worker then deletes older ones.
- **Repeats.** The same visitor doing the same thing to the same item within
  30 minutes counts once. To recognise them, the server keeps a SHA-256 of a
  secret, the event, the item, the client address and the user agent. The
  secret is random, exists only in memory and changes every day, and each
  hash is forgotten after 30 minutes. Behind a reverse proxy this needs the
  proxy and the web app in `LEAFSHUTTER_TRUSTED_PROXIES`, as the request
  limits do; otherwise visitors with the same browser count as one.
- **Not counted:** browsers that haven't passed the bot check (while it is
  on), verified search engine crawlers, link-preview bots and other programs
  (recognised by user agent, which here only ever keeps a request *out* of
  the counts), requests with an API token, and signed-in users in their own
  albums. Crawlers appear only in their own number for the whole site.
- Counts collect in memory and are written every 5 seconds, and once more
  when the server stops; a crash loses at most those seconds. Deciding
  whether a request counts runs in its own task, so pages and files never
  wait for it. Days are those of the site's time zone.
- **Who sees the numbers.** Admins see the whole site's under **Settings →
  Status**; whoever may change an album sees its page views in the album
  list, and its counts and its photos' in the album. Visitors see a counter only where it is turned on: per counter
  under **Settings → Privacy → Counters** (off by default), with per-album
  overrides (the album's settings, card **Counters**). Visitors see all-time
  counts, rounded.
- **Most viewed.** The start page can list albums by views in the last 30
  days or all time, while visitors see view counts. Like every list that
  crosses albums, it holds public albums only. In the settings area, albums
  and an album's photos can be sorted the same way.

## Deletion and personal data

- **Trash:** deleted photos and albums stay in the trash for 30 days, then they
  are purged.
- **Removal form:** every photo links to a form with the photo already
  filled in (**Ask for removal**, `/a/{slug}/{shortId}/removal`). It asks
  for a name, a way to reply and a reason, needs the bot check, and links
  to the operator's privacy policy, if one is set. Visitors can ask only
  about photos they can see. Sent requests are limited per client address
  (**Settings → Privacy → Request limits**, 5 per hour by default).
- **Who handles requests:** admins and the owner, under **Settings →
  Removal requests**. With **Album owners handle requests for their own
  albums** (**Settings → Privacy**, card **Removal requests**), editors also
  see and handle the requests for photos in albums they own. When email is
  set up, each of them gets an email per new request; it names the album
  and photo, never the person who asked or their message
  (`crates/server/src/removals.rs`).
- **Answers:** delete the photo for good, hide it, or dismiss the request.
  Deleting skips the trash: purging removes the original, every
  derivative, video segment and archive, and invalidates cached copies. The
  request keeps only the note that the photo was deleted. Deleting or
  hiding closes every open request for the same photo.
- **Hidden photos** (`media_items.hidden_at`) are seen only by their
  album's owner and admins, who show them again in the album's photo list.
  They leave the album's page, list, counts and cover, the photo page,
  archives, downloads, categories, tags, search and feeds, and their media
  files answer 404 to everyone else (`leafshutter_core::visibility::can_load_media`).
  Hiding renews the photo's media key, so links shared before stop working.
- **Retention:** closed requests, with the name, contact and message they
  hold, are deleted after the retention period (**Settings → Privacy**,
  card **Removal requests**, 90 days by default). Open requests stay.
- **Data export** (#91, `crates/server/src/exports.rs`): every user can
  download their albums with the originals, a JSON file per album, their
  photos without an album and their account data as one ZIP file (see
  [Export your data](data-export.md)); admins can do it for any user.
  - Only the user and admins can download it. Others get 404, the same as
    for an export that doesn't exist.
  - It holds no secrets: no password hashes, unlisted links, media keys,
    API tokens or second-factor secrets. Removal requests about the user's
    photos appear without the visitor's name, contact and message, which
    are another person's data.
  - It is deleted seven days after it is ready, and when a newer export of
    the same user is ready. Purging a photo or album, or removing metadata
    from an original, deletes the owner's exports at once, because they
    hold copies of the originals.
  - The email that says it is ready goes to whoever asked for it and links
    to the settings page, not to the file.

## Uploads

- Every upload is untrusted. Files are opened only by the worker, through `vips`,
  `ffmpeg`, `exiftool`, `ultrahdr_app` and `heif-dec` as separate processes with time
  and memory limits.
- File types are recognized by content, not by extension. SVG and RAW files are
  not accepted.
- Size limits are configurable separately for images and videos. Videos also
  have limits for length (default 15 minutes) and resolution (default 4096
  pixels on the long edge), checked with `ffprobe` before anything is encoded.
- `ffprobe` and `ffmpeg` are told the container format the upload was
  recognized as (MP4 or Matroska), so a file can't be read as a playlist or
  another format that refers to further files. The container image's FFmpeg
  is built without network protocols.
- Video renditions keep no metadata from the upload: no location, no device
  names, no creation time.
- Video playlists and segments follow the same access rules as images, under
  the video's media key. Access decisions for them are kept in memory for at
  most five seconds, so a stricter album or a renewed key closes running
  players within that time. Decisions that rest on a share or an unlocked
  album password are never kept.
- Derivatives are re-encoded, never copied from the upload.
- Duplicates are recognized by the SHA-256 of the uploaded bytes, within the
  target album (or the uploader's own photos without an album). The uploader
  can compute it in the browser and ask `POST /api/v1/uploads/duplicates`
  before sending a file. That check answers only those who may upload into
  the album, the same check as starting an upload: to anyone else it would
  reveal what a private album contains. The server checks again after every
  upload, so a client that skips or fakes the question gains nothing.
- Hardware video encoding (#50) runs as two processes. One `ffmpeg` reads the
  upload under the usual time and memory limits and writes decoded frames and
  audio to a pipe. The other reads only that pipe, never the upload, and is
  the only process that may open the graphics devices (`/dev/dri`,
  `/dev/nvidia*`) and read `/sys`. It keeps the time limits and file
  restrictions but has no memory limit, because GPU drivers reserve far more
  address space than any limit allows.

## Web security

- A strict Content Security Policy on all pages. Public pages load fonts,
  scripts and styles only from the instance itself, unless the admin allows
  other servers for snippets (see below).
- WebAssembly is blocked everywhere except on the upload page
  (`/settings/upload`), which adds `'wasm-unsafe-eval'` to compute checksums
  with hash-wasm. JavaScript `eval` stays blocked there too, and the page
  loads no custom code.
- Custom CSS is allowed. Custom JavaScript is an explicit admin setting with a
  warning, because it runs with the visitor's access to the site.
- Session cookies are `HttpOnly`, `Secure` and `SameSite=Lax`.
- Public pages for a logged-in visitor show their name and picture, so they are
  sent with `Cache-Control: private`: a shared cache between visitor and site
  never stores them. Settings pages are `private, no-store`.

### Snippets, custom CSS and custom JavaScript

Admins add HTML snippets (end of `<head>`, start of the page, footer), their
own CSS (#81) and their own JavaScript under **Settings → Custom code**
(setting `site.custom_code`, #82). The rules (`leafshutter_core::snippets`,
`web/src/lib/custom-code.ts`):

- **Public pages only.** The settings area, sign-in, invitations, password
  resets, setup, the maintenance page, the admin's live preview, and the
  pages where visitors type an album password or a removal request never
  load snippets, CSS or scripts, and keep the strict policy. A broken
  stylesheet therefore never locks an admin out of the settings.
- **No scripts by accident.** **Run custom JavaScript** is off by default.
  While it is off, the script isn't served, and saving a snippet with a
  `<script>` element, an event handler attribute, a `javascript:` URL or
  similar fails. This guards against pasting a script by mistake; it is no
  sanitiser, because whoever edits snippets is an admin who may turn scripts
  on.
- **Nothing from other servers by accident.** Public pages load from other
  servers only what the allowlist names, per kind of file (scripts,
  stylesheets, images, fonts, requests from scripts, embedded pages, audio
  and video): HTTPS origins such as `https://stats.example.com`, without
  paths or keywords. Each list widens only its own directive of the
  Content Security Policy, on public pages only. The script and the CSS are
  served by the instance (`/custom.js`, `/custom.css`). A `url()` or
  `@import` in custom CSS that points to another server is blocked unless
  that server is on the list for its kind of file.
- **Said where it matters.** While the allowlist names any server,
  **Settings → Privacy** shows a note listing them.

## Containers

- Leafshutter never runs as root. The server image's entrypoint starts as
  root only to give the media and uploads folders to Leafshutter's user
  (`LEAFSHUTTER_UID`, `LEAFSHUTTER_GID`, 10001 by default), then runs
  Leafshutter as that user. tusd and the web app run as their own users.
  When graphics render devices are passed into the container, Leafshutter's
  user also gets their group (never root's), so the worker can use them for
  hardware video encoding.
- Commands run with `docker compose exec` skip the entrypoint and run as root
  inside the container. Use `docker compose run` to run a command as
  Leafshutter's user.

## Secrets at rest

Secrets entered in the settings (SMTP password, storage credentials) and
the secrets of authenticator apps are encrypted with a key from the
environment. A database dump does not reveal them.
Queued emails (address, text and one-time link) are encrypted the same way
while they wait for the worker.

## Tests

Every privacy rule on this page has an automated test. Changes to listings,
search, media delivery, downloads, metadata or deletion include a test that:

- an unlisted and a private album do not appear where they must not;
- hidden metadata fields do not appear in responses, previews, tags or
  downloads (web size and full resolution);
- media URLs stop working after their key was renewed;
- removed metadata is gone from the original and the database;
- purged files cannot be fetched afterwards.
