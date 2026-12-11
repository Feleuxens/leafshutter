# Theming reference

With this reference you can restyle Leafshutter with your own CSS: change
colours, fonts and spacing through CSS variables, and adjust single parts of
the page through their class names. The variables and class names below are a
public interface. They stay stable between releases; renaming or removing one
is noted in the release notes as a breaking change.

The page is complete on purpose: you can give it to an AI assistant together
with what you want to change, and paste the CSS it writes into the settings.

## Add your CSS

1. Sign in as an admin and open **Settings → Custom code**.
2. Paste your CSS into the card **Custom CSS**.
3. Choose **Save**.
4. Open the start page in a new tab. You should see your changes; public
   pages use them from the next page view.

Your CSS loads after the theme's own styles, so a rule with the same
selector replaces the theme's. Palettes and fonts from **Settings →
Appearance** apply first; custom CSS goes on top of them.

The settings area, sign-in, invitations, password resets and the pages
where visitors type an album's password or a removal request never load
custom CSS. If a rule hides something you need, you can still open
**Settings → Custom code** and fix or delete it.

### Fonts and images from other servers

Every page's Content Security Policy allows fonts, stylesheets and images
only from the site itself. A `url()` or `@import` that points to another
server (a web font service, a CDN, an image host) is blocked by the
visitor's browser, and the browser console shows a
`Content-Security-Policy` error for it.

- Upload a font under **Settings → Appearance → Your own font** and use it
  by its name.
- If you need a file from another server, add that server to the list
  **Other servers** on the same settings page, under **Fonts**,
  **Stylesheets** or **Images**. Visitors' browsers then send their IP
  address to it, and the privacy settings say so.

## Colour mode

The site follows the visitor's system setting: light by default, dark when the
system asks for it. Override a colour for both modes by setting it on `:root`,
or for one mode inside `@media (prefers-color-scheme: dark)`.

## Variables

### Colours

| Variable | Light | Dark | Used for |
|---|---|---|---|
| `--bg` | `#f6f6f4` | `#0d0d0e` | Page background |
| `--surface` | `#ffffff` | `#141415` | Panels, sheets, inputs |
| `--surface-2` | `#ececea` | `#1f1f21` | Secondary buttons, chips, choices, selected navigation |
| `--border` | `#e2e2e0` | `#242426` | Outlines of form fields and table rules |
| `--text` | `#141414` | `#ededed` | Body text; filled buttons and the selected chip use it as background |
| `--text-muted` | `#5e5e5e` | `#a8a8a8` | Metadata, secondary text |
| `--accent-select` | `#1d5fd6` | `#4c8dff` | Selection in the admin area, focus rings |
| `--badge-hdr` | `#8a5a00` | `#ffd27a` | HDR badge |
| `--danger` | `#b42318` | `#ff9b9b` | Destructive actions |

Text on photos is the same in both modes:

| Variable | Value | Used for |
|---|---|---|
| `--on-photo` | `#ffffff` | Titles over photos |
| `--on-photo-muted` | white at 72 % | Metadata over photos |
| `--on-photo-gradient` | dark gradient, bottom to top | Behind text over photos |
| `--badge-on-photo-bg` | near-black at 72 % | Badges over photos |
| `--badge-hdr-on-photo` | `#ffd27a` | HDR badge over photos |

Keep text contrast at 4.5:1 or more when you change colours, including the
small metadata text.

### Type

| Variable | Default | Used for |
|---|---|---|
| `--font-sans` | Inter | Interface and text |
| `--font-mono` | IBM Plex Mono | Metadata lines, badges, breadcrumbs |
| `--font-heading` | The text font | Page, album and photo titles, the site name |
| `--text-xs` | 12 px | Metadata lines |
| `--text-sm` | 14 px | Navigation, buttons, chips |
| `--text-base` | 16 px | Body text and inputs |
| `--text-cover` | 16 px | Album titles on covers |
| `--text-page-title` | 28–56 px, by screen width | Page titles |
| `--tracking-meta` | `0` | Letter spacing of metadata lines |
| `--tracking-title` | `-0.025em` | Letter spacing of titles |

Inputs never go below 16 px, so phones don't zoom in on focus.

### Shape, spacing and motion

| Variable | Default | Used for |
|---|---|---|
| `--radius-media` | `2px` | Photos and album tiles |
| `--radius-pill` | `999px` | Buttons and chips |
| `--radius-badge` | `3px` | Badges |
| `--space-1` … `--space-8` | 4, 8, 12, 16, 24, 32, 48, 64 px | Spacing |
| `--gap-grid` | `4px` | Gaps between photos |
| `--page-padding` | 16–24 px | Space at the page edges |
| `--page-width` | `90rem` | Widest content width |
| `--touch` | `44px` | Smallest touch target |
| `--duration`, `--ease` | `160ms`, ease-out | The short fades the interface uses |

## Class names

Every public class starts with `ls-`.

| Class | Element |
|---|---|
| `.ls-page` | A content column with the page padding and width |
| `.ls-page-title` | A page's main heading |
| `.ls-header`, `.ls-site-name`, `.ls-nav`, `.ls-nav-links`, `.ls-nav-link`, `.ls-nav-search` | The header: site name or logo, navigation and its links, search |
| `.ls-menu`, `.ls-menu-panel`, `.ls-menu-link` | The navigation menu on narrow screens |
| `.ls-footer`, `.ls-footer-inner`, `.ls-footer-links`, `.ls-footer-link` | The footer, its content column, its links and each link |
| `.ls-link-icon`, `.ls-link-icon--brand` | The icon of a link in the header, the footer or on a profile; a platform logo rather than a line icon. Icons take the link's text colour |
| `.ls-link--icon-only` | A link that shows only its icon; its label is the `aria-label` and the tooltip |
| `.ls-footer-snippet` | The footer snippet from **Settings → Custom code**, when one is set |
| `.ls-button` | A button or a link shaped like one |
| `.ls-button--primary`, `--secondary`, `--ghost`, `--danger`, `--on-photo`, `--icon` | Button styles |
| `.ls-chips`, `.ls-chips--scroll`, `.ls-chip`, `.ls-chip--tag` | Filter chips and tags |
| `.ls-badge`, `.ls-badge--hdr`, `.ls-badge--video`, `.ls-badge--on-photo` | HDR and video badges |
| `.ls-meta`, `.ls-meta--on-photo` | A metadata line |
| `.ls-breadcrumb` | The path to the current page |
| `.ls-on-photo` | Text over a photo, on its gradient |
| `.ls-icon` | Line icons |
| `.ls-visually-hidden` | Text for screen readers only; keep it hidden |
| `.ls-toast` | The short message after copying a link |
| `.ls-form`, `.ls-form-error`, `.ls-field`, `.ls-field-label`, `.ls-field-hint`, `.ls-field-value` | Forms on public pages (album password, removal request) and their fields |

States use attributes rather than extra classes: the current navigation link
has `aria-current="page"`, the selected filter chip `aria-current="true"` or
`aria-pressed="true"`, and disabled buttons `disabled` or
`aria-disabled="true"`.

### Site identity

| Class | Element |
|---|---|
| `.ls-site-logo` | The uploaded logo in the header |
| `.ls-site-subtitle` | The line under the site name |
| `.ls-intro`, `.ls-intro-label`, `.ls-intro-heading`, `.ls-intro-text` | The start page's intro |

### Start page and album page

| Class | Element |
|---|---|
| `.ls-banner`, `.ls-banner-title`, `.ls-banner-button` | The newest album, large |
| `.ls-overview` | The start page |
| `.ls-banner-cover`, `.ls-banner-text` | The banner's photo and its text |
| `.ls-album-grid`, `.ls-album-tile`, `.ls-album-tile-title` | Square album tiles |
| `.ls-album-tile-cover`, `.ls-album-tile-text`, `.ls-album-tile--below` | A tile's photo and text, when titles are below the photos (layout option **Album titles**) |
| `.ls-album` | An album page |
| `.ls-download`, `.ls-download-menu`, `.ls-download-option`, `.ls-download-error` | The download button of an album or photo, its menu, its choices and its error message |
| `.ls-album-head`, `.ls-album-description`, `.ls-album-actions` | The album page's title area |
| `.ls-album-cta` | The album's call-to-action button, among the actions |
| `.ls-maintenance`, `.ls-maintenance-message` | The maintenance page visitors see while maintenance mode is on, and its message |
| `.ls-maintenance-banner` | The banner at the top of every page for admins and editors while maintenance mode is on |
| `.ls-password`, `.ls-password-form` | The page that asks for an album's password, and its form |
| `.ls-photo-removal` | The link to the removal request form, in the photo view's details |
| `.ls-removal-page`, `.ls-removal-figure`, `.ls-removal-form` | The removal request page: the photo asked about and the form |
| `.ls-category-filter` | The row of category chips on the start page and on category pages |
| `.ls-sort-filter` | The chips for newest or most viewed albums on the start page, while visitors see view counts |
| `.ls-category` | A category page (`/c/{slug}`) or tag page (`/t/{slug}`), with the album page's title area and grid classes |
| `.ls-search`, `.ls-search-form`, `.ls-search-input`, `.ls-search-section`, `.ls-section-title` | The search page (`/search`): the field, and the albums and photos found |
| `.ls-header-end` | The right end of the header: links, search and the profile circle |
| `.ls-profile`, `.ls-profile-button`, `.ls-profile-menu` | The profile circle and its menu |
| `.ls-profile-initials`, `.ls-profile-who` | The first letter in the circle without a picture, and the name at the top of the menu |
| `.ls-profile-legal`, `.ls-profile-legal--first` | The legal notice and privacy policy in a visitor's profile menu; the first of them |
| `.ls-picture` | A photo's frame; `--ls-ratio` holds the photo's own shape, which a frame can replace with its own `aspect-ratio` |
| `.ls-photo-grid`, `.ls-photo-tile` | The album's photos in justified rows; `--row` sets the row height |
| `.ls-photo-masonry`, `.ls-photo-grid[data-layout='masonry']` | The album's photos in masonry columns (layout option **Photos in albums**); `--cols` is the column count |
| `.ls-picture` | A photo with its blurred placeholder behind it |
| `.ls-load-more` | The line that loads more albums or photos |
| `.ls-pager`, `.ls-pager-step` | Page numbers, when the layout uses pages instead of endless scrolling; the previous and next steps |
| `.ls-empty` | The message on an empty start page and on 404 pages |
| `.ls-empty-line` | A one-line message in an empty list, such as a search without results |
| `.ls-removal-sent` | The confirmation after a removal request was sent |
| `.ls-check`, `.ls-check-box`, `.ls-check-spinner`, `.ls-check-status` | The page that checks a visitor is not a program, before larger images load |

### Pages

| Class | Element |
|---|---|
| `.ls-text-page` | A page from **Settings → Pages** at `/p/{slug}`, such as a legal notice; its title is `.ls-page-title` |
| `.ls-prose` | The page's text: headings (`h2` to `h6`), paragraphs, lists, quotes, code, tables and links |

### Profile page

| Class | Element |
|---|---|
| `.ls-profile`, `.ls-profile-head`, `.ls-profile-text`, `.ls-profile-bio` | A person's profile page at `/u/{username}` |
| `.ls-profile-links`, `.ls-profile-link` | The list of the person's links under the bio, and each link in it |
| `.ls-avatar`, `.ls-avatar--large` | A profile picture, or the name's first letter without one |

### Photo view

| Class | Element |
|---|---|
| `.ls-photo-overlay` | The photo opened over the album |
| `.ls-photo-page` | A photo opened at its own address, as a page |
| `.ls-photo-view`, `.ls-photo-stage`, `.ls-photo-frame`, `.ls-photo-picture` | The layout: photo area, frame and the photo itself |
| `.ls-photo-loading` | The photo view while the next photo loads |
| `.ls-photo-bar`, `.ls-photo-position`, `.ls-photo-tools` | The bar at the top: close, position and the buttons on the right |
| `.ls-photo-arrow`, `.ls-photo-arrow--previous`, `.ls-photo-arrow--next` | The arrows to the previous and next photo |
| `.ls-photo-handle`, `.ls-photo-sheet-tools`, `.ls-photo-more` | On phones: the bottom sheet's handle, its buttons, and the part that opens when it is pulled up |
| `.ls-photo-description` | The photo's description |
| `.ls-photo-full`, `.ls-full`, `.ls-full-frame`, `.ls-full-close`, `.ls-full-loading` | The button for the full-resolution view, and that view: its frame, close button and loading state |
| `.ls-photo-trash` | The button that moves the photo to the trash, shown to the album's owner and admins |
| `.ls-photo-info`, `.ls-photo-title`, `.ls-photo-meta`, `.ls-photo-copyright` | The info panel; on phones a bottom sheet |
| `.ls-photo-category` | The photo's category, a chip that leads to its page |
| `.ls-photo-tags` | The photo's tags, chips (`.ls-chip--tag`) that lead to their pages |
| `.ls-photo-counts` | The photo's views, downloads and shares, where the album shows them |
| `.ls-video`, `.ls-video-play`, `.ls-video-element`, `.ls-video-quality`, `.ls-video-note` | A video: its poster with the play button, the player, the quality menu, and notes such as "still being prepared" |

## Example

A warmer dark mode with a serif for titles, square buttons and wider gaps
between photos:

```css
@media (prefers-color-scheme: dark) {
  :root {
    --bg: #12100e;
    --surface: #1a1714;
    --surface-2: #26211c;
    --border: #2e2822;
    --text: #efe8df;
    --text-muted: #b3a999;
  }
}

:root {
  --radius-pill: 4px;
  --gap-grid: 8px;
}

.ls-page-title {
  font-family: Georgia, 'Times New Roman', serif;
  font-weight: 400;
}
```

Another example: album titles in small capitals, a thin line under the
header, and no counts in the photo view:

```css
.ls-album-tile-title {
  font-variant: small-caps;
  letter-spacing: 0.04em;
}

.ls-header {
  border-bottom: 1px solid var(--border);
}

.ls-photo-counts {
  display: none;
}
```

Select elements by the class names above. Labels such as `aria-label`
follow the visitor's language, so a rule that selects them applies to one
language only.
