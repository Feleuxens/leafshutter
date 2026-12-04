"""HDR prototype (#38): turns an Apple gain-map photo (Photomator JPEG or
iPhone HEIC) into an Ultra HDR / ISO 21496-1 JPEG at a smaller size. Ultra HDR
input (for example from a Pixel) is resized the same way, its gain map as is.

Every decode and encode runs in a subprocess: vips, exiftool, heif-dec and
ultrahdr_app. Python only orchestrates and writes the metadata file.

Apple and ISO gain maps describe the boost differently:

- Apple: hdr = sdr * (1 + (H - 1) * g), with g linearised by the inverse
  Rec.709 transfer function, H the headroom (XMP HDRGainMapHeadroom, or
  computed from maker-note tags 33 and 48).
- ISO 21496-1 / Ultra HDR (gamma 1, offsets 0, min boost 1, max boost H):
  hdr = sdr * H ** g'.

So g' = log(1 + (H - 1) * rec709_inverse(g)) / log(H). The conversion is
applied to the gain map at full resolution, then the map is resized.

Usage: python3 -I convert.py INPUT OUTDIR [--size 2560] [--quality 90]
Writes OUTDIR/<name>-<size>-{sdr,uhdr,naive}.jpg; "naive" is what vips does
on its own (Apple values taken as ISO log values), for comparison.
"""

import argparse
import json
import math
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def run(*args, capture=False):
    result = subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True)
    return result.stdout if capture else None


def exif(path):
    out = run("exiftool", "-j", "-n", "-G1", "-a",
              "-XMP-HDRGainMap:all", "-Apple:HDRHeadroom", "-Apple:HDRGain",
              "-MPImage2", "-XMP-hdrgm:Version", "-IFD0:Orientation", "-FileType",
              path, capture=True)
    return json.loads(out)[0]


def apple_headroom(meta):
    """H from XMP, else from maker notes 33 (HDRHeadroom) and 48 (HDRGain),
    as Apple documents in "Applying Apple HDR effect to your photos"."""
    if "XMP-HDRGainMap:HDRGainMapHeadroom" in meta:
        return float(meta["XMP-HDRGainMap:HDRGainMapHeadroom"])
    m33, m48 = float(meta["Apple:HDRHeadroom"]), float(meta["Apple:HDRGain"])
    if m33 < 1.0:
        stops = -20.0 * m48 + 1.8 if m48 <= 0.01 else -0.101 * m48 + 1.601
    else:
        stops = -70.0 * m48 + 3.0 if m48 <= 0.01 else -0.303 * m48 + 2.303
    return 2.0 ** max(stops, 0.0)


# EXIF orientation -> (flip horizontally first, then rotate clockwise).
ORIENT = {2: (True, None), 3: (False, "d180"), 4: (True, "d180"), 5: (True, "d270"),
          6: (False, "d90"), 7: (True, "d90"), 8: (False, "d270")}


def extract_gain_map(src, kind, work, orientation=1):
    """The gain map, oriented like the autorotated primary image."""
    if kind == "JPEG":
        raw = work / "gainmap-raw.jpg"
        with raw.open("wb") as f:
            subprocess.run(["exiftool", "-b", "-MPImage2", str(src)], check=True, stdout=f)
        # The gain map has no orientation of its own: turn it like the primary.
        flip, angle = ORIENT.get(orientation, (False, None))
        if flip:
            run("vips", "flip", raw, work / "gm-flip.v", "horizontal")
            raw = work / "gm-flip.v"
        if angle:
            run("vips", "rot", raw, work / "gm-rot.v", angle)
            raw = work / "gm-rot.v"
        return raw
    # HEIC: heif-dec writes every auxiliary image; it applies the primary's
    # rotation and mirroring to them as well.
    run("heif-dec", "--with-aux", "--no-colons", src, work / "heic.png")
    matches = list(work.glob("heic-*hdrgainmap*.png"))
    if not matches:
        raise SystemExit(f"{src}: no Apple HDR gain map found")
    return matches[0]


def to_iso(gain_map, headroom, work):
    """Re-encodes Apple gain values as ISO log values (see module docstring)."""
    g = work / "g.v"
    run("vips", "extract_band", gain_map, g, "0")
    run("vips", "linear", g, work / "n.v", 1 / 255, 0)
    n = work / "n.v"
    # Inverse Rec.709 OETF: v < 0.081 ? v / 4.5 : ((v + 0.099) / 1.099) ** (1 / 0.45)
    run("vips", "linear", n, work / "low.v", 1 / 4.5, 0)
    run("vips", "linear", n, work / "hi0.v", 1 / 1.099, 0.099 / 1.099)
    run("vips", "math2_const", work / "hi0.v", work / "hi.v", "pow", 1 / 0.45)
    run("vips", "relational_const", n, work / "mask.v", "less", 0.081)
    run("vips", "ifthenelse", work / "mask.v", work / "low.v", work / "hi.v", work / "lin.v")
    # log(1 + (H - 1) * lin) / log(H), scaled to 0..255
    run("vips", "linear", work / "lin.v", work / "boost.v", headroom - 1, 1)
    run("vips", "math", work / "boost.v", work / "ln.v", "log")
    run("vips", "linear", work / "ln.v", work / "iso.v", 255 / math.log(headroom), 0.5)
    out = work / "iso.png"
    run("vips", "cast", work / "iso.v", work / "iso8.v", "uchar")
    run("vips", "copy", work / "iso8.v", out, "--interpretation", "b-w")
    return out


def iso_metadata(src):
    """The gain-map metadata libultrahdr reads from an Ultra HDR / ISO file,
    as lines for its metadata file."""
    out = run("ultrahdr_app", "-m", "1", "-P", "-j", src, capture=True)
    lines = [line.strip() for line in out.splitlines() if line.strip().startswith("--")]
    if not lines:
        raise SystemExit(f"{src}: no gain-map metadata")
    return "\n".join(lines) + "\n"


def convert(src, outdir, size, quality):
    meta = exif(src)
    kind = meta.get("File:FileType")
    apple = "XMP-HDRGainMap:HDRGainMapVersion" in meta or "Apple:HDRHeadroom" in meta
    if not apple and "XMP-hdrgm:Version" not in meta and kind != "JPEG":
        raise SystemExit(f"{src}: no gain map this prototype understands")
    if apple:
        headroom = apple_headroom(meta)
    else:
        cfg_text = iso_metadata(src)
        headroom = float(next(line.split()[1] for line in cfg_text.splitlines()
                              if line.startswith("--hdrCapacityMax")))
    stem = f"{src.stem}-{size}"
    outdir.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)

        # SDR base: autorotated, resized, embedded profile kept (no transform).
        base = outdir / f"{stem}-sdr.jpg"
        run("vips", "thumbnail", src, work / "base.v", size)
        run("vips", "jpegsave", work / "base.v", base, "--Q", quality,
            "--keep", "icc", "--optimize-coding", "--interlace")
        width = int(run("vipsheader", "-f", "width", work / "base.v", capture=True))
        height = int(run("vipsheader", "-f", "height", work / "base.v", capture=True))

        # Gain map: Apple maps are converted at full resolution; ISO maps are
        # taken as they are (one or three channels). Then resized to half the base.
        if apple:
            gain_map = to_iso(extract_gain_map(src, kind, work, int(meta.get("IFD0:Orientation", 1))), headroom, work)
            shutil.copy(gain_map, outdir / f"{stem}-gainmap-iso.png")
        else:
            gain_map = extract_gain_map(src, kind, work, int(meta.get("IFD0:Orientation", 1)))
        gm_w, gm_h = max(1, width // 2), max(1, height // 2)
        run("vips", "thumbnail", gain_map, work / "gm.v", gm_w, "--height", gm_h, "--size", "force")
        gain_jpeg = work / "gm.jpg"
        run("vips", "jpegsave", work / "gm.v", gain_jpeg, "--Q", quality, "--keep", "none")

        cfg = work / "meta.cfg"
        cfg.write_text(
            f"--maxContentBoost {headroom}\n--minContentBoost 1\n--gamma 1\n"
            f"--offsetSdr 0\n--offsetHdr 0\n--hdrCapacityMin 1\n"
            f"--hdrCapacityMax {headroom}\n--useBaseColorSpace 1\n"
            if apple else cfg_text
        )
        uhdr = outdir / f"{stem}-uhdr.jpg"
        run("ultrahdr_app", "-m", "0", "-i", base, "-g", gain_jpeg, "-f", cfg, "-z", uhdr)

        # For comparison: what vips does on its own with a Photomator JPEG.
        if apple and kind == "JPEG":
            run("vips", "thumbnail", src, work / "naive.v", size)
            run("vips", "uhdrsave", work / "naive.v", outdir / f"{stem}-naive.jpg", "--Q", quality)

    print(f"{src.name}: headroom {headroom:.4f} ({math.log2(headroom):.3f} stops), "
          f"{width}x{height}, gain map {gm_w}x{gm_h} -> {uhdr}")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("input", type=Path)
    parser.add_argument("outdir", type=Path)
    parser.add_argument("--size", type=int, default=2560)
    parser.add_argument("--quality", type=int, default=90)
    args = parser.parse_args()
    try:
        convert(args.input, args.outdir, args.size, args.quality)
    except subprocess.CalledProcessError as error:
        sys.exit(f"{' '.join(map(str, error.cmd))}\n{error.stderr}")


if __name__ == "__main__":
    main()
