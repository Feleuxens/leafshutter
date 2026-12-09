# Supported formats

This page lists the photo and video files you can upload, and what
Leafshutter makes from each of them. Use it to check whether a file will
work before you upload it, and what visitors will get.

Leafshutter recognizes a file by its content, not by its name. The original
is always kept as you uploaded it; everything listed under "What visitors
get" is made from it and can be made again at any time.

## Photos

Every photo gets web versions in each configured size that isn't larger than
the original (by default 400, 800, 1600, 2400 and 3200 pixels on the long
edge), in AVIF, WebP and JPEG. It also gets one JPEG preview for link
previews and a tiny blurred placeholder that shows while the photo loads.

| You upload | Recognized as | What visitors get | Notes |
|---|---|---|---|
| JPEG, PNG, WebP, AVIF, HEIC/HEIF, TIFF | SDR photo | Web versions in AVIF, WebP and JPEG | sRGB and Display P3 stay as they are. Adobe RGB, ProPhoto and other wide gamuts become Display P3. Photos without a colour profile are treated as sRGB. |
| JPEG or HEIC with an Apple gain map (iPhone, Photomator) | HDR photo | The SDR web versions, plus an HDR gain-map JPEG in every size | The gain map is converted to the ISO 21496-1 format that browsers read. The SDR versions come from the photo's own SDR image. |
| JPEG with an Ultra HDR or ISO 21496-1 gain map | HDR photo | The SDR web versions, plus an HDR gain-map JPEG in every size | The gain map is kept as it is. |
| HEIC or AVIF with PQ or HLG and no gain map | HDR photo | Tone-mapped SDR web versions, plus an HDR gain-map JPEG in every size | libultrahdr tone-maps the SDR image and computes the gain map. |
| Other HDR encodings, such as an HDR PNG or a gain map inside AVIF | SDR photo | Web versions in AVIF, WebP and JPEG | No HDR version. |
| Camera RAW (CR2, CR3, DNG, NEF, ARW, ORF, RW2, RAF, X3F and others), SVG | Not accepted | — | The upload is refused with a message. Export RAW files as JPEG, HEIC or TIFF first. |

HDR displays get the gain-map JPEG; every other display gets the SDR
versions. To send everyone the SDR versions, turn off **Settings → Site →
Show HDR photos in HDR on HDR displays**. For single photos, select them in
the album and choose **Always in SDR**.

Albums can offer downloads (album settings, **Downloads**):

| Download | What visitors get |
|---|---|
| Original | Your file as uploaded, with the metadata the album hides removed. Not for MKV and WebM videos. |
| JPEG, full size | HEIC and HEIF photos only: a full-size JPEG, with a gain map for HDR photos. |
| Web size | Photos: the largest web version as a JPEG; HDR photos with a brighter SDR image and a gain map. Videos: the largest rendition up to 1080p as one MP4. |

Downloads are made when a visitor first asks for one, and kept. The
full-size JPEG of HEIC photos, the web size of HDR photos and photo originals
take the most work, so visitors wait longest for them. To have them ready before
anyone asks, go to **Settings → Server → Downloads** and choose one of these:

- **Right after upload**: made as soon as a photo is processed, and when an
  album starts offering downloads. Uploads of many photos take longer to
  finish.
- **Every night**: made once a night, at the time you set, in the site's time
  zone. Until then, new photos are made on request.

Files made ahead take disk space like a second copy of each photo, and only
albums that offer a download get it made.

Photos larger than the largest web version also get a full-resolution version
(AVIF and JPEG, plus a gain-map JPEG for HDR photos) that the photo view loads
when a visitor asks for it, in albums that allow full-resolution downloads.
Photos uploaded before this get it when their web versions are made again.

## Removing metadata

You can remove the location, serial numbers, software or everything except
camera, exposure, capture time and copyright from your originals, when you
upload them or later. This works for every photo format above and for MP4,
M4V and MOV videos. The image itself, its colour profile and its HDR gain map
stay exactly as they were.

Some JPEGs with an ISO 21496-1 gain map announce it in a way exiftool can't
keep. Removing everything from them, and the **Original** download, fail
instead of showing the photo in SDR. Removing location, serial numbers or
software still works. Visitors who choose such a download see that it can't
be prepared; the failed job appears in the admin overview.

MKV and WebM videos can't be changed: removing fails with a message that
says so, and the file stays as it was. Upload them without removing metadata, or convert them to MP4
first.

## Videos

Every video gets a poster: one frame, one second in by default, which shows in
the album grid. Editors can choose another moment in the album's photo list.
The poster gets the same sizes and formats as an SDR photo.

Every video is also encoded for streaming (HLS): H.264 High video with AAC
stereo audio, in renditions that fit 1280 × 720, 1920 × 1080 and
3840 × 2160 (turned for portrait videos), never larger than the original. The
player picks the rendition that suits the connection, and visitors can choose
one themselves.

HDR videos also get HDR renditions: HEVC Main 10 in the video's own HLG or PQ,
at the 1080 and 2160 sizes, where the original is that large. Players on an
HDR display that play HEVC (Safari, and Chrome and Edge where the device
decodes HEVC) choose them; every other player gets the H.264 SDR renditions,
which every browser plays. The quality menu then shows `1080p HDR` instead
of `1080p`. HDR videos smaller than 1080p stay SDR only.

The 2160 HDR rendition needs at least 4096 MiB of memory per tool run
(**Settings → Server**, **Memory limit, MiB**, or
`LEAFSHUTTER_TOOL_MEMORY_MIB`). Below that, 4K HDR videos get HDR up to 1080p,
and the worker log says so. Encoding HEVC takes several times as long as
H.264.

| You upload | Recognized as | What visitors get | Notes |
|---|---|---|---|
| MP4, M4V or MOV with H.264, HEVC, AV1, ProRes or another codec FFmpeg decodes | SDR video | Poster, and H.264 renditions up to the original's size | The video is turned upright. Frame rates above 60 are reduced to 60. Any audio FFmpeg reads becomes AAC stereo. |
| MKV or WebM with VP8, VP9, AV1, H.264 or HEVC | SDR video | Poster, and H.264 renditions up to the original's size | As above. |
| HLG video (iPhone HDR), with or without Dolby Vision 8.4 | HDR video | Tone-mapped SDR poster, SDR renditions, and HLG HDR renditions | Tone-mapped so that highlights keep detail and colours don't turn grey, close to Apple's own SDR export. The HDR renditions keep HLG; Dolby Vision data is not carried over. |
| PQ video (HDR10), with or without Dolby Vision 8.1 | HDR video | Tone-mapped SDR poster, SDR renditions, and PQ HDR renditions | Tone-mapped with FFmpeg's `libplacebo` filter: mid-tones as bright as in Apple's SDR export, and highlights rolled off up to the mastering display's brightness instead of clipped. Videos mastered brighter than 1000 nits, or without mastering information, come out somewhat darker. |
| Dolby Vision profile 5 | HDR video | Tone-mapped SDR poster and SDR renditions | No HDR renditions: profile 5 has no HLG or HDR10 base layer. `libplacebo` applies Dolby Vision's own colour data, which profile 5 needs. |
| Videos longer than 15 minutes or larger than 4096 pixels on the long edge | Not accepted | — | Processing fails with a message that names the limit. An admin can raise both limits. |

The server image includes the `libplacebo` filter. With an FFmpeg without
it, PQ videos are tone-mapped by FFmpeg's scaler instead: their mid-tones come
out darker, and Dolby Vision profile 5 colours are noticeably off. The worker
log says at start which one applies.

Videos keep none of their metadata in the streaming renditions: no location,
no device names, no creation time. Like a photo's, the original's metadata is
kept privately, and visitors see only what the album shows.

To show HDR videos in SDR only, turn off **Show HDR photos and videos in HDR
on HDR displays** under **Settings → Site**, or set **HDR display** to
**Always in SDR** for single videos in their album. The HDR renditions are
kept, so turning it on again needs no encoding.

Videos uploaded before HDR renditions existed have SDR renditions only.
[Regenerate](regenerate.md) them to add the HDR renditions.

Encoding can use the graphics hardware: Intel Quick Sync, VAAPI (Intel and
AMD) or NVIDIA NVENC. See
[Hardware video encoding](install.md#hardware-video-encoding).
