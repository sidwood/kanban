#!/usr/bin/env python3
"""Stop the Core that serves one data directory, and no other.

A development session keeps its data in its own directory, so the Core
that owns that directory is the one the session started. It is stopped
with the product's own stop request on that directory's socket: the
stop warning is read, then confirmed. No other Core is named, found, or
signalled.

A directory nobody serves is not an error: there is nothing to stop.
"""
import argparse
import json
from pathlib import Path
import socket
import sys
import time
import uuid

SOCKET_FILE_NAME = "core.sock"
REQUEST_TIMEOUT_SECONDS = 10
STOP_WAIT_SECONDS = 30


class Refused(Exception):
    """The Core answered with a refusal, or with something unexpected."""


def request(socket_path, kind, operation, payload):
    """One request line out and one reply line back, as the Core speaks it."""
    frame = {"kind": kind, "operation": operation, "payload": payload}
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
        connection.settimeout(REQUEST_TIMEOUT_SECONDS)
        connection.connect(str(socket_path))
        connection.sendall((json.dumps(frame) + "\n").encode("utf-8"))
        reply = b""
        while b"\n" not in reply:
            chunk = connection.recv(65536)
            if not chunk:
                break
            reply += chunk
    line = reply.split(b"\n", 1)[0]
    if not line:
        raise Refused(f"{operation}: the Core closed the socket without a reply")
    answer = json.loads(line)
    if answer.get("kind") == "error":
        raise Refused(f"{operation}: {json.dumps(answer.get('error'))}")
    if answer.get("kind") != "response":
        raise Refused(f"{operation}: unexpected reply {answer.get('kind')!r}")
    return answer["payload"]


def serving(socket_path):
    """Whether something accepts connections on the socket."""
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as connection:
            connection.settimeout(REQUEST_TIMEOUT_SECONDS)
            connection.connect(str(socket_path))
        return True
    except (FileNotFoundError, ConnectionRefusedError):
        return False


def stop_core(data_dir, wait_seconds=STOP_WAIT_SECONDS):
    """Stop the Core serving `data_dir`. Returns True when one was stopped."""
    socket_path = Path(data_dir) / SOCKET_FILE_NAME
    try:
        warning = request(socket_path, "query", "service.stop_warning", {})
    except (FileNotFoundError, ConnectionRefusedError):
        return False
    response = request(socket_path, "command", "service.stop", {
        "mutation": {
            "optimistic_version": warning["version"],
            "idempotency_key": f"stop-core-{uuid.uuid4().hex}",
        },
        "instance_id": warning["instance_id"],
        "warning_id": warning["warning_id"],
        "confirmed": True,
    })
    if response.get("status") != "stop_requested":
        raise Refused(f"service.stop: unexpected status {response.get('status')!r}")
    deadline = time.monotonic() + wait_seconds
    while serving(socket_path):
        if time.monotonic() > deadline:
            raise Refused(f"the Core still serves {socket_path} {wait_seconds} seconds after its stop was accepted")
        time.sleep(0.05)
    return True


def main(arguments=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("data_dir", type=Path, help="the absolute data directory whose Core to stop")
    parsed = parser.parse_args(arguments)
    if not parsed.data_dir.is_absolute():
        parser.error("the data directory must be an absolute path")
    try:
        stopped = stop_core(parsed.data_dir)
    except (Refused, OSError, ValueError, KeyError) as failure:
        print(f"stop-core: {failure}", file=sys.stderr)
        return 1
    if stopped:
        print(f"stop-core: stopped the Core serving {parsed.data_dir}")
    else:
        print(f"stop-core: no Core is serving {parsed.data_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
