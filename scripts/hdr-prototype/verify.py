"""HDR prototype (#38): measures how far the boost in a converted file is from
Apple's own formula, in stops, per gain-map pixel.

Reference: boost = 1 + (H - 1) * rec709_inverse(g_apple), from the original's
gain map resized to the output's gain-map size. Candidate: boost = H ** g_iso,
read from the output's gain map (ISO, gamma 1, min boost 1, offsets 0).

Usage: python3 -I verify.py ORIGINAL CONVERTED.jpg HEADROOM
Prints mean, 99th percentile and maximum error in stops.
"""

import math
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from convert import exif, extract_gain_map, run  # noqa: E402


def stops_error(reference, candidate, work, name):
    run("vips", "subtract", candidate, reference, work / f"{name}-d.v")
    run("vips", "abs", work / f"{name}-d.v", work / f"{name}-a.v")
    mean = float(run("vips", "avg", work / f"{name}-a.v", capture=True).replace(",", "."))
    peak = float(run("vips", "max", work / f"{name}-a.v", capture=True).replace(",", "."))
    # 99th percentile: scale to 0..255 hundredths of a stop, then vips percent.
    run("vips", "linear", work / f"{name}-a.v", work / f"{name}-s.v", 100, 0)
    run("vips", "cast", work / f"{name}-s.v", work / f"{name}-u.v", "uchar")
    p99 = int(run("vips", "percent", work / f"{name}-u.v", 99, capture=True)) / 100
    return mean, p99, peak


def log2_boost_apple(gain_map, headroom, size, work):
    w, h = size
    run("vips", "extract_band", gain_map, work / "ag.v", "0")
    run("vips", "thumbnail", work / "ag.v", work / "ag-s.v", w, "--height", h, "--size", "force")
    run("vips", "linear", work / "ag-s.v", work / "an.v", 1 / 255, 0)
    n = work / "an.v"
    run("vips", "linear", n, work / "alow.v", 1 / 4.5, 0)
    run("vips", "linear", n, work / "ahi0.v", 1 / 1.099, 0.099 / 1.099)
    run("vips", "math2_const", work / "ahi0.v", work / "ahi.v", "pow", 1 / 0.45)
    run("vips", "relational_const", n, work / "amask.v", "less", 0.081)
    run("vips", "ifthenelse", work / "amask.v", work / "alow.v", work / "ahi.v", work / "alin.v")
    run("vips", "linear", work / "alin.v", work / "aboost.v", headroom - 1, 1)
    run("vips", "math", work / "aboost.v", work / "aln.v", "log")
    run("vips", "linear", work / "aln.v", work / "ref.v", 1 / math.log(2), 0)
    return work / "ref.v"


def log2_boost_iso(gain_image, headroom, size, work, name):
    w, h = size
    run("vips", "extract_band", gain_image, work / f"{name}-g.v", "0")
    run("vips", "thumbnail", work / f"{name}-g.v", work / f"{name}-gs.v", w, "--height", h, "--size", "force")
    run("vips", "linear", work / f"{name}-gs.v", work / f"{name}.v", math.log2(headroom) / 255, 0)
    return work / f"{name}.v"


def main():
    original, converted, headroom = Path(sys.argv[1]), Path(sys.argv[2]), float(sys.argv[3])
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        out_map = work / "out-gainmap.jpg"
        with out_map.open("wb") as f:
            subprocess.run(["exiftool", "-b", "-MPImage2", str(converted)], check=True, stdout=f)
        size = (int(run("vipsheader", "-f", "width", out_map, capture=True)),
                int(run("vipsheader", "-f", "height", out_map, capture=True)))
        meta = exif(original)
        apple_map = extract_gain_map(original, meta.get("File:FileType"), work,
                                     int(meta.get("IFD0:Orientation", 1)))
        reference = log2_boost_apple(apple_map, headroom, size, work)
        converted_stops = log2_boost_iso(out_map, headroom, size, work, "conv")
        naive_stops = log2_boost_iso(apple_map, headroom, size, work, "naive")
        for label, candidate in (("converted", converted_stops), ("Apple values read as ISO", naive_stops)):
            mean, p99, peak = stops_error(reference, candidate, work, label.split()[0])
            print(f"{converted.name} {label:>26}: mean {mean:.3f}, p99 {p99:.2f}, max {peak:.3f} stops")


if __name__ == "__main__":
    main()
