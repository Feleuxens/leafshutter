# Decisions

Lasting decisions and the alternatives that were rejected, so they are not
proposed again without a new reason. Decisions about individual features are
recorded in their issues.

| Topic | Decision | Rejected | Why |
|---|---|---|---|
| Origin | Clean-room implementation of Chevereto's features | Forking or porting Chevereto | Own licence choice, modern stack, no code inheritance |
| Audience | Portfolio for one photographer or a small invited group | Public image host | Guest uploads bring moderation and legal duties that a portfolio doesn't need |
| Backend | Rust (Axum, SQLx, utoipa) | PHP, Django, Go, Elixir, Python/FastAPI | Single binary, type-checked queries, strong guarantees for privacy rules |
| Frontend | Astro with React islands, rendered on the server | Single-page app, SvelteKit, Svelte islands | Fast pages, working link previews, little JavaScript; React matches existing projects |
| Repository | Monorepo | Separate API and web repos | API and client change in one commit; CI catches drift |
| Database | PostgreSQL | SQLite, MySQL | Job queue, full-text search and JSON in one service |
| Job queue | PostgreSQL table with `SKIP LOCKED` | Redis or a broker | One service fewer |
| Processing | `vips`, `ffmpeg`, `exiftool`, and for HDR gain maps `ultrahdr_app` and `heif-dec`, as subprocesses in the worker | Native bindings in the API process | Isolates untrusted files; best tools for each format |
| Uploads | tusd as a separate service | Resumable uploads in the server | Reference implementation of tus; no mature Rust server |
| Reverse proxy | Not shipped; configuration snippets instead | Bundled Caddy | Most self-hosters already run one |
| Media delivery | The server streams all media | Proxy tricks (`X-Accel-Redirect`) | One place for access checks; Rust streams efficiently |
| URL secrets | Random 22-character tokens; 10-character random short IDs | Prefixes of UUIDv7, encoded counters | UUIDv7 starts with a timestamp; encoded counters are enumerable |
| Album URLs | Flat slugs plus a redirect table | Nested paths | Moving an album never breaks links |
| Theming | Settings, palettes, layout options, custom CSS | Full template themes | Covers what a portfolio needs at a fraction of the cost and risk |
| Default design | "Darkroom": dark, photos first, colours follow the system | Gallery wall, editorial, contact sheet, grid | Chosen from mockups on the design canvas |
| Search | PostgreSQL full-text (`simple`, prefixes) plus trigrams and `unaccent` | Language stemming, separate search engine | Mixed-language descriptions; names and numbers matter most |
| Descriptions | One title and one description per photo | Fields per language | The photographer writes both languages in one text |
| Comments | None | Visitor comments | Would bring anonymous content and moderation |
| Search engines | Per-album switch; verified Google and Bing by IP; preview size only | Serving watermarked images to crawlers | Different content for crawlers counts as cloaking |
| Bot protection | Altcha proof of work | Anubis | Works more reliably in privacy-focused browsers |
| Counters | Server-side, no cookies or stored IPs | Analytics scripts | No tracking, no third parties |
| HDR | Deliver gain-map images; convert Apple gain maps to the standard format | Strip HDR, deliver PQ/HLG AVIF only | Works everywhere and falls back safely in browsers without HDR |
| RAW | Not accepted | RAW development | Photographers upload exported files |
| Downloads | Web size or full resolution; full resolution is the original image data with the fields the album hides removed, without re-encoding | Original file as stored, with all its metadata | The album's metadata policy holds everywhere, downloads included; no re-encoding keeps quality and HDR |
| Full-size JPEG of HEIC photos | HEIC and HEIF originals also offer a full-resolution JPEG with the gain map converted to ISO 21496-1, made on first download and kept | Converted full-size copies of every HDR photo; the original only | HEIC opens and shows HDR almost only on Apple devices; Apple gain-map JPEGs already open everywhere and fall back to SDR |
| SDR image of downloaded HDR JPEGs | Web-size and full-size JPEG downloads get an SDR image adapted to the HDR version (highlights lifted, rolled off into white) and a recalculated gain map; made on first download and kept | Adapting the SDR image of the site's derivatives; leaving downloads as exported | Downloads are often opened in SDR viewers, where the exported SDR image looks darker than the HDR photo; the site and the original download keep the photographer's SDR edit |
| Media keys | One random key per photo or video, renewed when an unlisted link is renewed or an album becomes stricter; storage paths separate and never in URLs | One key per file; the key as storage path | One lookup and one renewal per item; HLS segments share the key; renewing moves no files |
| Search results | Visitors find public content; signed-in users also find their own albums, all albums (admins) and private albums shared with them | Public content only, for everyone | Signed-in users find their own work through the same search field; other users' unlisted albums never appear |
| Profiles | Only for users with at least one public album | A profile for every account | Would list invited viewers and reveal which usernames exist |
| Legal pages | Operators link their own pages or write them in the admin area | Bundled legal texts | Every operator needs their own legal notice and privacy policy |
| Private albums | Visible to owner and admins; others only when shared | Visible to every signed-in user | A second invited photographer shouldn't see everything by default |
| Platforms | Images for amd64 and arm64 | amd64 only | Cheap to add; covers small ARM servers |
