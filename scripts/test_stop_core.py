"""`stop_core.py` stops the Core that serves one data directory.

The Cores here are real: `fake-core` serves a scratch data directory
through the same startup the managed core uses. Nothing touches the
default data directory.
"""
import json
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
STOP_CORE = ROOT / "scripts" / "stop_core.py"


def fake_core_binary():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=ROOT, text=True))
    binary = Path(metadata["target_directory"]) / "debug" / "fake-core"
    if not binary.is_file():
        raise AssertionError(f"{binary} is missing: run cargo build -p kanban-fake-core --bin fake-core")
    return binary


def just_dry_run(recipe):
    result = subprocess.run(["just", "--dry-run", recipe], cwd=ROOT, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    return result.stderr


def comment_above(recipe):
    """The comment lines directly above a recipe's name."""
    lines = (ROOT / "justfile").read_text().splitlines()
    start = next(index for index, line in enumerate(lines) if line.startswith(recipe + ":"))
    comment = []
    for line in reversed(lines[:start]):
        if not line.startswith("#"):
            break
        comment.append(line)
    return "\n".join(reversed(comment))


def serving(data_dir):
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.connect(str(data_dir / "core.sock"))
        return True
    except OSError:
        return False


class StopCoreTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.binary = fake_core_binary()

    def scratch(self):
        directory = tempfile.TemporaryDirectory(prefix="kanban-test-")
        self.addCleanup(directory.cleanup)
        return Path(directory.name).resolve()

    def start_core(self, data_dir):
        core = subprocess.Popen([str(self.binary), str(data_dir)],
                                stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(self.reap, core)
        deadline = time.monotonic() + 30
        while not serving(data_dir):
            self.assertIsNone(core.poll(), "the core exited before it served its socket")
            self.assertLess(time.monotonic(), deadline, "the core never served its socket")
            time.sleep(0.05)
        return core

    @staticmethod
    def reap(core):
        if core.poll() is None:
            core.kill()
        core.wait()

    def stop(self, data_dir):
        return subprocess.run([sys.executable, str(STOP_CORE), str(data_dir)],
                              capture_output=True, text=True, timeout=60)

    def test_it_stops_the_core_serving_the_directory(self):
        data_dir = self.scratch()
        core = self.start_core(data_dir)

        result = self.stop(data_dir)

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(core.wait(timeout=30), 0, "the core ends cleanly")
        self.assertFalse(serving(data_dir))
        self.assertIn("stopped the Core", result.stdout)

    def test_it_leaves_a_core_serving_another_directory_running(self):
        mine, other = self.scratch(), self.scratch()
        mine_core = self.start_core(mine)
        other_core = self.start_core(other)

        result = self.stop(mine)

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(mine_core.wait(timeout=30), 0)
        self.assertIsNone(other_core.poll(), "the other core was stopped")
        self.assertTrue(serving(other), "the other core stopped serving")

    def test_it_does_nothing_successfully_when_no_core_runs(self):
        bystander_dir = self.scratch()
        bystander = self.start_core(bystander_dir)
        empty = self.scratch()

        result = self.stop(empty)

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no Core is serving", result.stdout)
        self.assertIsNone(bystander.poll(), "an unrelated core was stopped")

    def test_it_does_nothing_successfully_for_a_directory_that_does_not_exist(self):
        result = self.stop(self.scratch() / "absent")

        self.assertEqual(result.returncode, 0, result.stderr)

    def test_it_does_nothing_successfully_when_a_stopped_core_left_its_socket(self):
        data_dir = self.scratch()
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stale:
            stale.bind(str(data_dir / "core.sock"))
        self.assertTrue((data_dir / "core.sock").exists())

        result = self.stop(data_dir)

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no Core is serving", result.stdout)

    def test_it_refuses_a_relative_data_directory(self):
        result = subprocess.run([sys.executable, str(STOP_CORE), "temp/dev-data"],
                                capture_output=True, text=True, timeout=60)

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("absolute", result.stderr)


class StopCoreRecipeTests(unittest.TestCase):
    def test_stop_core_stops_the_core_that_owns_the_dev_data_directory(self):
        script = just_dry_run("stop-core")

        self.assertIn(f'scripts/stop_core.py "{ROOT / "temp" / "dev-data"}"', script)

    def test_stop_core_never_signals_processes_by_name(self):
        script = just_dry_run("stop-core")

        self.assertNotRegex(script, r"kill")

    def test_the_stop_core_comment_names_no_tracker_issue(self):
        comment = comment_above("stop-core")

        self.assertTrue(comment, "the recipe has a comment")
        self.assertIsNone(re.search(r"\b[A-Z]{2,}-[A-Z]*\d+\b", comment), comment)


if __name__ == "__main__":
    unittest.main()
