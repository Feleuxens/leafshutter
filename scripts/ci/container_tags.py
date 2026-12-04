"""Decides what a CI run does with container images, and which tags it uses.

- Pull request: check only; images are built but not pushed.
- Push to main (or a manual run on main): build and push images tagged
  `sha-<commit>`; the `edge` tag follows once all images are pushed.
- Published release: promote the images main built for that commit; nothing
  is rebuilt. Stable releases may also move `X.Y` and `latest`.

Prints `key=value` lines for $GITHUB_OUTPUT. Standard library only.
"""

import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# vX.Y.Z or vX.Y.Z-prerelease (semver, no build metadata).
VERSION = re.compile(
    r"v?((0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?)",
    re.ASCII,
)


class PlanError(ValueError):
    pass


def project_versions(root=ROOT):
    """The versions the release tag must match: Rust workspace and web app."""
    cargo = tomllib.loads((root / "Cargo.toml").read_text())["workspace"]["package"]["version"]
    web = json.loads((root / "web" / "package.json").read_text())["version"]
    return {"Cargo.toml": cargo, "web/package.json": web}


def parse_version(tag):
    """(major, minor, patch, prerelease or None) of a release tag, or None."""
    match = VERSION.fullmatch(tag)
    if not match:
        return None
    return int(match[2]), int(match[3]), int(match[4]), match[5]


def image_plan(event_name, event, ref, revision, owner, versions):
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise PlanError("expected the full Git commit SHA of the checkout")
    if not re.fullmatch(r"[A-Za-z0-9-]+", owner):
        raise PlanError("invalid GitHub owner")
    plan = {
        "namespace": f"ghcr.io/{owner.lower()}",
        "version": f"sha-{revision}",
        "operation": "check",
        "alias": "",
        "revision": revision,
    }
    if event_name == "release":
        release = event["release"]
        tag = release["tag_name"]
        match = VERSION.fullmatch(tag)
        if not match or len(match[1]) > 100:
            raise PlanError("release tags look like v1.2.3 or v1.2.3-rc.1")
        version = match[1]
        prerelease = match[5]
        if prerelease and any(
            part.isdecimal() and len(part) > 1 and part.startswith("0") for part in prerelease.split(".")
        ):
            raise PlanError("numeric prerelease parts can't have leading zeros")
        for source, expected in versions.items():
            if version != expected:
                raise PlanError(f"the release tag {tag} doesn't match the version {expected} in {source}")
        if prerelease and not release["prerelease"]:
            raise PlanError("a version with a prerelease part must be published as a GitHub prerelease")
        if release["draft"]:
            raise PlanError("draft releases don't publish images")
        plan.update(version=version, operation="promote", alias="" if release["prerelease"] else "stable")
    elif event_name in {"push", "workflow_dispatch"} and ref == "refs/heads/main":
        plan.update(operation="build", alias="edge")
    return plan


def environment_plan():
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    return image_plan(
        os.environ["GITHUB_EVENT_NAME"],
        event,
        os.environ["GITHUB_REF"],
        revision,
        os.environ["GITHUB_REPOSITORY_OWNER"],
        project_versions(),
    )


def main():
    try:
        plan = environment_plan()
    except PlanError as error:
        # Standard error: standard output goes into $GITHUB_OUTPUT.
        print(f"::error::{error}", file=sys.stderr)
        raise SystemExit(1) from None
    for key, value in plan.items():
        print(f"{key}={value}")


if __name__ == "__main__":
    main()
