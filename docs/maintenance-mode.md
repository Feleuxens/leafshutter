# Maintenance mode

At the end of this guide, visitors see a short notice instead of your site
while you work on it, for example during an import, and you switch the site
back on when you are done.

While maintenance mode is on:

- Visitors, and signed-in users with the viewer role, see a page with your
  message. It answers with status 503 and `Retry-After`, so search engines
  treat the outage as temporary and keep your pages indexed.
- Signed-in admins and editors see the site as usual, with a banner at the
  top that says maintenance mode is on.
- Signing in, invitations, password resets, the API for signed-in users and
  API tokens, and the health checks keep working.

## Switch it on in the settings

1. Open **Settings → Site**. The first card is **Maintenance mode**.
2. Optional: under **Message**, write what visitors should read, for each
   language. Leave a language empty to show the standard text, which you see
   greyed out in the field.
3. Tick **Show visitors the maintenance page** and choose **Save**.

You should see `Maintenance mode is on. Visitors now see the maintenance
page.`, and a banner at the top of every page. To check what visitors see,
open the site in a private browser window.

To switch it off, untick **Show visitors the maintenance page** and choose
**Save**, or choose **Switch it off** in the banner. Visitors see the site
again at once.

## Switch it on from the command line

On the server, in the folder with `compose.yaml`:

```sh
docker compose exec server leafshutter maintenance on
```

You should see `Maintenance mode is on.` Visitors see the maintenance page
within a few seconds. The message is the one saved in the settings.

To switch it off:

```sh
docker compose exec server leafshutter maintenance off
```

You should see `Maintenance mode is off.`
