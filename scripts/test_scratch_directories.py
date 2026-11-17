"""Scratch directories are recognisable, and a killed run's are swept.

Every temporary directory a Python script or test makes carries a
`kanban-` name prefix, and a test's carries `kanban-test-`, the prefix
the sweep (`just sweep-scratch`) looks for. `just check` runs that
sweep before the Rust tests.
"""
import ast
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
SWEPT_PREFIX = "kanban-test-"
MAKERS = {"TemporaryDirectory", "mkdtemp", "mkstemp", "NamedTemporaryFile", "SpooledTemporaryFile"}


def prefix_of(call):
    for keyword in call.keywords:
        if keyword.arg == "prefix" and isinstance(keyword.value, ast.Constant):
            return keyword.value.value
    return None


def scratch_calls(path):
    for node in ast.walk(ast.parse(path.read_text(), str(path))):
        if not isinstance(node, ast.Call):
            continue
        function = node.func
        name = function.attr if isinstance(function, ast.Attribute) else getattr(function, "id", None)
        if name in MAKERS:
            yield node.lineno, prefix_of(node)


def recipe(name):
    """The lines of one justfile recipe body."""
    lines = (ROOT / "justfile").read_text().splitlines()
    starts = [index for index, line in enumerate(lines) if line.startswith(name + ":") or line.startswith(name + " ")]
    if not starts:
        raise AssertionError(f"the justfile has no {name} recipe")
    start = starts[0]
    body = []
    for line in lines[start + 1:]:
        if line and not line.startswith((" ", "\t")):
            break
        body.append(line.strip())
    return [line for line in body if line]


class ScratchDirectoryTests(unittest.TestCase):
    def test_every_script_scratch_directory_has_a_recognisable_prefix(self):
        unnamed = []
        for path in sorted(SCRIPTS.rglob("*.py")):
            wanted = SWEPT_PREFIX if path.name.startswith("test_") else "kanban-"
            for line, prefix in scratch_calls(path):
                if not (prefix or "").startswith(wanted):
                    unnamed.append(f"{path.relative_to(ROOT)}:{line} needs prefix {wanted!r}, has {prefix!r}")
        self.assertEqual(unnamed, [])

    def test_the_sweep_recipe_runs_the_sweep_command(self):
        self.assertIn("cargo run --quiet -p kanban-scratch --bin sweep-scratch", recipe("sweep-scratch"))

    def test_check_sweeps_before_the_rust_tests(self):
        check = recipe("check")
        self.assertIn("just sweep-scratch", check)
        self.assertLess(check.index("just sweep-scratch"), check.index("cargo test --workspace"))


if __name__ == "__main__":
    unittest.main()
