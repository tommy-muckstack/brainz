"""Check wiki export and the optional single-file Git backup using synthetic data."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class ExportTests(unittest.TestCase):
    def test_export_only_stages_selected_board(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            (root / ".gitignore").write_text("/Canvases/\n/.brainz/boards/\n")
            boards = root / "Canvases"
            boards.mkdir()
            (boards / "Other.brainzboard").write_text("{}")
            (boards / "Flow.brainzboard.legacy").write_text("old")
            board = {"format": "brainz-whiteboard", "version": 3, "title": "Flow: A",
                     "updatedAt": 1797872400000, "boxes": [
                         {"id": "b", "text": "Last", "x": 120, "y": 170, "c": 13},
                         {"id": "a", "text": "First", "x": 340, "y": 0, "c": 0}],
                     "lines": [{"a": "a", "b": "b", "arrow": False}]}
            (boards / "Flow.brainzboard").write_text(json.dumps(board))
            command = [sys.executable, "-I", str(Path(__file__).with_name("export_canvases.py").resolve())]
            subprocess.run(command + ["--track", "Canvases/Flow.brainzboard"], cwd=root, check=True)
            tracked = subprocess.check_output(["git", "ls-files"], cwd=root, text=True)
            self.assertEqual(tracked, "Canvases/Flow.brainzboard\n")
            md = (root / "wiki/canvases/flow-a.md").read_text()
            for part in ['title: "Flow: A"', "tags: [canvas]", "flowchart LR", 'n0["First"]',
                         "n0 --- n1", "Last (orange)", "First — Last"]:
                self.assertIn(part, md)


if __name__ == "__main__":
    unittest.main()
