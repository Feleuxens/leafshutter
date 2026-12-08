"""Lists the CSS variables and class names that docs/theming.md documented
at an earlier release but no longer does.

The theming reference is a public interface for custom CSS: each name this
prints is a breaking change and goes into the release notes.

    python3 scripts/ci/theming_changes.py v1.2.3

Standard library only.
"""

import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REFERENCE = "docs/theming.md"
# `--bg`, `.ls-page`, and the short modifier forms `--secondary` in a list
# that started with a full `.ls-button--primary`.
NAME = re.compile(r"`(\.ls-[a-z0-9_-]+|--[a-z0-9-]+)`")


def names(text):
    """Every variable and class name the reference lists in backticks."""
    return set(NAME.findall(text))


def removed(before, after):
    """Names in `before` that `after` no longer lists, sorted."""
    return sorted(names(before) - names(after))


def main(argv):
    if len(argv) != 2:
        print("usage: theming_changes.py <earlier tag or commit>", file=sys.stderr)
        return 2
    before = subprocess.check_output(
        ["git", "show", f"{argv[1]}:{REFERENCE}"], cwd=ROOT, text=True
    )
    after = (ROOT / REFERENCE).read_text(encoding="utf-8")
    gone = removed(before, after)
    if not gone:
        print(f"No variable or class name was removed since {argv[1]}.")
        return 0
    print(f"Removed or renamed since {argv[1]} (breaking for custom CSS):")
    for name in gone:
        print(f"  {name}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
