"""Each `just dev` run takes its own dev-server port.

The committed configuration keeps its default dev port, in the dev URL
and in Vite's own configuration, so `tauri dev` on its own still finds
its dev server; the override `dev_port.py` prints moves a single run off
it, in the dev URL, the dev CSP, and the Vite command together.
"""
import json
from pathlib import Path
import re
import socket
import subprocess
import sys
import unittest
from urllib.parse import urlsplit

from scripts import dev_port

ROOT = Path(__file__).resolve().parents[1]
DESKTOP = ROOT / "apps" / "desktop"
COMMITTED = json.loads(dev_port.COMMITTED.read_text())
COMMITTED_PORT = urlsplit(COMMITTED["build"]["devUrl"]).port

# What Vite would bind if started in the desktop app with no port on its
# command line, read the way Vite itself resolves its configuration.
RESOLVE_SERVER = """
import { resolveConfig } from 'vite'
const { server } = await resolveConfig({ logLevel: 'silent' }, 'serve')
console.log(JSON.stringify({ port: server.port, strictPort: server.strictPort }))
"""


def vite_server_defaults():
    result = subprocess.run(["node", "--input-type=module", "-e", RESOLVE_SERVER],
                            cwd=DESKTOP, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def printed_override():
    result = subprocess.run([sys.executable, str(ROOT / "scripts" / "dev_port.py")],
                            capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    return json.loads(result.stdout)


def port_of(override):
    return urlsplit(override["build"]["devUrl"]).port


class DevPortTests(unittest.TestCase):
    def test_vite_serves_the_committed_dev_url_port_when_given_no_port(self):
        server = vite_server_defaults()

        self.assertEqual(server["port"], COMMITTED_PORT)
        self.assertIs(server["strictPort"], True)

    def test_the_dev_url_the_vite_command_and_the_csp_name_the_same_port(self):
        override = printed_override()
        port = port_of(override)

        self.assertIsNotNone(port)
        self.assertRegex(override["build"]["beforeDevCommand"], rf"--port {port}\b")
        csp = override["app"]["security"]["devCsp"]
        self.assertIn(f"ws://localhost:{port}", csp)
        self.assertIn(f"http://localhost:{port}", csp)

    def test_vite_must_take_the_port_or_fail(self):
        command = printed_override()["build"]["beforeDevCommand"]

        self.assertIn("--strictPort", command)
        self.assertTrue(command.startswith(COMMITTED["build"]["beforeDevCommand"]))

    def test_the_run_does_not_keep_the_committed_port_anywhere(self):
        override = printed_override()

        self.assertNotEqual(port_of(override), COMMITTED_PORT)
        self.assertNotIn(f":{COMMITTED_PORT}", json.dumps(override))

    def test_the_dev_csp_differs_from_the_committed_one_only_in_the_port(self):
        override = printed_override()
        csp = override["app"]["security"]["devCsp"]

        restored = csp.replace(f"localhost:{port_of(override)}", f"localhost:{COMMITTED_PORT}")
        self.assertEqual(restored, COMMITTED["app"]["security"]["devCsp"])

    def test_only_the_dev_settings_are_overridden(self):
        override = printed_override()

        self.assertEqual(set(override), {"build", "app"})
        self.assertEqual(set(override["build"]), {"devUrl", "beforeDevCommand"})
        self.assertEqual(set(override["app"]), {"security"})
        self.assertEqual(set(override["app"]["security"]), {"devCsp"})

    def test_the_chosen_port_is_free_on_loopback(self):
        port = port_of(printed_override())

        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            probe.bind(("127.0.0.1", port))

    def test_a_port_another_process_holds_is_never_chosen(self):
        holders = []
        try:
            for _ in range(20):
                holder = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
                holder.bind(("127.0.0.1", 0))
                holder.listen()
                holders.append(holder)
            held = {holder.getsockname()[1] for holder in holders}

            chosen = {dev_port.free_port() for _ in range(20)}
        finally:
            for holder in holders:
                holder.close()

        self.assertEqual(chosen & held, set())

    def test_an_override_for_a_csp_that_does_not_name_the_dev_server_is_refused(self):
        committed = json.loads(json.dumps(COMMITTED))
        committed["app"]["security"]["devCsp"] = "default-src 'self'"

        with self.assertRaisesRegex(ValueError, "dev CSP"):
            dev_port.override(4000, committed)

    def test_the_dev_recipe_runs_tauri_with_that_override(self):
        recipe = subprocess.run(["just", "--dry-run", "dev"], cwd=ROOT, capture_output=True, text=True, timeout=60).stderr

        self.assertRegex(recipe, r"python3 scripts/dev_port\.py")
        self.assertRegex(recipe, r'tauri dev --config "\$dev_config"')


if __name__ == "__main__":
    unittest.main()
