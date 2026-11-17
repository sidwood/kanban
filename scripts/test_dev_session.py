"""`just dev` keeps a development session to its own data directory.

The recipes are read through `just --evaluate` and `just --dry-run`, so
nothing here starts the desktop shell or a Core.
"""
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
DEV_DATA_DIR = ROOT / "temp" / "dev-data"


def just(*arguments):
    result = subprocess.run(["just", *arguments], cwd=ROOT, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    return result


def dry_run(recipe):
    return just("--dry-run", recipe).stderr.splitlines()


class DevelopmentSessionTests(unittest.TestCase):
    def test_the_dev_data_directory_is_this_checkouts_temp_dev_data(self):
        evaluated = just("--evaluate", "dev_data_dir").stdout.strip()

        self.assertEqual(evaluated, str(DEV_DATA_DIR))
        self.assertTrue(Path(evaluated).is_absolute())

    def test_temp_is_ignored_so_the_dev_data_never_reaches_a_commit(self):
        ignored = subprocess.run(["git", "check-ignore", "--quiet", str(DEV_DATA_DIR / "kanban.sqlite")], cwd=ROOT)

        self.assertEqual(ignored.returncode, 0)

    def test_dev_creates_the_directory_and_names_it_before_the_shell_starts(self):
        script = dry_run("dev")
        make = f'mkdir -p "{DEV_DATA_DIR}"'
        export = f'export KANBAN_DEV_DATA_DIR="{DEV_DATA_DIR}"'
        launch = next(index for index, line in enumerate(script) if "pnpm --filter desktop" in line)

        self.assertIn(make, script)
        self.assertIn(export, script)
        self.assertLess(script.index(make), launch)
        self.assertLess(script.index(export), launch)


if __name__ == "__main__":
    unittest.main()
