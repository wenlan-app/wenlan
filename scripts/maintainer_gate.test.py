#!/usr/bin/env python3
"""Unit tests for scripts/maintainer_gate.py and the shipped rule file."""
import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("maintainer_gate", ROOT / "scripts/maintainer_gate.py")
gate = importlib.util.module_from_spec(SPEC)
sys.modules["maintainer_gate"] = gate
SPEC.loader.exec_module(gate)
RULES = gate.parse_rules((ROOT / ".github/maintainer-gate.txt").read_text())


def check(files, added=None, labels=()):
    return gate.evaluate(RULES, files, added or {}, set(labels))


class MaintainerGate(unittest.TestCase):
    def test_ordinary_ui_change_merges_on_its_own(self):
        self.assertEqual(check(["app/ui/pages/Rules.tsx", "crates/wenlan-core/src/rulesync_renderer.rs"]), [])

    def test_docs_and_scripts_merge_on_their_own(self):
        self.assertEqual(check(["AGENTS.md", "scripts/dev-channel.sh"]), [])

    def test_release_files_wait(self):
        reasons = check(["version.txt", ".github/workflows/release.yml"])
        self.assertEqual(len(reasons), 1)
        self.assertIn("release", reasons[0])

    def test_auth_file_waits(self):
        self.assertIn("security", check(["crates/wenlan-server/src/team_auth.rs"])[0])

    def test_test_files_never_wait(self):
        self.assertEqual(check(["crates/wenlan-server/src/team_auth_test.rs",
                                "crates/wenlan-cli/tests/login.rs"]), [])

    def test_migration_waits(self):
        self.assertIn("data", check(["crates/wenlan-core/src/migrations/m42.rs"])[0])

    def test_schema_line_in_db_waits_but_other_db_edits_do_not(self):
        path = "crates/wenlan-core/src/db.rs"
        self.assertIn("data", check([path], {path: ["+ALTER TABLE pages ADD COLUMN x"]})[0])
        self.assertEqual(check([path], {path: ["+let rows = query(conn).await?;"]}), [])

    def test_new_recursive_delete_waits(self):
        path = "crates/wenlan-core/src/pages.rs"
        self.assertIn("data", check([path], {path: ["+std::fs::remove_dir_all(&dir)?;"]})[0])

    def test_added_access_check_merges_on_its_own(self):
        path = "crates/wenlan-server/src/pages.rs"
        self.assertEqual(check([path], {path: ["+    require_person(&caller)?;"]}), [])

    def test_ci_time_limit_waits(self):
        self.assertIn("CI time limit", check([".github/ci-time-budget.txt"])[0])
        self.assertIn("CI time limit", check(["scripts/ci_native_lane.py"])[0])
        path = ".github/workflows/ci.yml"
        self.assertIn("CI time limit", check([path], {path: ["-          python3 scripts/ci_time_budget.py jobs"]})[0])
        self.assertEqual(check([path], {path: ["+          python3 scripts/ci_time_budget.py jobs"]}), [])

    def test_reviewer_label_waits(self):
        self.assertIn("direction", check(["app/ui/App.tsx"], labels=["needs-maintainer"])[0])

    def test_added_lines_follow_their_file(self):
        diff = (
            "diff --git a/x b/x\n--- a/x\n+++ b/crates/a.rs\n@@ -1 +1 @@\n+one\n"
            "diff --git a/y b/y\n--- a/y\n+++ /dev/null\n@@ -1 +0,0 @@\n"
        )
        self.assertEqual(gate.changed_lines(diff), {"crates/a.rs": ["+one"], "y": []})

    def test_removed_access_check_waits(self):
        diff = "--- a/crates/wenlan-server/src/pages.rs\n+++ b/crates/wenlan-server/src/pages.rs\n@@ -3 +2,0 @@\n-    require_person(&caller)?;\n"
        path = "crates/wenlan-server/src/pages.rs"
        self.assertIn("security", check([path], gate.changed_lines(diff))[0])

    def test_saved_key_and_team_join_changes_wait(self):
        # The lines of #1789 that passed the gate before these rules.
        config = "crates/wenlan-server/src/config_routes.rs"
        self.assertIn("security", check([config], {config: ["+                cfg.external_llm_api_key = None;"]})[0])
        self.assertEqual(check([config], {config: ["+            cfg.synthesis_model = Some(v);"]}), [])
        team = "crates/wenlan-server/src/team_routes.rs"
        self.assertIn("security", check([team], {team: ["+pub(crate) fn joining_person(headers: &HeaderMap)"]})[0])
        self.assertEqual(check([team], {team: ["+    let name = space_label(&space);"]}), [])
        library = "crates/wenlan-server/src/team_library_routes.rs"
        self.assertIn("security", check([library], {library: ["-    human(&state, &member)?;"]})[0])

    def test_removed_person_guard_waits(self):
        path = "crates/wenlan-server/src/notes.rs"
        for line in ("-    if !caller_is_person(headers) {", "-    require_local_reader(&headers)?;"):
            self.assertIn("security", check([path], {path: [line]})[0])

    def test_new_typed_yes_as_the_person_waits(self):
        cli = "crates/wenlan-cli/src/commands/page_tools.rs"
        self.assertTrue(check([cli], {cli: ["+    let person = confirm_is_the_persons("]}))

    def test_renaming_or_hiding_a_change_still_waits(self):
        guarded = "crates/wenlan-core/src/team.rs"
        for hide in ("rename", "attributes"):
            with self.subTest(hide), tempfile.TemporaryDirectory() as repo:
                def git(*args):
                    subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false",
                                    *args], cwd=repo, check=True, capture_output=True)
                git("init")
                for name, text in ((guarded, "team\n" * 9), ("crates/a.rs", "a\n"),
                                   (".github/maintainer-gate.txt", (ROOT / ".github/maintainer-gate.txt").read_text())):
                    (Path(repo) / name).parent.mkdir(parents=True, exist_ok=True)
                    (Path(repo) / name).write_text(text)
                git("add", ".")
                git("commit", "-m", "base")
                if hide == "rename":
                    git("mv", guarded, "crates/other.rs")
                else:
                    (Path(repo) / ".gitattributes").write_text("*.rs -diff\n")
                    (Path(repo) / "crates/a.rs").write_text("api_key\n")
                (Path(repo) / "image.png").write_bytes(b"\x89\xff\n")
                git("add", ".")
                git("commit", "-m", "change")
                run = subprocess.run([sys.executable, ROOT / "scripts/maintainer_gate.py", "--base", "HEAD^",
                                      "--head", "HEAD"], cwd=repo, capture_output=True, text=True)
                self.assertEqual(run.returncode, 1, run.stdout + run.stderr)

    def test_exact_path_rules_name_files_that_exist(self):
        # A renamed file would otherwise drop out of the gate unseen.
        for rule in RULES:
            if rule.kind == "path" and "*" not in rule.glob:
                self.assertTrue((ROOT / rule.glob).exists(), rule.glob)

    def test_bad_rule_is_refused(self):
        with self.assertRaises(ValueError):
            gate.parse_rules("path nope foo\n")


if __name__ == "__main__":
    unittest.main()
