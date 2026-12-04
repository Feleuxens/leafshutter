"""Promotes the images main built for a release commit; nothing is rebuilt.

1. Finds both images of the release commit (`sha-<commit>`) and checks that
   they come from one successful main run of this repository's CI workflow,
   which also ran the checks.
2. Checks every destination first: a version tag that already exists must
   point to the same image, so a published version is never replaced.
3. Copies the images by digest to `X.Y.Z` and verifies the copies.
4. For stable releases: moves `X.Y` when this is the highest release of that
   line, and `latest` when GitHub marks this release as the latest.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from container_tags import environment_plan, parse_version
else:
    from .container_tags import environment_plan, parse_version

IMAGES = ("leafshutter", "leafshutter-web")
WORKFLOW = ".github/workflows/ci.yml"
INDEX = "application/vnd.oci.image.index.v1+json"
DIGEST = re.compile(r"sha256:[0-9a-f]{64}")
RUN_ID = "io.leafshutter.build.run-id"
RUN_ATTEMPT = "io.leafshutter.build.run-attempt"


class PromotionError(Exception):
    pass


def execute(arguments):
    return subprocess.check_output(arguments, text=True, stderr=subprocess.PIPE)


def inspect(reference, run, *, optional=False):
    try:
        manifest = json.loads(
            run(["docker", "buildx", "imagetools", "inspect", "--format", "{{json .Manifest}}", reference])
        )
    except subprocess.CalledProcessError as error:
        if optional and re.search(r"manifest unknown|not found|\b404\b", error.stderr or "", re.I):
            return None
        raise PromotionError(f"can't read {reference}; check registry access and the main build") from error
    if not isinstance(manifest.get("digest"), str) or not DIGEST.fullmatch(manifest["digest"]):
        raise PromotionError(f"the registry returned no valid digest for {reference}")
    return manifest


def sources(plan, repository, run):
    """The digest of each image built for the release commit, after checking
    they all come from one successful main run."""
    found, attempts, run_ids = {}, [], set()
    for name in IMAGES:
        image = f"{plan['namespace']}/{name}"
        reference = f"{image}:sha-{plan['revision']}"
        manifest = inspect(reference, run)
        annotations = manifest.get("annotations", {})
        if (
            manifest.get("mediaType") != INDEX
            or annotations.get("org.opencontainers.image.source") != f"https://github.com/{repository}"
            or annotations.get("org.opencontainers.image.revision") != plan["revision"]
        ):
            raise PromotionError(f"{reference} wasn't built by this repository's main workflow for this commit")
        run_id, attempt = annotations.get(RUN_ID, ""), annotations.get(RUN_ATTEMPT, "")
        if not (re.fullmatch(r"[1-9][0-9]*", str(run_id)) and re.fullmatch(r"[1-9][0-9]*", str(attempt))):
            raise PromotionError(f"{reference} has no record of the run that built it")
        run_ids.add(str(run_id))
        attempts.append(int(attempt))
        found[name] = (image, manifest["digest"])
    if len(run_ids) != 1:
        raise PromotionError("the images come from different runs; let one main run build both")
    run_id = run_ids.pop()
    build = json.loads(run(["gh", "api", f"repos/{repository}/actions/runs/{run_id}"]))
    if (
        build.get("head_sha") != plan["revision"]
        or build.get("head_branch") != "main"
        or build.get("event") not in {"push", "workflow_dispatch"}
        or build.get("path", "").partition("@")[0] != WORKFLOW
        or build.get("status") != "completed"
        or build.get("conclusion") != "success"
        or build.get("run_attempt", 0) < max(attempts)
    ):
        raise PromotionError(f"run {run_id} isn't a successful main build of the release commit")
    return found


def releases(repository, run):
    """Every published release, through all pages."""
    found, page = [], 1
    while True:
        batch = json.loads(run(["gh", "api", f"repos/{repository}/releases?per_page=100&page={page}"]))
        found.extend(batch)
        if len(batch) < 100:
            return found
        page += 1


def highest_in_line(version, published):
    """Whether `version` is the highest stable release of its X.Y line."""
    major, minor, patch, _ = parse_version(version)
    for release in published:
        if release.get("draft") or release.get("prerelease"):
            continue
        other = parse_version(release.get("tag_name", ""))
        if other and other[3] is None and other[:2] == (major, minor) and other[2] > patch:
            return False
    return True


def copy(image, digest, destination, run):
    run(["docker", "buildx", "imagetools", "create", "--prefer-index=false", "--tag", destination, f"{image}@{digest}"])
    if inspect(destination, run)["digest"] != digest:
        raise PromotionError(f"{destination} doesn't have the copied digest")
    return f"{destination} → {digest}"


def promote(plan, repository, release_tag, *, run=execute):
    if plan["operation"] != "promote":
        raise PromotionError("promotion needs a published release")
    if not re.fullmatch(r"[A-Za-z0-9-]+/[A-Za-z0-9_.-]+", repository):
        raise PromotionError("invalid repository")
    if plan["namespace"] != "ghcr.io/" + repository.split("/")[0].lower():
        raise PromotionError("the image namespace doesn't match the repository")
    if release_tag.removeprefix("v") != plan["version"]:
        raise PromotionError("the release tag doesn't match the planned version")
    found = sources(plan, repository, run)

    # Check every version tag before writing any.
    for image, digest in found.values():
        destination = f"{image}:{plan['version']}"
        existing = inspect(destination, run, optional=True)
        if existing is not None and existing["digest"] != digest:
            raise PromotionError(f"{destination} already names another image; a published version stays as it is")

    messages = [copy(image, digest, f"{image}:{plan['version']}", run) for image, digest in found.values()]
    if plan["alias"] != "stable":
        messages.append("Prerelease: only the version tag was set.")
        return messages

    major, minor, _, _ = parse_version(plan["version"])
    if highest_in_line(plan["version"], releases(repository, run)):
        messages += [copy(image, digest, f"{image}:{major}.{minor}", run) for image, digest in found.values()]
    else:
        messages.append(f"A higher {major}.{minor} release exists: {major}.{minor} stays where it is.")

    try:
        latest = json.loads(run(["gh", "api", f"repos/{repository}/releases/latest"]))
    except subprocess.CalledProcessError as error:
        if not re.search(r"\b404\b", error.stderr or ""):
            raise
        latest = {}
    if latest.get("tag_name") == release_tag:
        messages += [copy(image, digest, f"{image}:latest", run) for image, digest in found.values()]
    else:
        messages.append("Not GitHub's latest release: latest stays where it is.")
    return messages


def main():
    try:
        messages = promote(environment_plan(), os.environ["GITHUB_REPOSITORY"], os.environ["RELEASE_TAG"])
    except (PromotionError, subprocess.CalledProcessError, ValueError, KeyError) as error:
        print(f"::error::Release promotion failed: {error}", file=sys.stderr)
        raise SystemExit(1) from None
    report = "\n".join(f"- {m}" for m in messages) + "\n"
    print(report, end="")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with Path(summary).open("a") as output:
            output.write("### Promoted images\n\n" + report)


if __name__ == "__main__":
    main()
