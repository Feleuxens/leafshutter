# Update Leafshutter

At the end of this guide, your instance runs a newer release, and you have a
backup to go back to if the update goes wrong.

The commands assume the Compose setup from [Install](install.md), in
`/opt/leafshutter`.

## Hear about new releases

Leafshutter can check once a day whether a newer release exists. Open
**Settings → Server**, card **Updates**, tick **Check for new Leafshutter
versions once a day** and choose **Save**. The worker then asks
`api.github.com` for the release list. The request carries nothing about your
site; GitHub sees your server's IP address. The check is off until you turn
it on.

When a newer release is out, every settings page shows admins a notice with
its version and a link to its release notes. A release that fixes security
issues gets a red notice: update soon.

## Read the release notes

Each release is listed on
[GitHub Releases](https://github.com/Feleuxens/leafshutter/releases). Read the
notes of every release between your version and the new one, and look for
changes that need something from you:

- a new or renamed variable in `.env`;
- a change to `compose.yaml`;
- a renamed or removed CSS variable or class name, if you use custom CSS (see
  the [theming reference](theming.md)).

The notes say what to do for each of them. If you skip a release, follow the
steps of the skipped one too.

Your current version is `LEAFSHUTTER_VERSION` in `.env`. If it is a line such
as `0.1` or `latest`, `docker compose images` shows what you run.

## Update

1. Make a backup as described in [Back up and restore](backups.md). An update
   may change the database, and only a backup takes you back.

2. Set the new version in `.env`, for example:

   ```sh
   LEAFSHUTTER_VERSION=0.2.0
   ```

   [Releases](releases.md#images-and-tags) explains the other tags you can use.

3. If the release notes mention a change to `compose.yaml`, download the file of
   the new release and compare it with yours:

   ```sh
   curl -fsSL -o compose.yaml.new https://raw.githubusercontent.com/Feleuxens/leafshutter/v0.2.0/deploy/compose.yaml
   diff compose.yaml compose.yaml.new
   ```

   Carry over your own changes, such as extra variables, into
   `compose.yaml.new`, then replace the old file with it:

   ```sh
   mv compose.yaml.new compose.yaml
   ```

4. Download the new images and restart:

   ```sh
   docker compose pull
   docker compose up -d --wait
   ```

   Before the server starts, the `migrate` step updates the database. The
   command returns once every service runs.

5. Check the update:

   ```sh
   docker compose ps
   docker compose logs migrate
   ```

   `docker compose ps` should list `postgres`, `server`, `worker` and `web` as
   `healthy` and `tusd` as running. The last line of the `migrate` log should
   contain `database is up to date`. Then open the site and a few photos.

## If the update fails

First read what went wrong:

```sh
docker compose logs migrate server worker
```

To go back, set the previous version in `.env` and start it:

```sh
docker compose up -d --wait
```

If the new release didn't change the database, the old version starts and you
are done. If it did, `migrate` stops with
`migration … was previously applied but is missing in the resolved migrations`,
and the server doesn't start: an older version can't use a database that a
newer one has updated. Restore the backup from step 1 then:

1. Check that the backup folder contains `leafshutter.dump`,
   `media.tar.gz`, `.env` and `compose.yaml`.

2. Remove the containers and volumes of the failed update:

   ```sh
   docker compose down --volumes
   ```

   This deletes the database and all media files of this instance, including
   photos uploaded after the backup. Only run it once you have checked the
   backup in the step before.

3. Follow [Restore into a fresh instance](backups.md#restore-into-a-fresh-instance)
   from step 1, with the backup from before the update.

Then report the problem on
[GitHub Issues](https://github.com/Feleuxens/leafshutter/issues), with the log
output from above. Remove addresses, names and anything else private from the
log first.
