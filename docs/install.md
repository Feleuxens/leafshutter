# Install Leafshutter

At the end of this guide, Leafshutter runs on your server with Docker Compose,
behind your reverse proxy, on your own domain, and you are signed in as the
owner.

You need:

- a Linux server (x86-64) with Docker and the Compose plugin;
- a domain pointing to the server;
- a reverse proxy on the server. This guide uses Caddy, which gets TLS
  certificates by itself. Snippets for nginx and Traefik are in
  `deploy/proxy/`.

## 1. Get the Compose file

```sh
mkdir -p /opt/leafshutter && cd /opt/leafshutter
curl -fsSLO https://raw.githubusercontent.com/Feleuxens/leafshutter/main/deploy/compose.yaml
curl -fsSL -o .env https://raw.githubusercontent.com/Feleuxens/leafshutter/main/deploy/.env.example
```

You should see `compose.yaml` and `.env` in `/opt/leafshutter`.

## 2. Fill in the settings

Generate the three secrets:

```sh
echo "POSTGRES_PASSWORD=$(openssl rand -hex 24)"
echo "LEAFSHUTTER_SECRET_KEY=$(openssl rand -base64 32)"
echo "LEAFSHUTTER_HOOK_SECRET=$(openssl rand -hex 32)"
```

Copy each line into `.env`, replacing the empty line with the same name. Set
`LEAFSHUTTER_VERSION` to the release you want, for example `0.1.0`; the tags
are explained in [Releases](releases.md). Set `LEAFSHUTTER_PUBLIC_URL` to the
address visitors open, for example `https://photos.example.com`: link
previews in messengers and canonical URLs use it, and photos name it as their
copyright address unless you set another in the site settings.

Keep a copy of `.env` with your backups. Without `LEAFSHUTTER_SECRET_KEY`,
secret settings stored in the database can't be read; you would have to enter
them again in the admin area.

## 3. Start Leafshutter

```sh
docker compose up -d --wait
```

The first start downloads the images and prepares the database. When the
command returns, `docker compose ps` should list `postgres`, `server`,
`worker`, `web` and `tusd` as running, all but `tusd` as `healthy`.
`migrate` has run once and exited; that's expected.

## 4. Put the reverse proxy in front

Leafshutter listens on `127.0.0.1` only: the web app on port 4321, the API on
8080 and uploads on 1080. Add the site to your Caddyfile, with your domain
instead of `photos.example.com`:

```caddyfile
photos.example.com {
	respond /api/internal/* 404
	reverse_proxy /api/* 127.0.0.1:8080
	reverse_proxy /media/* 127.0.0.1:8080
	reverse_proxy /upload/* 127.0.0.1:1080 {
		flush_interval -1
	}
	reverse_proxy 127.0.0.1:4321
}
```

The same block is in `deploy/proxy/Caddyfile`. Reload Caddy:

```sh
sudo systemctl reload caddy
```

Open `https://photos.example.com`. You should see **Set up Leafshutter**.

## 5. Create your owner account

```sh
docker compose exec server leafshutter create-owner
```

Answer the questions for name, username, email address and password. You
should see `Created the owner account …`. Reload the page: it now shows your
(still empty) gallery. Sign in at `https://photos.example.com/admin`.

## Send email (optional)

At the end of this step, Leafshutter sends invites and links for forgotten
passwords by email. Without it, everything works too: the admin area shows
these links, and you pass them on yourself.

1. Make sure `LEAFSHUTTER_PUBLIC_URL` is set in `.env` (step 2). Links in
   emails point there.
2. In the admin area, open **Settings → Email**. Enter your mail server's
   **Server**, **Port**, **Encryption**, **User name** and **Password**, and
   the **Sender** address your mail server allows, for example
   `Photos <photos@example.com>`. Choose **Save**.
3. Choose **Send test email**. You should see `Sent to …`, and the email should
   arrive in your inbox. If it fails, the page shows the mail server's answer,
   for example a wrong password or a sender it doesn't allow.

From now on, the sign-in page offers **Forgot your password?**, and invites
can go straight to an email address.

## Set a password from the command line

If nobody can sign in anymore, for example because you forgot the owner's
password and email isn't set up, set a new one from the server:

```sh
docker compose exec server leafshutter reset-password your-username
```

Enter the new password twice. You should see `Set a new password for …`.
Every session of the account ends, so sign in again with the new password.

## Update

Set the new version in `.env`, then:

```sh
docker compose pull
docker compose up -d --wait
```

Migrations run before the server starts. Your photos and the database are in
the Docker volumes `leafshutter_media`, `leafshutter_uploads` and
`leafshutter_database`; `docker compose down` keeps them. Only
`docker compose down --volumes` deletes them, together with all your photos.

## Hardware video encoding

The worker section of `compose.yaml` contains commented-out lines for Intel
(`/dev/dri`) and NVIDIA graphics. Enable them once video encoding uses
hardware, to encode videos faster with less CPU.
