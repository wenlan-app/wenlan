#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run one command on a scratch setup, and never on this person's real one.

    scripts/scratch-run.py <copy dir> -- <command> [args]

<copy dir> is what `real-data-daemon.sh` was started on. On 2026-12-29 a script
sourced a `scratch.env` that was never written, went on, and `wenlan setup`
changed the maintainer's real Codex settings. So this does not rely on the
caller's shell: it reads the file itself, refuses before starting anything
unless every folder is inside the copy and the daemon there says the same, and
starts the command with a clean environment, in the caller's folder when that is
inside the copy and in the scratch home otherwise.

On a Mac the command also cannot write in the real home outside the copy, reach the
real Wenlan's port, or run the programs that act outside the block (OUTSIDE).
Elsewhere nothing blocks a write, so it refuses where it sees a real library. Without
one the command runs, and could still change real AI-tool settings through a full path.
It guards against an accident, not against a program that tries to get out: a command
can still read the real library, and PATH is the caller's.
Not seen: a real library in a folder or on a port the person chose, while it is off.
"""

from __future__ import annotations

import json
import os
import pwd
import re
import shlex
import shutil
import socket
import sys
import urllib.request
from pathlib import Path

INSIDE = ("HOME", "WENLAN_DATA_DIR", "WENLAN_DEV_STATE_DIR", "CODEX_HOME")
KEEP = ("PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "USER", "LOGNAME", "SHELL")
SANDBOX = "/usr/bin/sandbox-exec"
REAL_PORT = 7878
REAL_LIBRARY = (
    ".wenlan",
    ".local/share/wenlan",
    "Library/Application Support/wenlan",
    # Not all of ~/Wenlan: on a Mac that is ~/wenlan too, maybe this checkout.
    "Wenlan/pages",
    "Wenlan/memories",
    "Wenlan/rules",
    "Wenlan/skills",
    "Wenlan/spaces",
    "Wenlan/agents",
    "Wenlan/connectors",
    "Wenlan/sources",
    "Wenlan/knowledge",
    "Wenlan/USER.md",
    "Wenlan/.wenlan",
)
# Each asks a system service to act, and that service is not held by the block.
# /usr/bin/security does too, but an AI tool reads its own login through it.
OUTSIDE = (
    "/bin/launchctl",
    "/usr/bin/open",
    "/usr/bin/osascript",
    "/usr/bin/defaults",
)


def refuse(why: str) -> None:
    sys.exit(f"REFUSING: {why}. Nothing was run.")


def read_env(copy: Path) -> dict[str, str]:
    path = copy / "scratch.env"
    if not path.is_file():
        refuse(f"{path} is missing, so the scratch daemon never started")
    env = {}
    for line in path.read_text("utf-8").splitlines():
        if line.startswith("export "):
            name, _, value = line[len("export ") :].partition("=")
            env[name] = "".join(shlex.split(value))
    return env


def within(path: str, folder: Path) -> bool:
    real = Path(os.path.realpath(path))
    return real == folder or folder in real.parents


def answer(host: str, path: str, field: str) -> str:
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(host + path, timeout=5) as reply:
            return str(json.load(reply).get(field) or "")
    except (OSError, ValueError) as error:
        refuse(f"the scratch daemon at {host} did not answer {path} ({error})")
        raise AssertionError from error


def real_library(home: Path) -> str:
    """What shows that this person has a real Wenlan here, or nothing."""
    for folder in REAL_LIBRARY:
        if (home / folder).exists():
            return str(home / folder)
    with socket.socket() as probe:
        probe.settimeout(2)
        if probe.connect_ex(("127.0.0.1", REAL_PORT)) == 0:
            return f"port {REAL_PORT}"
    return ""


def profile(home: Path, copy: Path) -> str:
    """The last rule that matches wins, so the copy may be inside the home."""
    quoted = [json.dumps(str(path), ensure_ascii=False) for path in (home, copy)]
    outside = "".join(f'(literal "{path}")' for path in OUTSIDE)
    return (
        "(version 1)(allow default)"
        f"(deny file-write* (subpath {quoted[0]}))"
        f"(allow file-write* (subpath {quoted[1]}))"
        f"(deny process-exec* {outside})"
        f'(deny network-outbound (remote tcp "*:{REAL_PORT}"))'
    )


def main(args: list[str]) -> None:
    if len(args) < 3 or args[1] != "--":
        sys.exit("usage: scratch-run.py <copy dir> -- <command> [args]")
    copy = Path(os.path.realpath(args[0]))
    command = args[2:]
    # From the account, not from HOME, which may already be wrong.
    home = Path(os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir))
    if copy == home or copy in home.parents:
        refuse(f"{copy} holds the real home folder")
    for real in REAL_LIBRARY:
        library = Path(os.path.realpath(home / real))
        if within(str(copy), library) or within(str(library), copy):
            refuse(f"{copy} is the real library in {library}")
    given = read_env(copy)
    for name in given:
        if name not in INSIDE and not name.startswith("WENLAN_"):
            refuse(f"scratch.env sets {name}, which no scratch daemon writes")
    folders = {name for name in given if name.endswith(("_DIR", "_HOME"))}
    for name in sorted(folders | set(INSIDE)):
        if not given.get(name) or not within(given[name], copy):
            refuse(f"{name} is not inside {copy}")
    host = given.get("WENLAN_HOST", "")
    port = re.fullmatch(r"http://127\.0\.0\.1:([1-9][0-9]{0,4})", host)
    if not port:
        refuse("WENLAN_HOST is not http://127.0.0.1:<port>")
    if int(port[1]) == REAL_PORT:
        refuse(f"port {REAL_PORT} is the real Wenlan's")
    if not within(answer(host, "/api/health", "data_root") or "/", copy):
        refuse(f"the daemon at {host} does not keep its data inside {copy}")
    if not within(answer(host, "/api/knowledge/path", "path") or "/", copy):
        refuse(f"the daemon at {host} does not keep its pages inside {copy}")

    env = {name: os.environ[name] for name in KEEP if name in os.environ}
    env.update(given, WENLAN_NO_AUTOSTART="1", TMPDIR=str(copy / "tmp"))
    if not within(str(copy / "tmp"), copy):
        refuse(f"{copy / 'tmp'} is a link out of the copy")
    (copy / "tmp").mkdir(exist_ok=True)
    found = shutil.which(command[0], path=env.get("PATH"))
    if not found:
        refuse(f"{command[0]} was not found")
    command = [os.path.abspath(found), *command[1:]]
    if sys.platform == "darwin":
        if not os.path.exists(SANDBOX):
            refuse(f"{SANDBOX} is missing, so writes to the real home can't be blocked")
        command = [SANDBOX, "-p", profile(home, copy), *command]
    elif real := real_library(home):
        refuse(f"a real library is here ({real}), and only a Mac can block writes to it")
    if not within(os.getcwd(), copy):
        os.chdir(given["HOME"])
    os.execve(command[0], command, env)


if __name__ == "__main__":
    main(sys.argv[1:])
