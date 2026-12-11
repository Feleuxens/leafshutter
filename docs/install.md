# Install Leafshutter

At the end of this guide, Leafshutter runs on your server with Docker Compose,
behind your reverse proxy, on your own domain, and your first album with photos
is online.

## What you need

- A Linux server (x86-64) with Docker and the Compose plugin.
- A domain pointing to the server.
- A reverse proxy on the server, such as Caddy, nginx or Traefik.
  [Reverse proxy](reverse-proxy.md) has a complete configuration for each.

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
the SMTP password stored in the database can't be read, and you have to enter
it again under **Settings → Email**.

These are all the settings a new instance needs. The
[configuration reference](configuration.md) lists the others.

## 3. Start Leafshutter

```sh
docker compose up -d --wait
```

The first start downloads the images and prepares the database. When the
command returns, `docker compose ps` should list `postgres`, `server`,
`worker`, `web` and `tusd` as running, all but `tusd` as `healthy`.
`migrate` has run once and exited; that's expected.

## 4. Put the reverse proxy in front

Leafshutter listens on `127.0.0.1` only. Add the configuration for your proxy
from [Reverse proxy](reverse-proxy.md), with your domain, and reload the
proxy as described there.

Open `https://photos.example.com`. You should see **Set up Leafshutter**.

## 5. Create your owner account

```sh
docker compose exec server leafshutter create-owner
```

Answer the questions for name, username, email address and password. You
should see `Created the owner account …`. Reload the page: it now shows your
gallery, still empty.

## 6. Upload your first photos

1. Open `https://photos.example.com/login` and log in with your username or
   email address and your password.
2. Open **Settings → Upload**. Under **Target album**, choose
   **+ New album …**.
3. Enter a **Title** and choose the **Visibility**. **Private** keeps the album
   hidden until you change it in the album settings. **Public** lists it on the
   site, and visitors see each photo as soon as it is processed. Choose
   **Create album**.
4. Drop photos on the page, or choose **Choose files** or **Choose folder**.

Each file shows **Uploading**, then **Processing**, then **Done**. If the
connection drops, the upload continues where it stopped. When the files are
done, open the start page: a public album appears there with its photos.

## Send email (optional)

At the end of this step, Leafshutter sends invites and links for forgotten
passwords by email. Without it, everything works too: the settings pages show
these links, and you pass them on yourself.

1. Make sure `LEAFSHUTTER_PUBLIC_URL` is set in `.env` (step 2). Links in
   emails point there.
2. Open **Settings → Email**. Enter your mail server's
   **Server**, **Port**, **Encryption**, **User name** and **Password**, and
   the **Sender** address your mail server allows, for example
   `Photos <photos@example.com>`. Choose **Save**.
3. Choose **Send test email**. You should see `Sent to …`, and the email should
   arrive in your inbox. If it fails, the page shows the mail server's answer,
   for example a wrong password or a sender it doesn't allow.

From now on, the sign-in page offers **Forgot your password?**, and invites
can go straight to an email address.

## Set a password from the command line

If nobody can log in anymore, for example because you forgot the owner's
password and email isn't set up, set a new one from the server:

```sh
docker compose exec server leafshutter reset-password your-username
```

Enter the new password twice. You should see `Set a new password for …`.
Every session of the account ends, so log in again with the new password.

If the account also lost its passkeys and authenticator app (a lost phone,
no recovery codes), add `--remove-second-factors`:

```sh
docker compose exec server leafshutter reset-password your-username --remove-second-factors
```

You should also see `Removed the account's passkeys, authenticator app and
recovery codes.` Log in with the new password and add a second step again
under **Settings → Profile**, card **Two-step sign-in**. Where the site
requires a second step for admins, the sign-in asks for it right away.

## Hardware video encoding

At the end of this section, the worker encodes videos with your server's
graphics hardware: several times faster than software, with less CPU.
Without it, everything works too, just slower.

| Your graphics | Encoder to choose |
|---|---|
| Intel Core 11th generation and later, Intel N-series (such as the N100), Intel Arc | **Intel Quick Sync**, or **VAAPI** |
| Intel Core 6th to 10th generation | **VAAPI** (Quick Sync needs an 11th generation Core or later) |
| AMD Radeon | **VAAPI** |
| NVIDIA GeForce, Quadro or Tesla | **NVIDIA NVENC** |

1. Check that the host sees the graphics device.

   Intel and AMD:

   ```sh
   ls -l /dev/dri
   ```

   You should see `renderD128`. For NVIDIA, install the driver and the
   [NVIDIA Container Toolkit](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html),
   then run `nvidia-smi`. It should list your graphics card.

2. Open `compose.yaml` and find the `worker` section. Remove the `#` in front
   of the lines for your graphics.

   Intel and AMD:

   ```yaml
     worker:
       # … the existing lines …
       devices: [/dev/dri:/dev/dri]
   ```

   NVIDIA:

   ```yaml
     worker:
       # … the existing lines …
       deploy:
         resources:
           reservations:
             devices:
               - {driver: nvidia, count: 1, capabilities: [gpu, video]}
   ```

3. Recreate the worker:

   ```sh
   docker compose up -d --wait worker
   ```

4. Open **Settings → Server**, card **Video encoding**. Choose your
   **Encoder** and choose **Test encoder**. A worker encodes a two-second
   clip with it. You should see `… works: H.264 and HEVC Main 10 (for HDR)
   were encoded.`

   If you see `… doesn't work` instead, the message says why. A message
   about a device that can't be opened means step 2 is missing or the host
   has no such device. On Intel, try **VAAPI** if **Intel Quick Sync**
   fails, or the other way round. A message that Quick Sync needs an 11th
   generation Core means your processor is older: choose **VAAPI**.

5. Choose **Save**. New videos, and videos you
   [regenerate](regenerate.md), are encoded with the hardware.

If hardware encoding fails during a job, for example after a driver update,
that video is encoded in software and the worker log says why:

```sh
docker compose logs worker | grep "hardware encoding failed"
```

Hardware encoders give slightly lower quality per bit than software, so
Leafshutter lets them use a 25 % higher bitrate. To fix the encoder for the
server instead of in the settings, set `LEAFSHUTTER_VIDEO_ENCODER` (see the
[configuration reference](configuration.md#limits)).

## Keep it running

- [Back up and restore](backups.md): what to save and how to get it back.
- [Update Leafshutter](updates.md): move to a new release, and go back if it
  fails.
- [Maintenance mode](maintenance-mode.md): show visitors a short notice while
  you work on the site.
- [Configuration reference](configuration.md): every environment variable.
