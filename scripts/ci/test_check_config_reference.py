import tempfile
import unittest
from pathlib import Path

from check_config_reference import ROOT, problems, variables_in_code


def write(root: Path, path: str, text: str) -> None:
    file = root / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


class CheckConfigReferenceTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.root = Path(self.dir.name)
        write(
            self.root,
            "crates/server/src/config.rs",
            '#[arg(long, env = "LEAFSHUTTER_LISTEN")]\nstd::env::var("HOSTNAME");\n',
        )
        write(self.root, "crates/server/src/api/foo_tests.rs", 'env = "ONLY_IN_TESTS"\n')
        write(self.root, "crates/server/src/telemetry.rs", "EnvFilter::try_from_default_env()\n")
        write(
            self.root,
            "web/astro.config.mjs",
            "const a = process.env.LEAFSHUTTER_TUSD_URL;\n"
            "      LEAFSHUTTER_API_URL: envField.string({}),\n",
        )
        write(
            self.root,
            "deploy/compose.yaml",
            "image: x:${LEAFSHUTTER_VERSION:?Set it}\ntest: pg_isready -U $${POSTGRES_USER}\n",
        )

    def tearDown(self):
        self.dir.cleanup()

    def reference(self, *names):
        rows = "".join(f"| `{n}` | default | example | text |\n" for n in names)
        write(self.root, "docs/configuration.md", "| Variable | Default |\n|---|---|\n" + rows)

    def test_collects_every_source_and_skips_tests_and_system_variables(self):
        self.assertEqual(
            set(variables_in_code(self.root)),
            {
                "LEAFSHUTTER_LISTEN",
                "RUST_LOG",
                "LEAFSHUTTER_TUSD_URL",
                "LEAFSHUTTER_API_URL",
                "LEAFSHUTTER_VERSION",
            },
        )

    def test_a_complete_reference_passes(self):
        self.reference(
            "LEAFSHUTTER_LISTEN",
            "RUST_LOG",
            "LEAFSHUTTER_TUSD_URL",
            "LEAFSHUTTER_API_URL",
            "LEAFSHUTTER_VERSION",
        )
        self.assertEqual(problems(self.root), [])

    def test_missing_and_stale_rows_fail(self):
        self.reference("LEAFSHUTTER_LISTEN", "RUST_LOG", "LEAFSHUTTER_API_URL", "GONE")
        found = problems(self.root)
        self.assertEqual(len(found), 3)
        self.assertIn("LEAFSHUTTER_TUSD_URL is read in web/astro.config.mjs", found[0])
        self.assertIn("LEAFSHUTTER_VERSION is read in deploy/compose.yaml", found[1])
        self.assertIn("GONE is listed", found[2])

    def test_the_repository_reference_is_complete(self):
        self.assertEqual(problems(ROOT), [])


if __name__ == "__main__":
    unittest.main()
