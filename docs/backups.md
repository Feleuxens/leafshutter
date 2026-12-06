# Back up and restore

At the end of this guide, you have a backup of your instance and know how to
restore it into a fresh one. Restore it once on a spare machine or in a second
folder before you rely on it.

The commands assume the Compose setup from [Install](install.md), in
`/opt/leafshutter`, with the project name `leafshutter`.

## What a backup contains

| What | Where | Why |
|---|---|---|
| The database | Volume `leafshutter_database`, saved with `pg_dump` | Albums, photo details, users, settings |
| Media files | Volume `leafshutter_media` | Originals, and the sizes made from them |
| `.env` and `compose.yaml` | `/opt/leafshutter` | `LEAFSHUTTER_SECRET_KEY`, the database password and your changes to the Compose file |

The media volume also holds the derivatives, the smaller sizes and formats made
from each original. Leafshutter can make them again from the originals (see
[Regenerate photos](regenerate.md)), but their files lie next to the
originals under random names, so back up the whole volume.

The `leafshutter_uploads` volume needs no backup. It holds uploads in progress,
which Leafshutter deletes once it has handled them, or after 24 hours.

## Make a backup

1. Go to the instance's folder and create a folder for this backup:

   ```sh
   cd /opt/leafshutter
   backup=/opt/leafshutter-backups/$(date +%F)
   mkdir -p "$backup"
   ```

2. Write down what the instance contains, to compare after a restore:

   ```sh
   docker compose exec -T postgres psql -U leafshutter -d leafshutter -tAc \
     "SELECT count(*) || ' albums' FROM albums UNION ALL SELECT count(*) || ' photos' FROM media_items"
   ```

   You should see two lines, for example `12 albums` and `840 photos`.

3. Stop everything except the database, so no photo changes during the backup.
   Visitors can't open the site until step 7.

   ```sh
   docker compose stop server worker tusd web
   ```

4. Save the database:

   ```sh
   docker compose exec -T postgres pg_dump -U leafshutter -d leafshutter -Fc > "$backup/leafshutter.dump"
   ```

   The command prints nothing. `ls -l "$backup"` shows `leafshutter.dump`,
   usually under a few megabytes.

5. Save the media files:

   ```sh
   docker run --rm -v leafshutter_media:/media:ro -v "$backup":/backup alpine \
     tar -czf /backup/media.tar.gz -C /media .
   ```

   This takes a while for a large gallery. `media.tar.gz` is about as large as
   all your originals together.

6. Copy the settings:

   ```sh
   cp .env compose.yaml "$backup/"
   ```

7. Start Leafshutter again:

   ```sh
   docker compose up -d --wait
   ```

   The command returns once every service is running again.

Copy the backup folder to another machine or to external storage, for example
with `rsync` or `restic`. A backup on the same disk is lost together with the
disk. The folder contains `.env`, so keep it as private as the server itself.

## Restore into a fresh instance

You need the backup folder and a server with everything
[Install](install.md#what-you-need) lists, including the reverse proxy.

1. Create the instance's folder with the backed-up settings:

   ```sh
   mkdir -p /opt/leafshutter && cd /opt/leafshutter
   backup=/opt/leafshutter-backups/2026-12-05
   cp "$backup/.env" "$backup/compose.yaml" .
   ```

   Use your backup's folder name. `LEAFSHUTTER_VERSION` in `.env` must be the
   version the backup came from, or a newer one.

2. Start only the database:

   ```sh
   docker compose up -d --wait postgres
   ```

   You should see `Container leafshutter-postgres-1 Healthy`.

3. Load the database:

   ```sh
   docker compose exec -T postgres pg_restore -U leafshutter -d leafshutter --no-owner --exit-on-error < "$backup/leafshutter.dump"
   ```

   The command prints nothing when it worked.

4. Create the other containers and volumes without starting them:

   ```sh
   docker compose create
   ```

5. Load the media files:

   ```sh
   docker run --rm -v leafshutter_media:/media -v "$backup":/backup:ro alpine \
     tar -xzf /backup/media.tar.gz -C /media
   ```

6. Start Leafshutter:

   ```sh
   docker compose up -d --wait
   ```

   The `migrate` step runs first. If the version in `.env` is newer than the
   backup, it brings the database up to date.

7. Check the restored instance. Run the command from step 2 of
   [Make a backup](#make-a-backup): it should show the same numbers you wrote
   down. Then log in with your usual account and open a few albums and photos.

## The secret key

`LEAFSHUTTER_SECRET_KEY` in `.env` encrypts the SMTP password stored under
**Settings → Email**, and emails waiting to be sent. Nothing else depends on
it: accounts, passwords, albums and photos stay as they are without it.

If the key is lost, Leafshutter can't read those values anymore. Sending email
fails with
`this value was encrypted with another LEAFSHUTTER_SECRET_KEY (key ID …); enter it again in the admin area`.
To recover:

1. Generate a new key and put it in `.env` as `LEAFSHUTTER_SECRET_KEY`:

   ```sh
   openssl rand -base64 32
   ```

2. Apply it:

   ```sh
   docker compose up -d --wait
   ```

3. Open **Settings → Email**, enter the mail server's password again and
   choose **Save**. Then choose **Send test email** to check it.

Emails that were waiting when the key changed are not sent. Send those invites
or password links again.
