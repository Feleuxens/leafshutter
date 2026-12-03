# Leafshutter brand assets

The Leafshutter mark is a rounded tile with a leaf cut out of it. The midrib
makes the shape read as a leaf, not just a lens.

## Files

| File | Use |
|---|---|
| `leafshutter-icon-dark.svg` | Default icon: dark tile, light leaf |
| `leafshutter-icon-light.svg` | On dark backgrounds |
| `leafshutter-icon-accent.svg` | Amber variant for highlights |
| `leafshutter-icon-mono.svg` | One colour (`currentColor`), leaf transparent; for inline use in CSS-coloured UI |
| `leafshutter-lockup-on-dark.svg`, `leafshutter-lockup-on-light.svg` | Icon with the name; text is outlined, no font needed |
| `favicon.svg` | Browser favicon; switches between light and dark with the system colour mode |
| `favicon.ico`, `favicon-16.png`, `favicon-32.png`, `favicon-48.png` | Favicon fallbacks |
| `apple-touch-icon.png` | iOS home screen (180 × 180, full square; iOS rounds the corners) |
| `icon-192.png`, `icon-512.png`, `icon-maskable-512.png`, `site.webmanifest` | Installable web app |
| `social-preview.png` | GitHub social preview (1280 × 640) |

## Rules

- Keep clear space around the icon of at least a quarter of its width.
- Below 32 px, use `favicon.svg` or the favicon PNGs: they use a thicker midrib
  and a slightly larger leaf so the shape survives.
- Don't rotate, outline or recolour the leaf separately from the tile. Use the
  provided colour variants instead.
- The name is written in lowercase: "leafshutter" in the lockup, "Leafshutter"
  in running text.

These are the project's own assets. A fresh instance uses them as its default
favicon and logo until the operator uploads their own.
