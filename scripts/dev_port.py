#!/usr/bin/env python3
"""Print the Tauri configuration override that gives one dev run its own port.

`tauri dev` merges a `--config` document over `tauri.conf.json`, so the
dev-server port need not be a number every checkout shares. This picks a
free loopback port and prints the override that moves everything that
names the committed dev port onto it:

- `build.devUrl`, the address the shell loads;
- the dev CSP, which allows that address and its WebSocket; and
- `build.beforeDevCommand`, which starts Vite on that port and refuses
  to take another (`--strictPort`), so Vite and the shell cannot
  disagree.

Nothing else is overridden, and the release configuration is untouched.
"""
import json
from pathlib import Path
import socket
import sys
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]
COMMITTED = ROOT / "apps" / "desktop" / "src-tauri" / "tauri.conf.json"


def free_port():
    """A loopback port nothing holds right now, chosen by the system."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def override(port, committed):
    """The `--config` document that moves the committed dev port to `port`."""
    url = urlsplit(committed["build"]["devUrl"])
    before, after = f"{url.hostname}:{url.port}", f"{url.hostname}:{port}"
    dev_csp = committed["app"]["security"]["devCsp"]
    if before not in dev_csp:
        raise ValueError(f"the dev CSP does not name the dev server {before}")
    return {
        "build": {
            "devUrl": f"{url.scheme}://{after}",
            "beforeDevCommand": f"{committed['build']['beforeDevCommand']} --port {port} --strictPort",
        },
        "app": {"security": {"devCsp": dev_csp.replace(before, after)}},
    }


def main():
    committed = json.loads(COMMITTED.read_text())
    print(json.dumps(override(free_port(), committed)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
