[![CI](https://github.com/Feleuxens/leafshutter/actions/workflows/ci.yml/badge.svg)](https://github.com/Feleuxens/leafshutter/actions/workflows/ci.yml)

# Leafshutter

A self-hosted photo portfolio: one photographer, or a small invited group,
publishes albums of photos and videos. HDR photos stay HDR, colours stay
accurate, and visitors see only the metadata you choose.

## Get started

Follow [Install Leafshutter](docs/install.md) to run it with Docker Compose
behind your reverse proxy and sign in as the owner.

## Features

**Photos**

- Upload JPEG, PNG, WebP, AVIF, HEIC/HEIF and TIFF files. Uploads are
  resumable, so a dropped connection doesn't start them over.
- HDR photos stay HDR: Apple gain maps, Ultra HDR, ISO 21496-1, PQ and HLG
  images are delivered as gain-map JPEGs to HDR displays, with a tone-mapped
  version for everyone else.
- Colour spaces are kept: a Display P3 photo stays P3 in every size.
- Originals are never re-encoded. Every other size is generated from them and
  can be regenerated at any time.
- Copyright details from the site settings travel with every photo.

**Videos**

- Upload MP4, MOV, MKV and WebM videos. They stream in every browser and
  adapt to the visitor's connection, from 720p up to 4K. Encoding can use
  Intel Quick Sync, VAAPI or NVIDIA NVENC to run faster.
- HDR videos from iPhones and cameras play in HDR on HDR displays, and
  tone-mapped in SDR everywhere else, so they keep their brightness and
  colours.

**Albums and sharing**

- Nest albums in sub-albums, choose a cover and a sort order.
- Make an album public, unlisted (reachable only by its secret link) or
  private (only for signed-in users you share it with). An album is never
  more visible than the album it sits in.
- Album and photo URLs stay readable, and renamed albums redirect to their new
  address.
- Share private albums with invited users, as viewers or as editors who
  add and edit photos.
- Let visitors download photos, or a whole album as one ZIP file, at web
  size or full resolution, always without the metadata you hide.
- Deleted albums go to the trash first, so you can restore them.

**Privacy**

- Choose which metadata visitors see, for the whole site and per album.
  Camera, lens and exposure are shown by default; location, serial numbers
  and software stay private unless you allow them.
- Remove location, serial numbers, software or everything else from your
  originals for good, when uploading or later, without touching the image
  or its HDR data.
- Public pages make no requests to other sites: fonts, scripts and styles
  come from your own server.
- See how often albums and photos are viewed, downloaded and shared, counted
  without cookies or stored addresses. You decide whether visitors see the
  numbers.

**Your site**

- Set your own site name, logo, colours and fonts, including your own WOFF2
  files.
- Public profile pages for users with public albums.
- Show your newest albums as tiles on your own website, or follow them
  in a feed reader.
- Interface in English and German.

**Accounts**

- Invite-only accounts with four roles: owner, admin, editor (manages their
  own albums) and viewer (sees private albums shared with them).
- Invitations and password resets by email through your own SMTP server.

Leafshutter is a portfolio, not a social network: there is no open
registration, no comments, likes or followers. [Decisions](docs/decisions.md)
explains why.

## Guides

| I want to…                                    | Read                                              |
| --------------------------------------------- | ------------------------------------------------- |
| Install Leafshutter with Docker Compose       | [Install Leafshutter](docs/install.md)            |
| Set up Caddy, nginx or Traefik in front of it | [Reverse proxy](docs/reverse-proxy.md)            |
| Look up an environment variable               | [Configuration reference](docs/configuration.md)  |
| Check which photo and video files work        | [Supported formats](docs/formats.md)              |
| Move my photos over from Chevereto            | [Import from Chevereto](docs/chevereto-import.md) |
| Back up my photos and restore them            | [Back up and restore](docs/backups.md)            |
| Download everything I put into Leafshutter    | [Export your data](docs/data-export.md)           |
| Move to a new release, or go back             | [Update Leafshutter](docs/updates.md)             |
| Apply new sizes or copyright to old photos    | [Regenerate photos](docs/regenerate.md)           |
| Show visitors a notice while I work on it     | [Maintenance mode](docs/maintenance-mode.md)      |
| Choose an image tag or publish a release      | [Releases](docs/releases.md)                      |
| Change the look with custom CSS               | [Theming reference](docs/theming.md)              |
| Show my newest albums on my own website       | [Show your albums on your website](docs/feeds.md) |
| Call the API from a script or tool            | [Use the API from a script](docs/api-tokens.md)   |
| Run Leafshutter from source and contribute    | [Development](docs/development.md)                |

## Reference

- [Architecture](docs/architecture.md)
- [Privacy and security](docs/privacy-security.md)
- [Design](docs/design.md)
- [Decisions](docs/decisions.md)
