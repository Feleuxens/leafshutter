# Regenerate photos

At the end of this guide, the photos and videos you already uploaded use
your current settings for sizes, quality, HDR and copyright. You also know
how to repair files that went missing from storage.

Leafshutter makes every size of a photo from its original when the photo is
uploaded. Changing a setting later applies to new uploads only, until you
regenerate the existing ones. Regenerating never changes the originals.

## Regenerate from the settings

You need the role Admin or Owner.

- **The whole site:** open **Settings → Status** and choose **Regenerate all
  photos** under **Regenerate photos**.
- **One album and the albums in it:** open the album, choose **Album
  settings**, and choose **Regenerate this album**.
- **Single photos:** open the album, select the photos, and choose
  **Regenerate** in the bar above them.

You should see **Queued … photos and videos.** The worker then makes every
file again, after new uploads, so a large run never holds up uploading.
**Settings → Status** shows how many are done. Visitors keep seeing the
current files until the new ones are ready; then the files' addresses
change, so browsers and caches load the new ones.

Videos also get new renditions. Encoding takes a while per video, so
regenerating many videos can take hours. The old renditions play meanwhile.
HDR videos uploaded before Leafshutter made HDR renditions get them this
way; until then, they play in SDR everywhere.

## Regenerate from the command line

The same runs start with `leafshutter regenerate`. Name what to regenerate
with exactly one of `--all`, `--album` (the album's slug, as in
`/a/stadtlauf-2026`, or its ID) and `--photo` (the photo's ID, the last part
of its address):

```sh
docker compose run --rm --no-deps server regenerate --album stadtlauf-2026
```

You should see `Queued 120 photos and videos for regeneration.` The worker
makes them as above. A photo that already waits to be regenerated isn't
queued twice.

## Repair missing files

If files were lost from the media folder (originals excepted), regenerate
the affected album or the whole site. Everything is made again from the
originals. Lost originals can't be made again; restore them from your
backup, see [Back up and restore](backups.md).

## When something doesn't work

- **The progress stops moving:** check that the worker runs (`docker compose
  ps` lists `worker` as `healthy`). Regeneration jobs wait behind every
  other job, including video encodes.
- **"… failed" next to a run:** some photos couldn't be made, for example
  because their original is missing. **Settings → Status** lists the failed
  jobs with their error; retry them there once the cause is fixed.
