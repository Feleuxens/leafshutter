"""Lets only the newest main build move the `edge` tags.

An older run that finishes late, or is retried, must not replace a newer
build's images. Prints `true` when this run is the newest main build.
"""

import json
import os
import subprocess
import sys

WORKFLOW = "ci.yml"


def can_update_edge(repository, run_id, *, run=subprocess.check_output):
    builds = []
    for event in ("push", "workflow_dispatch"):
        # Pull requests and releases never build main's development images.
        endpoint = f"repos/{repository}/actions/workflows/{WORKFLOW}/runs?branch=main&event={event}&per_page=1"
        builds.extend(json.loads(run(["gh", "api", endpoint], text=True))["workflow_runs"])
    if not builds:
        raise ValueError("no main build found")
    newest = max(builds, key=lambda build: build["run_number"])
    return str(newest["id"]) == str(run_id)


def main():
    try:
        allowed = can_update_edge(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_RUN_ID"])
    except (subprocess.CalledProcessError, ValueError, KeyError) as error:
        print(f"Can't check for newer main builds: {error}", file=sys.stderr)
        raise SystemExit(1) from None
    print("true" if allowed else "false")


if __name__ == "__main__":
    main()
