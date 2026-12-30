#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Run one command on a scratch setup, and never on this person's real one.

    scripts/scratch-run.py <copy dir> -- <command> [args]
    scripts/scratch-run.py --own-login <copy dir> -- codex exec ...

<copy dir> is what `real-data-daemon.sh` was started on. On 2026-12-29 a script
sourced a `scratch.env` that was never written, went on, and `wenlan setup`
changed the maintainer's real Codex settings. So this does not rely on the
caller's shell: it reads the file itself, refuses before starting anything
unless every folder is inside the copy and the daemon there says the same, and
starts the command with a clean environment, in the caller's folder when that is
inside the copy and in the scratch home otherwise.

On a Mac the command also cannot write in the real home outside the copy, reach the
real Wenlan's port, or run the programs that act outside the block (OUTSIDE).
--own-login is for one signed-in Codex chat, on a Mac only: Codex finds its login in the
real home, so it gets that home, with the same block on writing there. It must run with
OWN_LOGIN_FLAGS, so it keeps no chat there and skips the person's settings and hooks;
their ~/.codex/AGENTS.md is still read. Codex renews a login after about 8 days and must
save it, or the person is signed out: one near that age is refused, and Codex may write
that one file. Claude Code is not offered: its renewals in parallel can sign it out.
Elsewhere nothing blocks a write, so it refuses where it sees a real library. Without
one the command runs, and could still change real AI-tool settings through a full path.
Not seen: a real library in a folder or on a port the person chose, while it is off.
"""

from __future__ import annotations

import json
import os
import pwd
import shlex
import shutil
import socket
import sys
import urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path

INSIDE = ("HOME", "WENLAN_DATA_DIR", "WENLAN_DEV_STATE_DIR", "CODEX_HOME")
KEEP = ("PATH", "LANG", "LC_ALL", "LC_CTYPE", "TERM", "USER", "LOGNAME", "SHELL")
SANDBOX = "/usr/bin/sandbox-exec"
REAL_PORT = 7878
# Each asks a system service to act, and that service is not held by the block.
# /usr/bin/security does too, but an AI tool reads its own login through it.
OUTSIDE = (
    "/bin/launchctl",
    "/usr/bin/open",
    "/usr/bin/osascript",
    "/usr/bin/defaults",
)

OWN_LOGIN_FLAGS = ("--ephemeral", "--ignore-user-config", "--disable=hooks")
LOGIN_MAX_AGE = timedelta(days=6)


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
    for folder in (".wenlan", ".local/share/wenlan"):
        if (home / folder).exists():
            return str(home / folder)
    with socket.socket() as probe:
        probe.settimeout(2)
        if probe.connect_ex(("127.0.0.1", REAL_PORT)) == 0:
            return f"port {REAL_PORT}"
    return ""


def profile(home: Path, copy: Path, own_login: bool = False) -> str:
    """The last rule that matches wins, so the copy may be inside the home."""
    quoted = [json.dumps(str(path), ensure_ascii=False) for path in (home, copy)]
    outside = "".join(f'(literal "{path}")' for path in OUTSIDE)
    login = json.dumps(str(home / ".codex/auth.json"), ensure_ascii=False)
    return (
        "(version 1)(allow default)"
        f"(deny file-write* (subpath {quoted[0]}))"
        f"(allow file-write* (subpath {quoted[1]}))"
        + (f"(allow file-write* (literal {login}))" if own_login else "")
        + f"(deny process-exec* {outside})"
        f'(deny network-outbound (remote tcp "*:{REAL_PORT}"))'
    )


def check_own_login(home: Path, command: list[str]) -> None:
    if sys.platform != "darwin":
        refuse("--own-login needs the write block, which only a Mac has")
    if command != ["codex", "login", "status"]:
        if command[:2] != ["codex", "exec"]:
            refuse(f"--own-login does not start {' '.join(command[:2])}")
        for flag in OWN_LOGIN_FLAGS:
            if flag not in command[2:]:
                refuse(f"--own-login needs codex exec {flag}")
    try:
        login = json.loads((home / ".codex/auth.json").read_text("utf-8"))
        # To the second: an older Python cannot read the rest.
        renewed = datetime.fromisoformat(login["last_refresh"][:19])
        age = datetime.now(timezone.utc) - renewed.replace(tzinfo=timezone.utc)
    except (OSError, ValueError, KeyError, AttributeError, TypeError):
        refuse("Codex's login file does not say when it was renewed")
    if age > LOGIN_MAX_AGE:
        refuse("Codex is about to renew its login; use Codex once as usual first")


def main(args: list[str]) -> None:
    own_login = args[:1] == ["--own-login"]
    if own_login:
        args = args[1:]
    if len(args) < 3 or args[1] != "--":
        sys.exit("usage: scratch-run.py [--own-login] <copy dir> -- <command> [args]")
    copy = Path(os.path.realpath(args[0]))
    command = args[2:]
    # From the account, not from HOME, which may already be wrong.
    home = Path(os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir))
    if copy == home or copy in home.parents:
        refuse(f"{copy} holds the real home folder")
    if own_login:
        check_own_login(home, command)
    given = read_env(copy)
    folders = {name for name in given if name.endswith(("_DIR", "_HOME"))}
    for name in sorted(folders | set(INSIDE)):
        if not given.get(name) or not within(given[name], copy):
            refuse(f"{name} is not inside {copy}")
    host = given.get("WENLAN_HOST", "")
    if not host.startswith("http://127.0.0.1:"):
        refuse("WENLAN_HOST is not a daemon on this computer")
    if host.rstrip("/").endswith(f":{REAL_PORT}"):
        refuse(f"port {REAL_PORT} is the real Wenlan's")
    if not within(answer(host, "/api/health", "data_root") or "/", copy):
        refuse(f"the daemon at {host} does not keep its data inside {copy}")
    if not within(answer(host, "/api/knowledge/path", "path") or "/", copy):
        refuse(f"the daemon at {host} does not keep its pages inside {copy}")

    env = {name: os.environ[name] for name in KEEP if name in os.environ}
    env.update(given, WENLAN_NO_AUTOSTART="1", TMPDIR=str(copy / "tmp"))
    (copy / "tmp").mkdir(exist_ok=True)
    found = shutil.which(command[0], path=env.get("PATH"))
    if not found:
        refuse(f"{command[0]} was not found")
    command = [os.path.abspath(found), *command[1:]]
    if sys.platform == "darwin":
        if not os.path.exists(SANDBOX):
            refuse(f"{SANDBOX} is missing, so writes to the real home can't be blocked")
        command = [SANDBOX, "-p", profile(home, copy, own_login), *command]
    elif real := real_library(home):
        refuse(f"a real library is here ({real}), and only a Mac can block writes to it")
    if not within(os.getcwd(), copy):
        os.chdir(given["HOME"])
    if own_login:
        env["HOME"] = str(home)
        del env["CODEX_HOME"]
    os.execve(command[0], command, env)


if __name__ == "__main__":
    main(sys.argv[1:])
