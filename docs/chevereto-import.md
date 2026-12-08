# Import from Chevereto

At the end of this guide your Chevereto albums, photos and videos are in
Leafshutter: albums with their titles, descriptions and nesting, photos and
videos with their titles and descriptions, and every original file unchanged.
You run it under **Settings → Import**: a check shows what the import would
bring over and what stands in its way, then you start the import and follow
it there. The worker does the work, so it keeps going when you close the
browser, and you can pause, resume and stop it. Chevereto itself is only ever
read.

## What you need

- A running Leafshutter with an owner account. Everything is imported for the
  owner unless you name other users (see [More than one user](#more-than-one-user)).
- Chevereto's `images` folder, readable on the machine that runs Leafshutter.
- Chevereto's database, reachable from Leafshutter's containers.
- A database user for Chevereto's database that may read it. The import
  makes its connection read-only either way, but a user with `SELECT` only is
  the safer choice:

  ```sql
  CREATE USER 'leafshutter'@'%' IDENTIFIED BY 'choose-a-password';
  GRANT SELECT ON chevereto.* TO 'leafshutter'@'%';
  ```

- Chevereto storing its uploads in **date folders**, the default: files lie
  in `images/YYYY/MM/DD/`. Chevereto can be configured to store them
  differently; the import supports date folders only, and the dry run tells
  you if your instance uses anything else.

## Set up the worker

The worker reads Chevereto, so it needs the database address and the image
folder.

1. Next to Leafshutter's `compose.yaml`, create `compose.override.yaml` with
   the worker's extra settings. Replace `/srv/chevereto/images` with where
   Chevereto's `images` folder lies on this machine, and `db.example` with an
   address of Chevereto's database that a container can reach:

   ```yaml
   services:
     worker:
       environment:
         LEAFSHUTTER_CHEVERETO_DATABASE_URL: mysql://leafshutter:choose-a-password@db.example:3306/chevereto
         LEAFSHUTTER_CHEVERETO_IMAGES: /chevereto
       volumes:
         - /srv/chevereto/images:/chevereto:ro
   ```

   If Chevereto's tables don't start with `chv_`, also set
   `LEAFSHUTTER_CHEVERETO_TABLE_PREFIX` to their prefix.

2. Restart the worker with the new settings:

   ```sh
   docker compose up -d worker
   ```

   You should see `Container leafshutter-worker-1 Started`.

## Check

1. Back up Leafshutter, as [Back up and restore](backups.md) describes. An
   import adds albums and files; if you don't like the result, restoring the
   backup is the way back.

2. Open **Settings → Import** and choose **Check Chevereto**. After a few
   seconds the state changes to **Ready to import** or **Problems found**, and
   the **Check report** shows what the worker found:

   ```
   Users:  1
   Albums: 53
     private_but_link       7  becomes unlisted
     public                46  becomes public
   Photos: 2682 (22 in no album, 2103 public, 557 unlisted)
   Videos: 3 (3 unlisted)
   Files:  2685 of 2685 found and supported
   Categories: 5, brought over

   Problems
     None.
   ```

3. If the state is **Problems found**, fix what the report lists under
   **Problems**, then choose **Check Chevereto** again:

   - **file missing:** the file isn't where Chevereto's database says. Check
     the folder you mounted at `/chevereto`: it must hold the year folders
     (`2025`, `2026`, …).
   - **not supported:** the file is of a type Leafshutter doesn't accept, such
     as a camera RAW file. [Supported formats](formats.md) lists what works.
     Convert it in Chevereto or remove it there.
   - **not in the date folders:** the file is stored with another storage
     mode or on an external storage. Move it to date folders in Chevereto
     first.

   If the state is **Failed**, the error names what's missing: the database
   setting, the image folder, a wrong user name or password, a database the
   user may not read, or a wrong table prefix.

## Import

1. Choose **Start import**. The worker copies each original into Leafshutter
   and processes it like an upload: sizes for photos, a poster and streams for
   videos. Albums appear on the site as their photos are ready.

2. Follow it on the same page. The statistics show the time so far, an
   estimate of the time left, how many files are copied and processed, the
   time spent on photos and on videos, and the average time per photo. With
   many files, the import takes hours: each photo takes several seconds to
   process.

3. When the state is **Finished**, send the new links listed under
   **Unlisted albums and their new links** to the people who had the old
   ones. Old links to unlisted albums never lead to the new album: Chevereto's
   links are short codes anyone can guess, and Leafshutter's unlisted links
   must stay secret.

While it runs:

- **Pause** stops copying and holds the processing of imported files. Jobs
  already running finish first; uploads keep being processed. **Resume**
  continues where it stopped.
- **Stop** ends copying for good. Files already copied stay and are processed.
- **Files left out** lists files that were skipped or failed, with the
  reason. To try them again, choose **Check Chevereto** and start a new
  import.

You can import again at any time, for example after uploading more photos to
Chevereto: check, then start. Albums and files that are already in
Leafshutter are skipped; only new ones are added.

### Check from the command line

The same check runs on the command line, without the settings page:

```sh
docker compose run --rm --no-deps -v /srv/chevereto/images:/chevereto:ro server \
  import-chevereto --dry-run \
  --chevereto-database 'mysql://leafshutter:choose-a-password@db.example:3306/chevereto' \
  --chevereto-images /chevereto
```

It prints the check report and changes nothing.

### Old album links

Old album links (`/album/43n`) show the "page not found" page with a note
that the link is from an earlier version of the site and to get in touch for
the new link; it links your legal notice when one is set in **Settings →
Site**.

To keep an old link working, add it under **Settings → Redirects**: paste the
old link and choose the album it should lead to. Visitors follow it only while
they may open that album: a public album opens for everyone, a private one
only for signed-in users with access, and an unlisted one never.

### More than one user

Every album and file goes to Leafshutter's owner unless you say otherwise. To
give a Chevereto user's albums to someone else, create their Leafshutter
account first, then add `LEAFSHUTTER_CHEVERETO_USERS` to the worker's
settings in `compose.override.yaml`:

```yaml
LEAFSHUTTER_CHEVERETO_USERS: anna=anna,ben=ben.mueller
```

The name before `=` is the Chevereto username, the one after it the
Leafshutter username. Restart the worker afterwards.

## How Chevereto's data maps to Leafshutter

| Chevereto | Leafshutter |
|---|---|
| Public album | Public album |
| Album private but with link (`private_but_link`) | Unlisted album |
| Private album | Private album |
| Album with a password, or with custom sharing | Private album; the report lists it |
| Album title, description, parent album, creation date | The same |
| Album cover (`album_cover_id`) | The same photo or video as cover, when it was imported into that album. A cover you choose in Leafshutter afterwards stays when the import runs again |
| Image (`image_type` 1) | Photo |
| Video (`image_type` 2) | Video |
| Category (name, URL key, description) | Category with the same name in every UI language, the URL key as address, and the description |
| A photo's category | An album's default category is the one most of its photos have; photos with another keep theirs as their own, and photos without one get "No category" |
| Tags | Not brought over (they come in a later version) |
| Likes, views, followers, NSFW flags, expiry dates | Not brought over |
| Chevereto's thumbnails and medium sizes (`.th`, `.md`, `.fr` files) | Not brought over; Leafshutter makes its own sizes from the originals |
| Title, description and file name of a photo or video | The same |
| Upload time | Capture time when the file has none of its own |
| Photo or video in no album | Private album "Not in an album" |
| Chevereto ID | Remembered, so a second run skips what it imported: for albums in a table of their own (`imported_albums`), for photos and videos as their external ID `chevereto:<id>` |
| Album link (`/album/<code>`) | 404 with a note; redirects added by hand under **Settings → Redirects** |

## Reference: Chevereto's database and files

As observed in Chevereto **4.5.9** on MariaDB 11.3, with the default table
prefix `chv_`. Leafshutter learns this layout from a running instance, never
from Chevereto's source code.

### Tables and columns the import reads

| Table | Columns |
|---|---|
| `chv_settings` | `setting_name`, `setting_value`: `upload_storage_mode` (`datefolder`), `upload_image_path` (`images`) |
| `chv_users` | `user_id`, `user_username`, `user_name`, `user_is_private` |
| `chv_albums` | `album_id`, `album_user_id`, `album_parent_id`, `album_name`, `album_description`, `album_privacy` (`public`, `password`, `private`, `private_but_link`, `custom`), `album_password`, `album_date_gmt`, `album_cover_id` (read only where the table has it) |
| `chv_images` | `image_id`, `image_user_id`, `image_album_id`, `image_name`, `image_extension`, `image_original_filename`, `image_title`, `image_description`, `image_date` (local time), `image_date_gmt`, `image_size`, `image_width`, `image_height`, `image_duration` (seconds), `image_type` (1 image, 2 video), `image_storage_mode`, `image_storage_id`, `image_nsfw`, `image_expiration_date_gmt`, `image_is_approved`, `image_category_id` |
| `chv_categories` | `category_id`, `category_name`, `category_url_key`, `category_description` |
| `chv_tags`, `chv_tags_files` | counted only (`tag_file_file_id`) |

Videos are rows of `chv_images` too, told apart by `image_type`.

### From a row to its file

With the storage mode `datefolder` and no external storage
(`image_storage_id` empty), an original lies at:

```
<images>/<YYYY>/<MM>/<DD>/<image_name>.<image_extension>
```

The date is the **local** upload time, `image_date`, not `image_date_gmt`: on
the inspected instance, all 30 uploads whose two dates fall on different days
lie in the folder of the local date. `image_name` is the stored name; when an
upload's name was taken, Chevereto adds random characters to it, while
`image_original_filename` keeps the name as uploaded. Next to each original
lie Chevereto's own sizes (`<name>.th.<ext>`, `<name>.md.<ext>`, and for
videos a frame, `<name>.fr.jpeg`), which the import ignores.

### Album URLs

Album pages are at `/album/<code>`, for example `/album/43n`. The code stands
for the album's ID, but isn't the ID in plain digits: on the inspected
instance, album 3 is `qT`, album 50 `czQ` and album 64 `ZH4`. Neither the
database nor the settings say how the codes are made, so the import doesn't
create redirects itself; admins add the old links worth keeping under
**Settings → Redirects**. Only album links are carried over: links to single
images, direct image files and profiles are not.
