import json
import unittest

from check_edge_build import can_update_edge


def runs(push, dispatch):
    def run(arguments, text=True):
        endpoint = arguments[-1]
        newest = push if "event=push" in endpoint else dispatch
        return json.dumps({"workflow_runs": [newest] if newest else []})

    return run


class EdgeTest(unittest.TestCase):
    def test_newest_main_run_moves_edge(self):
        run = runs({"id": 50, "run_number": 9}, {"id": 40, "run_number": 8})
        self.assertTrue(can_update_edge("o/r", "50", run=run))

    def test_an_older_run_does_not(self):
        run = runs({"id": 50, "run_number": 9}, {"id": 60, "run_number": 10})
        self.assertFalse(can_update_edge("o/r", "50", run=run))

    def test_no_main_build_is_an_error(self):
        with self.assertRaises(ValueError):
            can_update_edge("o/r", "1", run=runs(None, None))


if __name__ == "__main__":
    unittest.main()
