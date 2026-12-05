"""Checks that docs/configuration.md lists exactly the environment variables
Leafshutter reads.

Variables are collected from the server's Rust code (clap `env = "..."`
attributes and `env::var` calls, tests excluded), the web app's
`astro.config.mjs`, and `deploy/compose.yaml`. The reference lists a variable
as a table row starting with its name in backticks. The check fails for a
variable the code reads but the reference doesn't list, and for one the
reference lists but nothing reads.

Standard library only.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
REFERENCE = "docs/configuration.md"

NAME = r"[A-Z][A-Z0-9_]*"
RUST_PATTERNS = [
    re.compile(rf'\benv\s*=\s*"({NAME})"'),
    re.compile(rf'\benv::var(?:_os)?\(\s*"({NAME})"'),
]
WEB_PATTERNS = [
    re.compile(rf"\bprocess\.env\.({NAME})"),
    re.compile(rf"^\s*({NAME}):\s*envField\.", re.MULTILINE),
]
# `$${NAME}` is escaped: the container expands it, not Compose.
COMPOSE_PATTERN = re.compile(rf"(?<!\$)\$\{{({NAME})")
ROW_PATTERN = re.compile(rf"^\|\s*`({NAME})`", re.MULTILINE)

# Set by the operating system or Docker, not by the operator.
IGNORED = {"PATH", "HOSTNAME"}


def is_test_file(path: Path) -> bool:
    return (
        path.name in ("tests.rs", "testing.rs")
        or path.name.endswith("_tests.rs")
        or "tests" in path.parts
    )


def variables_in_code(root: Path) -> dict[str, set[str]]:
    """Each variable the code reads, with the files that read it."""
    found: dict[str, set[str]] = {}

    def add(name: str, path: Path) -> None:
        if name not in IGNORED:
            found.setdefault(name, set()).add(str(path.relative_to(root)))

    for path in sorted((root / "crates").rglob("*.rs")):
        if is_test_file(path.relative_to(root)):
            continue
        text = path.read_text(encoding="utf-8")
        for pattern in RUST_PATTERNS:
            for name in pattern.findall(text):
                add(name, path)
        # tracing-subscriber reads RUST_LOG for an EnvFilter from the environment.
        if "EnvFilter::try_from_default_env" in text or "EnvFilter::from_default_env" in text:
            add("RUST_LOG", path)

    web_config = root / "web" / "astro.config.mjs"
    if web_config.exists():
        text = web_config.read_text(encoding="utf-8")
        for pattern in WEB_PATTERNS:
            for name in pattern.findall(text):
                add(name, web_config)

    compose = root / "deploy" / "compose.yaml"
    if compose.exists():
        for name in COMPOSE_PATTERN.findall(compose.read_text(encoding="utf-8")):
            add(name, compose)

    return found


def variables_in_reference(root: Path) -> set[str]:
    return set(ROW_PATTERN.findall((root / REFERENCE).read_text(encoding="utf-8")))


def problems(root: Path) -> list[str]:
    code = variables_in_code(root)
    listed = variables_in_reference(root)
    messages = []
    for name in sorted(set(code) - listed):
        files = ", ".join(sorted(code[name]))
        messages.append(f"{name} is read in {files} but missing from {REFERENCE}")
    for name in sorted(listed - set(code)):
        messages.append(f"{name} is listed in {REFERENCE} but nothing reads it")
    return messages


def main() -> int:
    found = problems(ROOT)
    for message in found:
        print(f"error: {message}", file=sys.stderr)
    if found:
        print(
            f"Add or remove the rows in {REFERENCE}, with default, example and description.",
            file=sys.stderr,
        )
        return 1
    print(f"{REFERENCE} lists every environment variable Leafshutter reads.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
