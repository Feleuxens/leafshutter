# Use the API from a script

At the end of this guide you have an API token and know how to call the
Leafshutter API with it from a script or tool, for example to list your
albums, create one, or upload photos.

A token acts for you: it can do what your account can, limited to the scopes
you choose. Anyone who has it can use it, so keep it like a password.

## Create a token

1. Sign in and open **Settings → Profile**.
2. Under **API tokens**, enter a **Name** that says what the token is for,
   such as `Upload script on the laptop`.
3. Choose the **Scopes** the tool needs, and nothing more:

   | Scope | What it allows |
   |---|---|
   | `albums:read` | See albums, photos and videos you may see, and search |
   | `albums:write` | Create, edit, move and delete albums, photos and videos you may change, and share albums |
   | `media:upload` | Upload photos and videos into albums you may add to |

4. Optionally choose when it **Expires**. The token stops working at the
   end of that day.
5. Choose **Create token**.

You should see **Your new token**, a value that starts with `lsh_`. Copy it
now: it isn't shown again. Leafshutter keeps only a hash of it.

## Call the API

Send the token in the `Authorization` header. Requests with a token need no
CSRF token and skip the bot check. Replace `photos.example.com` with your
site's address and `lsh_…` with your token:

```sh
curl -H "Authorization: Bearer lsh_…" https://photos.example.com/api/v1/admin/albums
```

You should see a JSON list of your albums. With a token that has
`albums:write`, create an album:

```sh
curl -X POST \
  -H "Authorization: Bearer lsh_…" \
  -H "Content-Type: application/json" \
  -d '{"title": "Stadtlauf 2026"}' \
  https://photos.example.com/api/v1/albums
```

You should see the new album as JSON. Its `id` is what other routes take.

Every route and the scopes it accepts are in the OpenAPI description, at
`openapi/openapi.json` in the repository: the `token` entry under each
route's `security` lists them. Routes without such an entry don't accept
tokens, for example the account, token and admin settings routes.

## Upload photos

Uploads use the [tus protocol](https://tus.io), so a dropped connection
resumes instead of starting over. Use any tus client with the endpoint
`https://photos.example.com/upload/`, the header
`Authorization: Bearer lsh_…` and this upload metadata:

| Key | Value |
|---|---|
| `album` | The album's `id` |
| `filename` | The file's name, such as `IMG_1234.jpg` |
| `filetype` | Its media type, such as `image/jpeg` (optional) |

The token needs the scope `media:upload`. When an upload finishes, the
worker processes the file like one uploaded in the browser.

## When something doesn't work

- **`401` with `unauthorized`:** the token is wrong, revoked or expired, or
  your account was deactivated. Check the list under **Settings → Profile →
  API tokens**; create a new token if needed.
- **`403` with `insufficient_scope`:** the token lacks a scope the route
  needs; `params.scopes` names it. Routes that accept no tokens answer the
  same way. Create a token with the right scopes.
- **`403` with `forbidden` or `404`:** your account may not do this, for
  example change another user's album. A token never has more rights than
  its user.

## Revoke a token

Under **Settings → Profile → API tokens**, choose **Revoke** next to the
token. Tools that use it stop working at once. Each token shows when it was
last used, so you can find the ones nobody needs.
