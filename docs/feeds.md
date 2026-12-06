# Show your albums on your website

At the end of this guide your own website shows your newest albums as
tiles, each with its cover, title, date and a link to the album. You also
know the addresses of the Atom feed for feed readers and of the JSON feed
for your own scripts.

The tiles, the Atom feed and the JSON feed all hold the same albums: the
albums of your start page, newest first. Albums behind a password,
unlisted albums and private albums never appear, and neither do albums
inside other albums. Covers are the small sizes that visitors can load
without the bot check, so the tiles work on any page.

## Before you start

Set `LEAFSHUTTER_PUBLIC_URL` in your `.env` to the address visitors open,
as described in [Install Leafshutter](install.md). The tiles work without
it, but the JSON feed then gives paths such as `/a/race` instead of full
addresses.

## Allow your website

Your website loads the albums from your Leafshutter site in the visitor's
browser. Browsers allow that only for websites that Leafshutter names, so
add yours first.

1. Open **Settings → Site** and go to the card **Show albums on other
   websites**.
2. Under **Websites that may show your albums**, enter your website's
   address, for example `https://www.example.com`. Put each website on its
   own line. Enter `https://example.com` and `https://www.example.com`
   separately if your site opens under both.
3. Choose **Save**.

You should see `Saved. The websites listed can show your albums now.`

## Add the tiles to a page

1. In the same card, choose the **Number of albums**, and a **Category** if
   the tiles should show only albums with photos of one category.
2. Next to **Embed snippet**, choose **Copy**. The snippet looks like this:

   ```html
   <div data-leafshutter-albums data-limit="6"></div>
   <script src="https://photos.example.com/embed.js" async></script>
   ```

3. Paste it into the HTML of your page, where the tiles should appear.
4. Open the page in your browser.

You should see the albums as tiles in a grid. Titles use your page's font
and text colour, and the date and counts follow the page's language
(`<html lang="de">` shows them in German).

If the space stays empty, open the browser's developer console. A message
starting with `Leafshutter: cannot show the albums` names the website the
page runs on: add exactly that address under **Websites that may show your
albums** and reload the page.

To show tiles in several places, add another `<div data-leafshutter-albums>`
with its own `data-limit` or `data-category`. One `<script>` line per page
is enough.

### Change how the tiles look

The tiles sit in their own shadow root, so your page's styles don't change
them by accident. Set these CSS variables on the `div` to adjust them:

| Variable | Default | What it changes |
|---|---|---|
| `--ls-embed-tile-width` | `220px` | Narrowest tile; the grid fits as many as the space allows |
| `--ls-embed-gap` | `16px` | Space between tiles |
| `--ls-embed-aspect-ratio` | `1` | Shape of the covers, for example `3 / 2` |
| `--ls-embed-radius` | `4px` | Rounded corners of the covers |
| `--ls-embed-placeholder` | a light grey | Colour shown while a cover loads, and for albums without one |

For example:

```html
<div
  data-leafshutter-albums
  data-limit="4"
  style="--ls-embed-tile-width: 300px; --ls-embed-aspect-ratio: 3 / 2"
></div>
```

The grid itself is exposed as the part `grid`, so
`[data-leafshutter-albums]::part(grid)` reaches it from your own CSS. These
variables and the part name stay stable between releases; a change is
noted in the release notes.

## Subscribe in a feed reader

Feed readers need no entry under **Websites that may show your albums**.

- Give your reader your site's address, for example
  `https://photos.example.com`. Every public page names the Atom feed, so
  most readers find it on their own.
- Or copy the address next to **Atom feed** in the card:
  `https://photos.example.com/feed.atom`. It shows the newest 12 albums;
  add `?limit=` (1 to 50) and `?category=` with a category's address name,
  for example `/feed.atom?limit=20&category=running`.

Each entry has the album's title, description, cover and the number of
photos and videos.

## Use the JSON feed in your own scripts

The JSON feed is at `/api/v1/feeds/albums` and takes the same `limit` and
`category` as the Atom feed:

```sh
curl "https://photos.example.com/api/v1/feeds/albums?limit=2"
```

You should see something like this:

```json
{
  "title": "Photos",
  "url": "https://photos.example.com",
  "albums": [
    {
      "id": "stadtlauf-2026",
      "title": "Stadtlauf 2026",
      "description": "",
      "url": "https://photos.example.com/a/stadtlauf-2026",
      "date": "2026-05-01",
      "updated_at": "2026-05-02T18:20:00Z",
      "photo_count": 214,
      "video_count": 3,
      "cover": {
        "url": "https://photos.example.com/media/…/preview.jpeg",
        "width": 800,
        "height": 533,
        "placeholder": "…",
        "sources": [
          { "url": "https://photos.example.com/media/…/400.avif", "format": "avif", "width": 400 }
        ]
      }
    }
  ]
}
```

- `date` is the album's date, or the day it was created when it has none.
- `cover.url` is a JPEG of the preview size (800 pixels on the long edge by
  default). `cover.sources` lists the smaller sizes in every format, for a
  `srcset`. `cover` is `null` until the album's cover is processed.
- `placeholder` is a [ThumbHash](https://evanw.github.io/thumbhash/) to show
  a blurred preview while the cover loads.

Requests from a server, such as `curl` or a static site generator, always
work. Requests from scripts in a browser work only on the websites listed
under **Websites that may show your albums**. Answers may be cached for five
minutes, so a new album can take that long to appear.
