# Reverse proxy

At the end of this guide, your reverse proxy serves Leafshutter on your domain
over HTTPS, uploads of any size go through and continue after an interruption,
and Leafshutter sees each visitor's own address.

Leafshutter doesn't include a proxy. The Compose file publishes its ports on
`127.0.0.1` only, so the proxy runs on the same server. Pick the section for
the proxy you already use: [Caddy](#caddy), [nginx](#nginx) or
[Traefik](#traefik). Each snippet uses `photos.example.com`; replace it with
your domain.

## What the proxy has to do

The proxy sends each request to one of three services, by path:

| Path | Goes to | Port on `127.0.0.1` |
|---|---|---|
| `/api/internal/` | Nowhere: the proxy answers 404 or 403 | |
| `/api/`, `/media/` | The API server | 8080 |
| `/upload/` | tusd, which receives uploads | 1080 |
| Everything else | The web app | 4321 |

`/api/internal/` is where tusd reports finished uploads to the server, inside
Docker. Requests from outside never need it, so the proxy blocks it.

All three snippets also:

- accept uploads of any size. Leafshutter checks the size of each file itself.
- pass upload data and media files through without collecting them first, so an
  interrupted upload can continue and video seeking starts at once.
- keep the original `Host` and scheme, or send them as `X-Forwarded-Host` and
  `X-Forwarded-Proto`. tusd builds the upload addresses it returns from them.
  With the wrong host, the browser sends the rest of each upload to another
  address and the upload fails.
- send the visitor's address in `X-Forwarded-For`. See
  [Trusted proxies](#trusted-proxies).

If you changed `LEAFSHUTTER_SERVER_PORT`, `LEAFSHUTTER_TUSD_PORT` or
`LEAFSHUTTER_WEB_PORT` in `.env`, use your ports in the snippet.

## Caddy

Caddy gets the TLS certificate for your domain by itself. Add this block to
your Caddyfile (usually `/etc/caddy/Caddyfile`):

```caddyfile
photos.example.com {
	# Upload notifications come from tusd inside Docker, never from outside.
	respond /api/internal/* 404

	reverse_proxy /api/* 127.0.0.1:8080
	reverse_proxy /media/* 127.0.0.1:8080

	# Responses are sent on at once, so the browser sees upload progress.
	reverse_proxy /upload/* 127.0.0.1:1080 {
		flush_interval -1
	}

	reverse_proxy 127.0.0.1:4321
}
```

Caddy passes `Host` and `X-Forwarded-For` on and sets no size limit, so the
block needs nothing else. Check the file and reload Caddy:

```sh
caddy validate --config /etc/caddy/Caddyfile
sudo systemctl reload caddy
```

You should see `Valid configuration`, and the reload prints nothing. Continue
with [Check the setup](#check-the-setup).

## nginx

This block expects a certificate for your domain, for example from certbot.
Save it as `/etc/nginx/conf.d/leafshutter.conf` and replace the certificate
paths with yours:

```nginx
server {
    listen 443 ssl;
    listen [::]:443 ssl;
    http2 on;
    server_name photos.example.com;

    ssl_certificate     /etc/letsencrypt/live/photos.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/photos.example.com/privkey.pem;

    proxy_http_version 1.1;
    # $http_host keeps the port, if the address has one.
    proxy_set_header Host              $http_host;
    proxy_set_header X-Forwarded-Host  $http_host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;

    # Upload notifications come from tusd inside Docker, never from outside.
    location /api/internal/ {
        return 404;
    }

    location /api/ {
        proxy_pass http://127.0.0.1:8080;
    }

    # Photos and video segments are sent on as they arrive.
    location /media/ {
        proxy_buffering off;
        proxy_pass http://127.0.0.1:8080;
    }

    # Uploads of any size, passed to tusd without buffering.
    location /upload/ {
        client_max_body_size 0;
        proxy_request_buffering off;
        proxy_buffering off;
        proxy_read_timeout 300s;
        proxy_pass http://127.0.0.1:1080;
    }

    location / {
        proxy_pass http://127.0.0.1:4321;
    }
}

server {
    listen 80;
    listen [::]:80;
    server_name photos.example.com;
    return 301 https://$host$request_uri;
}
```

Check the configuration and reload nginx:

```sh
sudo nginx -t
sudo systemctl reload nginx
```

You should see `syntax is ok` and `test is successful`. Continue with
[Check the setup](#check-the-setup).

## Traefik

This configuration is for Traefik running directly on the server, with the
file provider. It assumes an entry point named `websecure` on port 443 and a
certificate resolver named `letsencrypt`; use the names from your static
configuration. Save it as `/etc/traefik/dynamic/leafshutter.yml`:

```yaml
http:
  routers:
    # Upload notifications come from tusd inside Docker, never from outside:
    # the allow list below matches no real client, so this answers 403.
    leafshutter-internal:
      rule: Host(`photos.example.com`) && PathPrefix(`/api/internal/`)
      entryPoints: [websecure]
      service: noop@internal
      middlewares: [leafshutter-blocked]
      priority: 40
      tls:
        certResolver: letsencrypt
    leafshutter-api:
      rule: Host(`photos.example.com`) && (PathPrefix(`/api/`) || PathPrefix(`/media/`))
      entryPoints: [websecure]
      service: leafshutter-server
      priority: 30
      tls:
        certResolver: letsencrypt
    leafshutter-upload:
      rule: Host(`photos.example.com`) && PathPrefix(`/upload/`)
      entryPoints: [websecure]
      service: leafshutter-tusd
      priority: 20
      tls:
        certResolver: letsencrypt
    leafshutter-web:
      rule: Host(`photos.example.com`)
      entryPoints: [websecure]
      service: leafshutter-web
      priority: 10
      tls:
        certResolver: letsencrypt

  middlewares:
    leafshutter-blocked:
      ipAllowList:
        sourceRange: ["127.0.0.2/32"]

  services:
    leafshutter-server:
      loadBalancer:
        servers:
          - url: http://127.0.0.1:8080
    leafshutter-tusd:
      loadBalancer:
        responseForwarding:
          flushInterval: 100ms
        servers:
          - url: http://127.0.0.1:1080
    leafshutter-web:
      loadBalancer:
        servers:
          - url: http://127.0.0.1:4321
```

Point the file provider at the folder in your static configuration, if it
isn't already:

```yaml
providers:
  file:
    directory: /etc/traefik/dynamic
    watch: true
```

With `watch: true`, Traefik picks up the file without a restart. Traefik passes
`Host` and `X-Forwarded-For` on and streams request bodies by default.

If Traefik runs in a Docker container, `127.0.0.1` is the container itself, not
the server. Replace `127.0.0.1` with the server's address on the Docker bridge
(usually `172.17.0.1`), and publish Leafshutter's ports on that address in
`compose.yaml`.

## Check the setup

Run these from any computer, with your domain:

```sh
curl -s https://photos.example.com/api/health
curl -s -o /dev/null -w "%{http_code}\n" https://photos.example.com/api/internal/tusd
```

The first command should print `{"status":"ok"}`. The second should print
`404` (Caddy and nginx) or `403` (Traefik); any other answer means the
internal path is open, so check the block for `/api/internal/` again.

Then open `https://photos.example.com` in a browser. Before the owner account
exists you should see **Set up Leafshutter**, afterwards the start page.

To check uploads, upload a few photos under **Settings → Upload**. While one is
uploading, turn off the network for a moment and turn it back on: the upload
continues where it stopped.

## Trusted proxies

Every request reaches Leafshutter from the proxy, so on its own the server
would see the proxy's address for every visitor. The proxy names the visitor in
the `X-Forwarded-For` header, but anyone can send that header. Leafshutter
believes it only for requests from the addresses in
`LEAFSHUTTER_TRUSTED_PROXIES`.

The Compose file sets it to Docker's private networks
(`10.0.0.0/8,172.16.0.0/12,192.168.0.0/16`). With the proxy on the same server,
requests from it and from the web app come from those networks, so you don't
need to change anything. Change it only if you publish Leafshutter's ports on
an address other than `127.0.0.1`: then list exactly the addresses of your
proxies and keep the Docker networks for the web app.

What goes wrong when it is wrong:

- If the proxy's address is missing, every visitor counts as the proxy. The
  sign-in limit allows 20 attempts per address in 15 minutes, so a few people
  mistyping their password lock everyone out, and they see
  `Too many attempts. Wait 15 minutes, then try again.`
  The counters also see one visitor instead of many: views from people with
  the same browser count once per 30 minutes, so **Settings → Status** shows
  far too few visits.
- If the list contains addresses that aren't your proxies while Leafshutter's
  ports can be reached from outside, anyone can send their own
  `X-Forwarded-For` header and get around the sign-in limit.

The variable is described with the others in the
[configuration reference](configuration.md#network-and-proxies).

## Move from an old Chevereto domain

If your gallery used to run on another domain, send that domain to the new one
and keep the path, so bookmarks and shared links arrive at Leafshutter:

```caddyfile
old-photos.example.com {
	redir https://photos.example.com{uri} permanent
}
```

```nginx
server {
    listen 443 ssl;
    listen [::]:443 ssl;
    server_name old-photos.example.com;

    ssl_certificate     /etc/letsencrypt/live/old-photos.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/old-photos.example.com/privkey.pem;

    return 301 https://photos.example.com$request_uri;
}
```

Leafshutter can't import from Chevereto yet, so for now old album and photo
paths end on Leafshutter's 404 page. Add the redirect once your albums are in
Leafshutter. Keep the old domain's DNS record and certificate for as long as
you want old links to work.
