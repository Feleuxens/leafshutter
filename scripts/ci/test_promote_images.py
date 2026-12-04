import json
import subprocess
import unittest

from promote_images import PromotionError, highest_in_line, promote

SHA = "b" * 40
REPO = "Feleuxens/leafshutter"
NS = "ghcr.io/feleuxens"
PLAN = {"namespace": NS, "version": "1.2.3", "operation": "promote", "alias": "stable", "revision": SHA}
DIGESTS = {"leafshutter": "sha256:" + "1" * 64, "leafshutter-web": "sha256:" + "2" * 64}


def manifest(name, *, run_id="77", attempt="1", revision=SHA):
    return {
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "digest": DIGESTS[name],
        "annotations": {
            "org.opencontainers.image.source": f"https://github.com/{REPO}",
            "org.opencontainers.image.revision": revision,
            "io.leafshutter.build.run-id": run_id,
            "io.leafshutter.build.run-attempt": attempt,
        },
    }


class Registry:
    """A fake `docker buildx imagetools` and `gh api`."""

    def __init__(self, *, build=None, releases=None, latest="v1.2.3", images=None):
        self.tags = {f"{NS}/{name}:sha-{SHA}": manifest(name) for name in DIGESTS}
        self.tags.update(images or {})
        self.build = {
            "head_sha": SHA,
            "head_branch": "main",
            "event": "push",
            "path": ".github/workflows/ci.yml@refs/heads/main",
            "status": "completed",
            "conclusion": "success",
            "run_attempt": 1,
            **(build or {}),
        }
        self.releases = releases if releases is not None else [{"tag_name": "v1.2.3"}]
        self.latest = latest
        self.written = []

    def __call__(self, arguments):
        if arguments[:4] == ["docker", "buildx", "imagetools", "inspect"]:
            reference = arguments[-1]
            if reference not in self.tags:
                raise subprocess.CalledProcessError(1, arguments, stderr="manifest unknown")
            return json.dumps(self.tags[reference])
        if arguments[:4] == ["docker", "buildx", "imagetools", "create"]:
            destination, source = arguments[-2], arguments[-1]
            image, digest = source.split("@")
            name = image.rsplit("/", 1)[1]
            self.tags[destination] = manifest(name)
            self.written.append(destination)
            return ""
        if arguments[:2] == ["gh", "api"]:
            endpoint = arguments[2]
            if endpoint.endswith("/releases/latest"):
                if self.latest is None:
                    raise subprocess.CalledProcessError(1, arguments, stderr="HTTP 404")
                return json.dumps({"tag_name": self.latest})
            if "/releases?" in endpoint:
                return json.dumps(self.releases if "page=1" in endpoint else [])
            if "/actions/runs/" in endpoint:
                return json.dumps(self.build)
        raise AssertionError(f"unexpected call {arguments}")


class PromoteTest(unittest.TestCase):
    def test_stable_latest_release_gets_all_tags(self):
        registry = Registry()
        promote(PLAN, REPO, "v1.2.3", run=registry)
        for name in DIGESTS:
            for tag in ("1.2.3", "1.2", "latest"):
                self.assertIn(f"{NS}/{name}:{tag}", registry.written)

    def test_prerelease_gets_only_its_version(self):
        registry = Registry()
        plan = {**PLAN, "version": "1.3.0-rc.1", "alias": ""}
        promote(plan, REPO, "v1.3.0-rc.1", run=registry)
        self.assertEqual(sorted(registry.written), sorted(f"{NS}/{n}:1.3.0-rc.1" for n in DIGESTS))

    def test_an_older_patch_moves_neither_minor_nor_latest(self):
        registry = Registry(releases=[{"tag_name": "v1.2.4"}, {"tag_name": "v1.2.3"}], latest="v1.2.4")
        messages = promote(PLAN, REPO, "v1.2.3", run=registry)
        self.assertEqual(sorted(registry.written), sorted(f"{NS}/{n}:1.2.3" for n in DIGESTS))
        self.assertTrue(any("1.2 stays" in m for m in messages))

    def test_not_latest_keeps_latest_but_moves_minor(self):
        registry = Registry(latest="v2.0.0")
        promote(PLAN, REPO, "v1.2.3", run=registry)
        self.assertIn(f"{NS}/leafshutter:1.2", registry.written)
        self.assertNotIn(f"{NS}/leafshutter:latest", registry.written)

    def test_a_published_version_is_never_replaced(self):
        other = manifest("leafshutter")
        other["digest"] = "sha256:" + "9" * 64
        registry = Registry(images={f"{NS}/leafshutter-web:1.2.3": other})
        with self.assertRaises(PromotionError):
            promote(PLAN, REPO, "v1.2.3", run=registry)
        self.assertEqual(registry.written, [], "nothing is written when a check fails")

    def test_the_same_version_can_be_promoted_again(self):
        registry = Registry()
        promote(PLAN, REPO, "v1.2.3", run=registry)
        promote(PLAN, REPO, "v1.2.3", run=registry)

    def test_only_a_successful_main_build_of_the_commit(self):
        for build in (
            {"conclusion": "failure"},
            {"status": "in_progress"},
            {"head_branch": "feature"},
            {"event": "pull_request"},
            {"head_sha": "c" * 40},
            {"path": ".github/workflows/other.yml"},
        ):
            with self.subTest(build=build), self.assertRaises(PromotionError):
                promote(PLAN, REPO, "v1.2.3", run=Registry(build=build))

    def test_images_must_come_from_one_run_of_this_commit(self):
        mixed = Registry(images={f"{NS}/leafshutter-web:sha-{SHA}": manifest("leafshutter-web", run_id="78")})
        with self.assertRaises(PromotionError):
            promote(PLAN, REPO, "v1.2.3", run=mixed)
        missing = Registry()
        del missing.tags[f"{NS}/leafshutter:sha-{SHA}"]
        with self.assertRaises(PromotionError):
            promote(PLAN, REPO, "v1.2.3", run=missing)
        foreign = Registry(images={f"{NS}/leafshutter:sha-{SHA}": manifest("leafshutter", revision="d" * 40)})
        with self.assertRaises(PromotionError):
            promote(PLAN, REPO, "v1.2.3", run=foreign)

    def test_tag_and_plan_must_agree(self):
        with self.assertRaises(PromotionError):
            promote(PLAN, REPO, "v1.2.4", run=Registry())
        with self.assertRaises(PromotionError):
            promote({**PLAN, "operation": "build"}, REPO, "v1.2.3", run=Registry())
        with self.assertRaises(PromotionError):
            promote(PLAN, "Someone/leafshutter", "v1.2.3", run=Registry())


class LineTest(unittest.TestCase):
    def test_highest_in_line_ignores_prereleases_drafts_and_other_lines(self):
        published = [
            {"tag_name": "v1.2.9", "prerelease": True},
            {"tag_name": "v1.2.8", "draft": True},
            {"tag_name": "v1.3.0"},
            {"tag_name": "v1.2.3"},
        ]
        self.assertTrue(highest_in_line("1.2.3", published))
        self.assertFalse(highest_in_line("1.2.3", [*published, {"tag_name": "v1.2.4"}]))


if __name__ == "__main__":
    unittest.main()
