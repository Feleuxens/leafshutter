# Export your data

At the end of this guide you have one ZIP file with everything you put into
Leafshutter: your albums with the original files, a JSON file per album with
its texts and settings, your photos without an album, and your account. You
can keep it as a backup, move to another instance, or read it with any
program that opens ZIP and JSON files.

## Start an export

1. Sign in and open **Settings → Profile**.
2. In the card **Export your data**, choose **Start export**.

   You should see **Preparing the export…** with a progress bar. You can
   leave the page; the export continues in the background. Large libraries
   take a while, because every original is copied into the file.

3. When it is ready, the card shows **Ready**, the number of photos and
   videos and the file size. If email is set up on your instance, you also
   get an email with a link to this page.
4. Choose **Download export**.

The download works for 7 days. After that, the export is deleted, and you
start a new one when you need it. Starting a new export replaces the
previous one.

Only you and the instance's admins can download your export.

## Export someone else's data

Admins can export the data of any user, for example when someone leaves and
asks for their photos.

1. Open **Settings → Users**.
2. In the user's row, choose **Export data**.

   A card **Data export of …** opens below the list.

3. Choose **Start export**. When it is ready, you get the email, and the card
   offers **Download export**. The user sees the same export in their profile.

## What the file contains

```
account.json
avatar.webp
albums/
  Stadtlauf 2026/
    album.json
    IMG_0412.jpg
    IMG_0413.jpg
    Finish/
      album.json
      IMG_0520.heic
without-album/
  album.json
  IMG_0001.jpg
```

- **`albums/`** holds a folder per album, named after its title. An album
  inside another album is a folder inside that album's folder. Two folders
  or files with the same name get a number, such as `IMG_0001 (2).jpg`.
- Each photo and video is the **original file** as it is stored: as
  uploaded, or as it was after you replaced it or removed metadata from it.
  No derivatives are included.
- **`without-album/`** holds your photos and videos that are in no album.
  It is left out when there are none.
- **`account.json`** holds your account, and **`avatar.webp`** your profile
  picture, if you have one.

Albums and photos in the trash are not exported. Photos you uploaded into
someone else's album belong to that album's owner and are in their export.

Nothing in the file lets anyone sign in or open your albums: passwords,
album passwords, unlisted links, the secret parts of media addresses, API
tokens and second-factor secrets are never exported.

## The JSON format

Every JSON file starts with the format's name and version:

```json
{
  "format": "leafshutter-export",
  "version": 1
}
```

Version 1 is described below. Later versions may add fields; a version that
removes or renames a field gets a new number. Times are in UTC, written as
in `2026-10-18T09:00:00Z`. Fields without a value are `null`.

### album.json

| Field | Meaning |
|---|---|
| `album` | The album; `null` in `without-album/` |
| `items` | Its photos and videos, in the album's order |

`album`:

| Field | Meaning |
|---|---|
| `id` | The album's ID, as in the API |
| `parent` | The ID of the album it is in; `null` at the top |
| `slug` | The last part of its address, `/a/{slug}` |
| `title`, `description` | As written |
| `visibility` | Its own level: `public`, `unlisted` or `private` |
| `effective_visibility` | The level visitors get, after the albums it is in |
| `password` | `true` when it has a password; the password itself is not exported |
| `event_date` | `YYYY-MM-DD` |
| `time_zone` | Time zone for capture times without an offset, such as `Europe/Berlin`; `null`: the site's |
| `sort_order` | `capture_asc`, `capture_desc` or `manual`; `null`: the site's default |
| `downloads` | `off`, `web` or `full`; `null`: the site's default |
| `metadata_shown` | The metadata fields visitors see; `null`: as the album it is in, or the site's default |
| `search_engines` | Whether search engines may show it; `null`: the site's default |
| `cover` | The ID of the cover photo; `null`: the first photo |
| `default_category` | The category of photos without their own: `slug` and `names` per language |
| `copyright` | `creator`, `notice` and `usage_terms` |
| `button_label`, `button_url` | The album's button; empty when not set |
| `seo_title`, `seo_description` | Texts for search results and link previews; empty when not set |
| `created_at`, `updated_at` | When it was made and last changed |

Each entry of `items`:

| Field | Meaning |
|---|---|
| `id` | The photo's ID, as in its address |
| `file` | The original's file name in this folder |
| `kind` | `image` or `video` |
| `title`, `description`, `alt_text` | As written |
| `original_filename` | The file name it was uploaded with |
| `sha256` | SHA-256 of the original, in hexadecimal, to check the file |
| `captured_at` | When it was taken, in UTC |
| `capture_offset_minutes` | The time zone's offset from UTC when it was taken |
| `capture_time_source` | Where the capture time came from: `exif`, `xmp`, `video`, `file_modified` or `manual` |
| `capture_shift_seconds` | Seconds added to the capture time by hand; already part of `captured_at` |
| `tags` | Tag names, camera and lens tags included |
| `category` | Its category, `slug` and `names` per language |
| `category_choice` | `own`: chosen for this photo; `none`: no category; `album`: the album's default |
| `hidden` | Hidden from visitors after a removal request |
| `copyright` | `creator`, `notice` and `usage_terms` set on this photo |
| `created_at` | When it was uploaded |

### account.json

| Field | Meaning |
|---|---|
| `exported_at` | When the export was made |
| `account` | `username`, `display_name`, `email`, `role`, `bio`, `links`, `website`, `deactivated`, `created_at`, `last_seen_at` |
| `account.links` | The links on your profile, in order: `url`, `label` (empty when the profile shows the address), `icon` (`null` without one) and `icon_only` |
| `account.website` | The first `https://` or `http://` address in `links`, or `null`. Exports made before profiles had several links have only this field |
| `avatar` | The profile picture's file name next to `account.json`; `null` without one |
| `sessions` | Signed-in devices: `user_agent`, `created_at`, `last_used_at`, `expires_at` |
| `api_tokens` | `name`, `hint` (the token's first characters), `scopes`, `created_at`, `expires_at`, `last_used_at` |
| `second_factors` | `authenticator_app` (when it was set up, or `null`), `passkeys` (`name`, `created_at`, `last_used_at`) and `recovery_codes_left` |
| `shares_given` | Your private albums shared with others: `album` (ID), `album_title`, `username`, `role`, `created_at` |
| `shares_received` | Other people's albums shared with you, with the owner's `username` |
| `removal_requests` | Requests to remove one of your photos: `photo`, `album`, `status`, `created_at`, `closed_at` |

Removal requests leave out the name, contact details and message of the
person who asked: they are that person's data, not yours.

## When something doesn't work

- **The card shows "The export failed":** start it again. If it fails
  again, an admin finds the reason under **Settings → Status**, in the list
  of failed jobs (**Data export**). A common reason is a full disk: the
  export needs about as much free space as your originals take up.
- **No email arrived:** email is optional. Without a mail server under
  **Settings → Email**, or without `LEAFSHUTTER_PUBLIC_URL`, no email is
  sent; the profile shows the export when it is ready.
- **The download says "not found":** the export expired after 7 days, or a
  photo in it was deleted permanently, which deletes the export too. Start a
  new one.
