#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Unit tests for scripts/scratch-run.py. Nothing here writes to the real home
unless the guard is broken on a Mac, and then one empty file, removed again."""

from __future__ import annotations

import importlib.util
import json
import os
import pwd
import subprocess
import sys
import tempfile
import threading
import unittest
import uuid
from datetime import datetime, timedelta, timezone
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from unittest import mock

SCRIPT = Path(__file__).with_name("scratch-run.py")
REAL_HOME = Path(pwd.getpwuid(os.getuid()).pw_dir)
spec = importlib.util.spec_from_file_location("scratch_run", SCRIPT)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)
MAY_RUN = sys.platform == "darwin" or not guard.real_library(REAL_HOME)


class ScratchRun(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory(prefix="scratch run ")
        self.addCleanup(folder.cleanup)
        self.copy = Path(os.path.realpath(folder.name))
        self.home = self.copy / "ai-tools" / "home"
        self.home.mkdir(parents=True)
        self.says = {"data_root": str(self.copy / "data"), "path": str(self.copy / "data/pages")}
        test = self

        class Daemon(BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                body = json.dumps(test.says).encode()
                self.send_response(200)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_: object) -> None:
                pass

        server = HTTPServer(("127.0.0.1", 0), Daemon)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.host = f"http://127.0.0.1:{server.server_port}"

    def write_env(self, **changed: str) -> None:
        env = {
            "HOME": str(self.home),
            "WENLAN_DATA_DIR": str(self.copy / "data"),
            "WENLAN_DEV_STATE_DIR": str(self.copy),
            "CODEX_HOME": str(self.home / ".codex"),
            "WENLAN_HOST": self.host,
            **changed,
        }
        lines = [f"export {name}='{value}'" for name, value in env.items()]
        (self.copy / "scratch.env").write_text("# made up\n" + "\n".join(lines) + "\n")

    def run_it(self, code: str, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, SCRIPT, self.copy, "--", sys.executable, "-c", code],
            capture_output=True,
            text=True,
            cwd=cwd,
            env={**os.environ, "WENLAN_SPACE": "real", "CLAUDE_CONFIG_DIR": "/real"},
        )

    def refused(self, why: str) -> None:
        ran = self.run_it("print('it ran')")
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("REFUSING", ran.stderr)
        self.assertIn(why, ran.stderr)
        self.assertNotIn("it ran", ran.stdout)

    @unittest.skipUnless(MAY_RUN, "a real library is on this computer")
    def test_the_command_gets_the_scratch_home_and_nothing_of_the_callers(self) -> None:
        self.write_env()
        ran = self.run_it("import json, os; print(json.dumps([dict(os.environ), os.getcwd()]))")
        self.assertEqual(ran.returncode, 0, ran.stderr)
        env, folder = json.loads(ran.stdout)
        self.assertEqual(env["HOME"], str(self.home))
        self.assertEqual(folder, str(self.home))
        self.assertEqual(env["WENLAN_NO_AUTOSTART"], "1")
        self.assertNotIn("WENLAN_SPACE", env)
        self.assertNotIn("CLAUDE_CONFIG_DIR", env)
        project = self.copy / "project"
        project.mkdir()
        ran = self.run_it("import os; print(os.getcwd())", cwd=project)
        self.assertEqual(ran.stdout.strip(), str(project))

    def test_no_env_file_runs_nothing(self) -> None:
        self.refused("scratch.env is missing")

    def test_a_folder_outside_the_copy_runs_nothing(self) -> None:
        for name in ("HOME", "CODEX_HOME", "WENLAN_DATA_DIR", "CLAUDE_CONFIG_DIR"):
            with self.subTest(name):
                self.write_env(**{name: str(REAL_HOME)})
                self.refused(f"{name} is not inside")

    def test_a_link_out_of_the_copy_runs_nothing(self) -> None:
        (self.copy / "link").symlink_to(REAL_HOME)
        self.write_env(HOME=str(self.copy / "link"))
        self.refused("HOME is not inside")

    def test_another_daemon_runs_nothing(self) -> None:
        self.write_env()
        for name in ("data_root", "path"):
            with self.subTest(name):
                was, self.says[name] = self.says[name], str(REAL_HOME / ".wenlan")
                self.refused("inside")
                self.says[name] = ""
                self.refused("inside")
                self.says[name] = was

    def test_no_daemon_runs_nothing(self) -> None:
        self.write_env(WENLAN_HOST="http://127.0.0.1:1")
        self.refused("did not answer")

    def test_the_real_port_runs_nothing(self) -> None:
        self.write_env(WENLAN_HOST="http://127.0.0.1:7878")
        self.refused("the real Wenlan's")

    def test_a_real_library_is_seen(self) -> None:
        for folder in (".wenlan", ".local/share/wenlan"):
            (self.home / folder).mkdir(parents=True)
            self.assertEqual(guard.real_library(self.home), str(self.home / folder))
            (self.home / folder).rmdir()

    def test_the_real_home_is_never_a_copy(self) -> None:
        ran = subprocess.run(
            [sys.executable, SCRIPT, REAL_HOME, "--", "true"], capture_output=True, text=True
        )
        self.assertIn("holds the real home folder", ran.stderr)

    def own_login(self, *command: str, path: str = "") -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, SCRIPT, "--own-login", self.copy, "--", *command],
            capture_output=True,
            text=True,
            env={**os.environ, "PATH": f"{path}:{os.environ['PATH']}"},
        )

    @unittest.skipIf(sys.platform == "darwin", "a Mac can block writes")
    def test_own_login_needs_the_write_block(self) -> None:
        self.write_env()
        self.assertIn("only a Mac has", self.own_login("codex", "exec").stderr)

    def allowed(self, command: list[str], renewed: str | None) -> str:
        """What --own-login says to this command on a Mac: "" or the refusal."""
        login = self.copy / "person/.codex/auth.json"
        login.parent.mkdir(parents=True, exist_ok=True)
        login.write_text(json.dumps({"last_refresh": renewed} if renewed else {}))
        with mock.patch.object(guard.sys, "platform", "darwin"):
            try:
                guard.check_own_login(self.copy / "person", command)
            except SystemExit as error:
                return str(error)
        return ""

    def test_own_login_starts_only_a_chat_that_keeps_nothing(self) -> None:
        now = datetime.now(timezone.utc)
        fresh = now.strftime("%Y-%m-%dT%H:%M:%S.123456789Z")
        chat = ["codex", "exec", *guard.OWN_LOGIN_FLAGS, "hello"]
        self.assertEqual(self.allowed(chat, fresh), "")
        self.assertEqual(self.allowed(["codex", "login", "status"], fresh), "")
        for command in (
            ["wenlan", "setup"],
            ["codex", "logout"],
            ["codex", "login"],
            ["codex", "mcp", "add"],
            ["claude", "-p"],
            ["sh", "-c", "true"],
        ):
            self.assertIn("does not start", self.allowed(command, fresh), command)
        for flag in guard.OWN_LOGIN_FLAGS:
            self.assertIn(flag, self.allowed([a for a in chat if a != flag], fresh))
        old = (now - timedelta(days=7)).isoformat()
        self.assertIn("about to renew", self.allowed(chat, old))
        self.assertIn("does not say", self.allowed(chat, None))

    @unittest.skipUnless(sys.platform == "darwin", "the write block is macOS only")
    def test_own_login_may_write_only_the_login_file(self) -> None:
        home = self.copy / "person"
        (home / ".codex").mkdir(parents=True)
        inside = home / "copy"
        inside.mkdir()
        block = guard.profile(home, inside, own_login=True)
        for name, ok in (("auth.json", True), ("history.jsonl", False), ("config.toml", False)):
            ran = subprocess.run(
                [guard.SANDBOX, "-p", block, "/usr/bin/touch", home / ".codex" / name]
            )
            self.assertEqual(ran.returncode == 0, ok, name)

    @unittest.skipUnless(sys.platform == "darwin", "the write block is macOS only")
    def test_a_mac_blocks_the_real_home_port_and_services(self) -> None:
        self.write_env()
        real = REAL_HOME / f".scratch-run-test-{uuid.uuid4().hex}"
        self.addCleanup(lambda: real.unlink(missing_ok=True))
        ran = self.run_it(f"open({str(real)!r}, 'w')")
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn("Operation not permitted", ran.stderr)
        self.assertFalse(real.exists())
        (self.home / "link").symlink_to(REAL_HOME)
        ran = self.run_it(f"open({str(self.home / 'link' / real.name)!r}, 'w')")
        self.assertIn("Operation not permitted", ran.stderr)
        self.assertFalse(real.exists())
        for program in guard.OUTSIDE:
            ran = self.run_it(f"import subprocess; subprocess.run([{program!r}])")
            self.assertIn("Operation not permitted", ran.stderr, program)
        reach = "import socket; socket.create_connection(('127.0.0.1', {}), 2); print('reached')"
        ran = self.run_it(reach.format(7878))
        self.assertIn("Operation not permitted", ran.stderr)
        ran = self.run_it(reach.format(self.host.rsplit(":", 1)[1]))
        self.assertIn("reached", ran.stdout, ran.stderr)
        ran = self.run_it("open('mine', 'w').write('x'); print('kept')")
        self.assertIn("kept", ran.stdout, ran.stderr)
        self.assertTrue((self.home / "mine").exists())


if __name__ == "__main__":
    unittest.main()
