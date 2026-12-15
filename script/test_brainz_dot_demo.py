import json
import subprocess
import sys
import tempfile
import time
import unittest
import uuid
from pathlib import Path


class DotDemoTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.snapshot = self.root / "inbox.json"
        self.command = [
            sys.executable,
            str(Path(__file__).with_name("brainz-dot-demo.py")),
            "--root", str(self.root),
        ]

    def test_leaves_bridge_inbox_unchanged(self):
        initial = '{"version":1,"mode":"bridge","items":[]}'
        self.snapshot.write_text(initial)
        result = subprocess.run(self.command, capture_output=True, timeout=5)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.snapshot.read_text(), initial)

    def test_demo_lifecycle(self):
        outbox = self.root / "demo-outbox"
        outbox.mkdir()
        live = self.root / "outbox"
        live.mkdir()
        untouched = live / "unrelated.json"
        untouched.write_text("{}")

        def queue(action, **fields):
            request_id = str(uuid.uuid4())
            temporary = outbox / "pending"
            temporary.write_text(json.dumps({
                "version": 1, "id": request_id, "action": action, **fields,
            }))
            temporary.replace(outbox / f"{request_id}.json")
            return request_id

        def wait_for(predicate):
            deadline = time.monotonic() + 5
            while time.monotonic() < deadline:
                self.assertIsNone(process.poll())
                if self.snapshot.exists():
                    inbox = json.loads(self.snapshot.read_text())
                    self.assertEqual(inbox["mode"], "demo")
                    items = {item["id"]: item for item in inbox["items"]}
                    if predicate(items):
                        return items
                time.sleep(0.05)
            self.fail("Demo did not publish the expected state")

        with subprocess.Popen(self.command, stdout=subprocess.DEVNULL) as process:
            try:
                samples = wait_for(lambda items: len(items) == 5)
                self.assertEqual({item["status"] for item in samples.values()},
                                 {"working", "needs_you", "ready"})
                task = queue("start", instruction="Review sample", project_id="growth")
                wait_for(lambda items: items.get(task, {}).get("status") == "working")
                queue("steer", task_id=task, instruction="Focus on examples")
                wait_for(lambda items: "Direction received" in items[task]["milestone"])
                queue("stop", task_id=task)
                result = wait_for(lambda items: items[task]["status"] == "stopped")
                self.assertEqual(result[task]["project_id"], "growth")
                for key, item in samples.items():
                    self.assertEqual(result[key], item)
                self.assertEqual(untouched.read_text(), "{}")
            finally:
                process.terminate()


if __name__ == "__main__":
    unittest.main()
