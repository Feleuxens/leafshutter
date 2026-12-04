import json
import tempfile
import unittest
from pathlib import Path

from container_tags import PlanError, image_plan, parse_version, project_versions

SHA = "a" * 40
VERSIONS = {"Cargo.toml": "1.2.3", "web/package.json": "1.2.3"}


def release(tag, *, prerelease=False, draft=False):
    return {"release": {"tag_name": tag, "prerelease": prerelease, "draft": draft}}


class PlanTest(unittest.TestCase):
    def test_pull_requests_only_check(self):
        plan = image_plan("pull_request", {}, "refs/pull/7/merge", SHA, "Feleuxens", VERSIONS)
        self.assertEqual(plan["operation"], "check")
        self.assertEqual(plan["alias"], "")
        self.assertEqual(plan["namespace"], "ghcr.io/feleuxens")

    def test_main_builds_commit_images_and_edge(self):
        for event in ("push", "workflow_dispatch"):
            plan = image_plan(event, {}, "refs/heads/main", SHA, "Feleuxens", VERSIONS)
            self.assertEqual((plan["operation"], plan["version"], plan["alias"]), ("build", f"sha-{SHA}", "edge"))

    def test_other_branches_only_check(self):
        plan = image_plan("push", {}, "refs/heads/feature", SHA, "Feleuxens", VERSIONS)
        self.assertEqual(plan["operation"], "check")

    def test_stable_release_promotes(self):
        plan = image_plan("release", release("v1.2.3"), "refs/tags/v1.2.3", SHA, "Feleuxens", VERSIONS)
        self.assertEqual((plan["operation"], plan["version"], plan["alias"]), ("promote", "1.2.3", "stable"))

    def test_prerelease_promotes_without_moving_tags(self):
        versions = {k: "1.3.0-rc.1" for k in VERSIONS}
        plan = image_plan("release", release("v1.3.0-rc.1", prerelease=True), "", SHA, "Feleuxens", versions)
        self.assertEqual((plan["version"], plan["alias"]), ("1.3.0-rc.1", ""))

    def test_bad_releases_are_refused(self):
        cases = [
            (release("1.2"), VERSIONS),
            (release("v1.2.3+build"), VERSIONS),
            (release("v01.2.3"), VERSIONS),
            (release("v1.2.4"), VERSIONS),
            (release("v1.2.3", draft=True), VERSIONS),
            (release("v1.2.3-rc.1"), {k: "1.2.3-rc.1" for k in VERSIONS}),
            (release("v1.2.3-rc.01", prerelease=True), {k: "1.2.3-rc.01" for k in VERSIONS}),
            (release("v1.2.3"), {"Cargo.toml": "1.2.3", "web/package.json": "1.2.2"}),
        ]
        for event, versions in cases:
            with self.subTest(event=event, versions=versions), self.assertRaises(PlanError):
                image_plan("release", event, "", SHA, "Feleuxens", versions)

    def test_needs_a_full_sha_and_a_plain_owner(self):
        with self.assertRaises(PlanError):
            image_plan("push", {}, "refs/heads/main", "abc", "Feleuxens", VERSIONS)
        with self.assertRaises(PlanError):
            image_plan("push", {}, "refs/heads/main", SHA, "evil/owner", VERSIONS)


class VersionsTest(unittest.TestCase):
    def test_reads_both_versions(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "web").mkdir()
            (root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.4.0"\n')
            (root / "web" / "package.json").write_text(json.dumps({"version": "0.4.0"}))
            self.assertEqual(project_versions(root), {"Cargo.toml": "0.4.0", "web/package.json": "0.4.0"})

    def test_the_repository_versions_match(self):
        versions = project_versions()
        self.assertEqual(len(set(versions.values())), 1, versions)

    def test_parses_versions(self):
        self.assertEqual(parse_version("v1.2.3"), (1, 2, 3, None))
        self.assertEqual(parse_version("1.2.3-rc.1"), (1, 2, 3, "rc.1"))
        self.assertIsNone(parse_version("v1.2"))


if __name__ == "__main__":
    unittest.main()
