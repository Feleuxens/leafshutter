# Design

This page describes how Leafshutter looks and behaves. The mockups below show
example content: every visible text comes from settings or data, and photos are
blurred placeholders.

| Screen | Desktop | Phone |
|---|---|---|
| Album overview | [Dark](design/01-overview-dark.webp), [light](design/02-overview-light.webp) | [Phone](design/03-overview-phone.webp) |
| Album page | [Desktop](design/04-album.webp) | [Phone](design/05-album-phone.webp) |
| Photo view | [Desktop](design/06-photo-view.webp) | [Phone](design/07-photo-view-phone.webp) |
| Admin: album with bulk editing | [Desktop](design/08-admin-bulk-editing.webp) | [Selection](design/12-admin-selection-phone.webp), [editing](design/13-admin-edit-phone.webp) |
| Admin: upload | [Desktop](design/09-admin-upload.webp) | |
| Admin: album settings | [Desktop](design/10-admin-album-settings.webp) | |
| Admin: branding and theme | [Desktop](design/11-admin-branding.webp) | |

The mockups are a guide, not a pixel specification. Where they and this page
disagree, this page wins.

## Principles

- **Photos first.** The interface stays quiet and steps back. No decoration that
  competes with images.
- **Phones first.** Many visitors open an album on their phone right after an
  event. Every screen works at 360 px width with one hand.
- **Follow the system.** The colour mode follows the visitor's system setting.
  The layout stays the same in light and dark mode; only colours change.
- **Configurable, not personal.** Name, logo, texts, links, colours and layout
  options come from the admin area. Nothing about one photographer is built in.

## Logo

The Leafshutter mark is a rounded tile with a leaf cut out of it, the leaf
carrying a midrib. Files and usage rules are in `assets/brand/`. Leafshutter's
own mark appears only as the default favicon and logo of a fresh instance, in
the README and in the admin sign-in page; operators replace it with their own.

## Default theme: Darkroom

### Colours

| Token | Dark | Light | Use |
|---|---|---|---|
| `--bg` | `#0d0d0e` | `#f6f6f4` | Page background |
| `--surface` | `#141415` | `#ffffff` | Panels, sheets |
| `--surface-2` | `#1f1f21` | `#ececea` | Secondary buttons, chips, choices, selected navigation |
| `--border` | `#242426` | `#e2e2e0` | Form fields and table rules |
| `--text` | `#ededed` | `#141414` | Body text |
| `--text-muted` | `#a8a8a8` | `#5e5e5e` | Metadata, secondary text |
| `--accent-select` | `#4c8dff` | `#1d5fd6` | Selection in the admin area |
| `--badge-hdr` | `#ffd27a` | `#8a5a00` | HDR badge |
| `--danger` | `#ff9b9b` | `#b42318` | Destructive actions |

Text on photos (titles over album covers) is always white on a dark gradient,
in both modes.

### Type

- **Inter** for interface and text; **IBM Plex Mono** for metadata lines (dates,
  counts, camera data) at 12 px, in sentence case without extra letter
  spacing. Admins can choose other fonts.
- No small capitalised labels: section names, statuses and badges are in
  sentence case at a readable size. Acronyms such as HDR stay as they are.
- Fonts are served by the instance. Admins choose from a bundled set or upload
  their own.
- Body 14–16 px; album titles on covers 16 px semibold; page titles
  `clamp(28px, 4.5vw, 56px)`. Nothing meant to be read is smaller than 12 px.
- Running text (descriptions, the intro) is in the full text colour; grey is
  for metadata and hints.
- Inputs use at least 16 px text, so phones don't zoom in on focus.

### Shape and spacing

- Album tiles and photos have no or very small corner radius (up to 4 px).
  Buttons and chips are pill-shaped.
- Grid gaps are tight (3–6 px) so photos read as one surface.
- Every touch target is at least 44 × 44 px.

### Surfaces, not lines

- Surfaces are told apart by a step in tone (`--bg`, `--surface`,
  `--surface-2`), never by an outline or a divider. Cards, choices, chips, the
  drop zone, the sidebar and panels are filled areas without a border.
- Lines belong only to form fields and real tables.
- Buttons are one flat fill: primary in the text colour, secondary in
  `--surface-2`, danger tinted red. Ghost buttons have no fill at rest, for
  tools over a busy area such as the photo view.
- A selected choice is filled (tinted with the selection colour, or inverted
  for chips), not outlined.
- Shadows only on what floats: menus, dialogs, the phone bottom sheet.
- No gradients, except the dark scrim that keeps text on photos readable.
- No label above a heading. A heading says what the section is; supporting
  information goes below it.

## Public pages

### Album overview

- Header with site name or logo, navigation links and search.
- Optional banner for the newest or a pinned album: the title, below it a
  metadata line ("Newest album · date"), and a button with the photo count.
- Optional intro: heading, a short line below it, paragraph. Hidden when empty.
- Category filter as chips.
- Square album tiles with the title and a metadata line over the photo.
- Endless scrolling or page numbers (setting).

### Album page

- Breadcrumb, title, metadata line (date, place, counts), description.
- Actions sit beside the title: optional call-to-action button, album download
  (ZIP, when the album allows downloads), share. On phones the title takes the
  full width, the metadata line and description follow, and the actions form
  a row of their own at the right below them.
- Photos in **justified rows** of equal height, or in a **masonry** grid (a
  layout option); both keep each photo's aspect ratio. Badges for HDR and for
  videos (with duration).

### Photo view

- Opens as an **overlay** above the album and changes the address to the photo's
  own URL. Back closes it and returns to the same scroll position.
- Arrow keys and swiping move between photos. Opening the URL directly renders a
  full page.
- Desktop: photo in the centre, info panel on the right (title, description,
  visible metadata, category and tags, download, copyright, removal link).
- Phone: photo full width, bottom sheet with title and three large buttons
  (share, download, details). Swiping up opens the details.
- Share uses the device's share sheet where available, otherwise "copy link".
- Very large images load full resolution on request (size threshold setting).

### Maintenance page

- While maintenance mode is on, visitors see the site's header and footer
  with a title and the admin's message, or a standard text.
- Admins and editors see the site as usual, with a slim banner across the
  top of every page in a light tint of the selection colour. For admins it
  links to the switch in **Settings → Site**.

## Header and log-in

- A profile circle at the top right of every public page. Logged out: a
  placeholder icon whose menu offers **Log in** (`/login`) and, below it in
  quieter text, the legal notice and privacy policy when they are set, so
  they stay in reach where endless scrolling keeps moving the footer;
  operators can hide it for visitors. Logged in: the profile picture (or initials) and a menu with
  the name, **Upload**, **My albums**, **Settings** and **Log out**.
- On an album the user may change, a gear button left of the share button
  opens the album in the settings.
- After logging in or out, the visitor returns to the page they came from.

## Footer

- The copyright line and the operator's links (imprint, privacy and their own
  links) in one centred row, wrapping only when they don't fit.
- The log-in, password and invitation pages show the footer too, so the legal
  links are there wherever an account is made or used. The invitation form
  says what the account data is used for and links the privacy policy.

## Settings area

- Everything a signed-in user manages, at `/settings`. Same colours and fonts as
  the public site.
- A sidebar on desktop. At the top the user's own sections: Profile, Albums,
  Upload, Trash (by role). Aligned to the bottom of the column: under
  **Administration** the admin sections in three folding groups, **Public
  site** (Site, Appearance, Custom code, Privacy), **Content** (Categories,
  Tags, Import, Redirects) and **System** (Status, Users, Email, Server), then
  the link to the site and the account. Only the group holding the current
  page starts open. The phone menu uses the same groups.
- When the update check is on and a newer release exists, admins see a
  notice above every settings page with the version and a link to its
  release notes: a quiet fill for a normal release, tinted red for a
  security fix.
- **Server** shows the version, address, storage and running workers, and the
  worker limits: a value an environment variable fixes is shown as text and
  names the variable; the others are editable fields.
- **Server** also has the cards **Video encoding** (the encoder, with **Test
  encoder**, which shows the worker's answer below it) and **Updates**.
- **Album:** the title with two buttons, **Album settings** and **Upload
  photos**. Below the metadata line, quieter links: **View on site** and **New
  sub-album**. Photos are square tiles.
- **Bulk editing:** selection with checkboxes, Shift for ranges, Cmd/Ctrl+A for
  all. The hint above the photos names the keys on a computer and tapping and
  dragging on a touch screen. A blue bar shows the count and the actions; a side panel edits the fields
  of all selected photos. Empty fields keep each photo's own value.
- **Upload:** target album, camera time zone and duplicate handling above the
  drop zone. Duplicates are skipped after a check in the browser (the
  default), skipped after the server's check, or added anyway; the browser
  remembers where to check, so a slow computer can leave it to the server.
  The drop zone also accepts pasted files. The queue shows each file's
  capture time, detected HDR and colour space, and a clear status.
- **Settings** are grouped in cards with plain labels and a sentence of
  explanation where a choice has consequences (visibility, metadata, search
  engines). Every settings page has the same shape: cards of one width, then a
  row with the status message and **Save** at its end.
- Messages from the server (why an upload was refused, a device name) are
  shown in the visitor's language.
- **Phone:** selection by tapping and dragging, actions in a bottom bar, editing
  in a bottom sheet.

## Accessibility

- Text contrast at least 4.5:1, including small metadata text.
- Real buttons, links and form labels; icon-only buttons have labels.
- Alt text: description, otherwise title, otherwise the filename unless it looks
  camera-generated, otherwise "Photo N of *album*".
- Motion is limited to short fades and respects `prefers-reduced-motion`.

## Customization

Admins change colours, fonts and layout options in the admin area, and can add
custom CSS. Custom CSS relies on documented CSS variables and class names
(prefixed `ls-`), which are part of the public interface. See the
[theming reference](theming.md).

Leafshutter ships no personal content: site name, logo, intro texts, links and
legal pages (legal notice, privacy policy) come from each operator's settings.
Without them, the footer shows no legal links.
