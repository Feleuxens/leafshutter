import unittest

from theming_changes import names, removed


class ThemingChangesTest(unittest.TestCase):
    def test_finds_variables_and_classes(self):
        text = "| `--bg` | `#fff` |\n| `.ls-page`, `.ls-page-title` | x |\n"
        self.assertEqual(names(text), {"--bg", ".ls-page", ".ls-page-title"})

    def test_reports_only_what_is_gone(self):
        before = "`--bg` `.ls-old` `.ls-page`"
        after = "`--bg` `.ls-page` `.ls-new`"
        self.assertEqual(removed(before, after), [".ls-old"])


if __name__ == "__main__":
    unittest.main()
