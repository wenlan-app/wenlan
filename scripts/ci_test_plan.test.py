#!/usr/bin/env python3
"""Contract tests for fail-closed differential Rust test planning."""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from fnmatch import fnmatchcase
from pathlib import Path

from ci_test_plan import (
    APP_JOB_FILES,
    APP_JOB_PREFIXES,
    PlanError,
    _require_filterset_match,
    _run_macos_archive,
    affected_package_names,
    archive_command_for,
    build_plan,
    build_platform_plan,
    clippy_command_for,
    command_groups_for,
    local_test_commands_for,
    macos_archive_commands_for,
    macos_archive_run_commands_for,
    required_suite_outputs,
)


WORKSPACE_ROOT = "/repo"
M5_READER_PATHS = (
    "scripts/m5-reader-sweep.py",
    "crates/wenlan-core/AGENTS.md",
    "crates/wenlan-core/contracts/m5-reader-manifest-inventory.md",
)
M5_READER_FILTERSET = (
    "package(wenlan-core) & "
    "test(/^drift_guard::m5_reader_inventory_matches_current_tree$/)"
)
RUST_SUITE_OUTPUTS = (
    "workspace-lib-required",
    "cli-server-integration-required",
    "core-integration-required",
    "contract-integration-required",
    "canonical-smokes-required",
    "canonical-acceptance-required",
    "linux-integration-required",
    "rust-ci-required",
)
MACOS_ARCHIVE_CONTRACT_PATHS = (
    "scripts/ci_test_plan.py",
    "scripts/ci_test_plan.test.py",
)


def package(
    name: str,
    directory: str,
    dependencies: tuple[str, ...],
    integration_targets: tuple[str, ...] = (),
) -> dict:
    targets = [
        {
            "name": name.replace("-", "_"),
            "kind": ["lib"],
            "src_path": f"{WORKSPACE_ROOT}/{directory}/src/lib.rs",
        }
    ]
    targets.extend(
        {
            "name": target,
            "kind": ["test"],
            "src_path": f"{WORKSPACE_ROOT}/{directory}/tests/{target}.rs",
        }
        for target in integration_targets
    )
    return {
        "name": name,
        "manifest_path": f"{WORKSPACE_ROOT}/{directory}/Cargo.toml",
        "dependencies": [
            {
                "name": dependency,
                "path": f"{WORKSPACE_ROOT}/crates/{dependency}",
            }
            for dependency in dependencies
        ],
        "targets": targets,
    }


def cargo_metadata() -> dict:
    return {
        "workspace_root": WORKSPACE_ROOT,
        "workspace_members": [
            "wenlan",
            "wenlan-core",
            "wenlan-format",
            "wenlan-reader",
            "wenlan-remote-link",
            "wenlan-types",
            "wenlan-server",
            "wenlan-mcp",
            "wenlan-tray",
            "wenlan-app",
        ],
        "packages": [
            package(
                "wenlan",
                "crates/wenlan-cli",
                ("wenlan-core", "wenlan-types"),
                ("cli_integration", "distribution"),
            ),
            package(
                "wenlan-core",
                "crates/wenlan-core",
                ("wenlan-format", "wenlan-types"),
                ("eval_harness", "folder_ingest_e2e", "read_scope"),
            ),
            package("wenlan-format", "crates/wenlan-format", ()),
            package(
                "wenlan-reader",
                "crates/wenlan-reader",
                ("wenlan-core", "wenlan-format", "wenlan-types"),
            ),
            package("wenlan-remote-link", "crates/wenlan-remote-link", ()),
            package(
                "wenlan-types",
                "crates/wenlan-types",
                (),
                ("page_draft_wire", "plugin_distribution"),
            ),
            package(
                "wenlan-server",
                "crates/wenlan-server",
                ("wenlan-core", "wenlan-remote-link", "wenlan-types"),
                ("graceful_shutdown", "space_scoping_e2e"),
            ),
            package(
                "wenlan-mcp",
                "crates/wenlan-mcp",
                ("wenlan-core", "wenlan-reader", "wenlan-server", "wenlan-types"),
                ("real_router",),
            ),
            package(
                "wenlan-app",
                "app",
                ("wenlan-types",),
                ("sources_integration",),
            ),
            package("wenlan-tray", "crates/wenlan-tray", ()),
        ],
    }


def macos_metadata() -> dict:
    metadata = cargo_metadata()
    core = next(
        package for package in metadata["packages"] if package["name"] == "wenlan-core"
    )
    core["targets"].append(
        {
            "name": "m4_community_gates",
            "kind": ["test"],
            "src_path": f"{WORKSPACE_ROOT}/crates/wenlan-core/tests/m4_community_gates.rs",
        }
    )
    return metadata


def plan_for(
    *paths: str,
    existing_paths: set[str] | None = None,
    event_name: str = "pull_request",
) -> dict:
    return build_plan(
        list(paths),
        cargo_metadata(),
        event_name=event_name,
        existing_paths=set(paths) if existing_paths is None else existing_paths,
    )


GUARD = "package(wenlan-core) & test(/^drift_guard::/)"
SECURITY = "package(wenlan-core) & test(/^lint::pages::fs::tests::security_cases::/)"


class FlakyReportTests(unittest.TestCase):
    def run_fake(self, script: str) -> tuple[subprocess.CompletedProcess[str], str]:
        with tempfile.TemporaryDirectory() as directory:
            summary = Path(directory) / "summary.md"
            runner = (
                "import sys\n"
                f"sys.path.insert(0, {str(Path(__file__).resolve().parent)!r})\n"
                "from ci_test_plan import _run_test_command\n"
                f"_run_test_command([sys.executable, '-c', {script!r}])\n"
            )
            result = subprocess.run(
                [sys.executable, "-c", runner],
                capture_output=True,
                text=True,
                env={**os.environ, "GITHUB_STEP_SUMMARY": str(summary)},
            )
            written = summary.read_text(encoding="utf-8") if summary.exists() else ""
        return result, written

    def test_flaky_line_becomes_a_warning_and_summary_entry(self):
        result, summary = self.run_fake(
            "print('    TRY 2 PASS [   0.010s] wenlan-core lint::tests::slow')\n"
            "print('\\x1b[33;1m     FLAKY\\x1b[0m 2/2 [   0.010s] wenlan-core lint::tests::slow')\n"
            "print('     FLAKY 2/2 [   0.010s] wenlan-core lint::tests::slow')"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("TRY 2 PASS", result.stdout)
        warnings = [line for line in result.stdout.splitlines() if line.startswith("::warning")]
        self.assertEqual(
            warnings,
            ["::warning title=Flaky test (passed on retry)::wenlan-core lint::tests::slow"],
        )
        self.assertIn("- `wenlan-core lint::tests::slow`", summary)

    def test_failure_still_fails_and_clean_run_reports_nothing(self):
        failed, summary = self.run_fake("print('     FAIL [ 1.0s] crate t'); raise SystemExit(100)")
        self.assertNotEqual(failed.returncode, 0)
        self.assertNotIn("::warning", failed.stdout)
        self.assertEqual(summary, "")
        clean, summary = self.run_fake("print('     PASS [ 1.0s] crate t')")
        self.assertEqual(clean.returncode, 0)
        self.assertNotIn("::warning", clean.stdout)
        self.assertEqual(summary, "")


class FiltersetExecutionTests(unittest.TestCase):
    def run_filterset_with_listing(
        self,
        listing: dict,
        *,
        partition: str | None = None,
        plan_from_env: bool = False,
    ) -> tuple[subprocess.CompletedProcess[str], bool]:
        plan = plan_for(
            "crates/wenlan-core/src/lint/pages/security_test.rs"
        )
        with tempfile.TemporaryDirectory() as directory:
            fake_cargo = Path(directory) / "fake_cargo.py"
            run_marker = Path(directory) / "nextest-ran"
            fake_cargo.write_text(
                """#!/usr/bin/env python3
import os
from pathlib import Path
import sys

if sys.argv[1] == "metadata":
    print(os.environ["FAKE_CARGO_METADATA"])
elif sys.argv[1:3] == ["nextest", "list"]:
    if "--partition" in sys.argv:
        raise SystemExit("partitioned filterset validation can reject a valid empty shard")
    print(os.environ["FAKE_NEXTEST_LISTING"])
elif sys.argv[1:3] == ["nextest", "run"]:
    Path(os.environ["NEXTEST_RUN_MARKER"]).write_text("ran")
else:
    raise SystemExit(f"unexpected cargo arguments: {sys.argv[1:]}")
""",
                encoding="utf-8",
            )
            if os.name == "nt":
                fake_cargo_launcher = Path(directory) / "cargo.cmd"
                fake_cargo_launcher.write_text(
                    f'@echo off\n"{sys.executable}" "{fake_cargo}" %*\n',
                    encoding="utf-8",
                )
            else:
                fake_cargo_launcher = fake_cargo
                fake_cargo_launcher.chmod(0o755)
            environment = os.environ.copy()
            environment["CARGO"] = str(fake_cargo_launcher)
            environment["FAKE_CARGO_METADATA"] = json.dumps(cargo_metadata())
            environment["FAKE_NEXTEST_LISTING"] = json.dumps(listing)
            environment["NEXTEST_RUN_MARKER"] = str(run_marker)
            environment["FAKE_CI_TEST_PLAN"] = json.dumps(plan)

            arguments = [
                sys.executable,
                str(Path(__file__).with_name("ci_test_plan.py")),
                "run",
                "--suite",
                "workspace-lib",
            ]
            if plan_from_env:
                arguments.extend(["--plan-env", "FAKE_CI_TEST_PLAN"])
            else:
                arguments.extend(["--plan-json", json.dumps(plan)])
            if partition is not None:
                arguments.extend(["--partition", partition])
            result = subprocess.run(
                arguments,
                check=False,
                capture_output=True,
                text=True,
                env=environment,
            )
            did_run = run_marker.exists()
        return result, did_run

    def test_zero_match_filterset_fails_before_running_tests(self) -> None:
        result, did_run = self.run_filterset_with_listing(
            {
                "rust-suites": {
                    "wenlan-core": {
                        "testcases": {
                            "wrong::test": {
                                "ignored": False,
                                "filter-match": {"status": "mismatch"},
                            }
                        }
                    }
                }
            }
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("selected zero tests", result.stderr)
        self.assertFalse(did_run)

    def test_ignored_only_match_fails_before_running_tests(self) -> None:
        result, did_run = self.run_filterset_with_listing(
            {
                "rust-suites": {
                    "wenlan-core": {
                        "testcases": {
                            "owned::ignored": {
                                "ignored": True,
                                "filter-match": {"status": "matches"},
                            }
                        }
                    }
                }
            }
        )

        self.assertNotEqual(result.returncode, 0)
        self.assertIn("selected zero tests", result.stderr)
        self.assertFalse(did_run)

    def test_runnable_match_executes_nextest(self) -> None:
        result, did_run = self.run_filterset_with_listing(
            {
                "rust-suites": {
                    "wenlan-core": {
                        "testcases": {
                            "owned::active": {
                                "ignored": False,
                                "filter-match": {"status": "matches"},
                            }
                        }
                    }
                }
            }
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(did_run)

    def test_plan_environment_preserves_compact_json_on_windows(self) -> None:
        result, did_run = self.run_filterset_with_listing(
            {
                "rust-suites": {
                    "wenlan-core": {
                        "testcases": {
                            "owned::active": {
                                "ignored": False,
                                "filter-match": {"status": "matches"},
                            }
                        }
                    }
                }
            },
            plan_from_env=True,
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(did_run)

    def test_partition_does_not_narrow_filterset_validation(self) -> None:
        result, did_run = self.run_filterset_with_listing(
            {
                "rust-suites": {
                    "wenlan-core": {
                        "testcases": {
                            "owned::active": {
                                "ignored": False,
                                "filter-match": {"status": "matches"},
                            }
                        }
                    }
                }
            },
            partition="slice:2/2",
        )

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(did_run)


class ArchiveReuseTests(unittest.TestCase):
    def exercise(
        self, *, listing=None, missing_metadata=False, run_failure=False,
        list_failure=False, missing_platforms=False, mismatched_platform=False
    ):
        if listing is None:
            listing = {"rust-suites": {"fixture": {"testcases": {
                "real_case": {"ignored": False, "filter-match": {"status": "matches"}}
            }}}}
        commands = []
        extracted_paths = []

        def nextest(command, **kwargs):
            commands.append(command)
            if command[1:3] == ["nextest", "list"]:
                extracted = Path(command[command.index("--extract-to") + 1])
                extracted_paths.append(extracted)
                if list_failure:
                    raise subprocess.CalledProcessError(1, command)
                if not missing_metadata:
                    metadata = extracted / "target" / "nextest"
                    metadata.mkdir(parents=True)
                    (metadata / "cargo-metadata.json").write_text("{}", encoding="utf-8")
                    (metadata / "binaries-metadata.json").write_text(json.dumps({
                        "rust-build-meta": {
                            "target-directory": "/producer/target",
                            "linked-paths": ["debug/native"],
                            "platforms": {"host": {
                                "platform": {"triple": "fixture-host"},
                                "libdir": {"status": "available", "path": "/producer-only"},
                            }, "targets": []},
                        },
                        "rust-binaries": {"fixture": "unchanged"},
                    }), encoding="utf-8")
                result = dict(listing)
                if not missing_platforms:
                    result["rust-build-meta"] = {"platforms": {
                        "host": {
                            "platform": {"triple": "other-host" if mismatched_platform else "fixture-host"},
                            "libdir": {"status": "available", "path": str(extracted / "target/nextest/libdirs/host")},
                        },
                        "targets": [],
                    }}
                return subprocess.CompletedProcess(command, 0, json.dumps(result))
            self.assertEqual(command[1:3], ["nextest", "run"])
            self.assertTrue(extracted_paths[0].is_dir())
            reused = json.loads(Path(command[command.index("--binaries-metadata") + 1]).read_text())
            self.assertEqual(reused["rust-binaries"], {"fixture": "unchanged"})
            self.assertEqual(reused["rust-build-meta"]["target-directory"], "/producer/target")
            self.assertEqual(reused["rust-build-meta"]["linked-paths"], ["debug/native"])
            self.assertEqual(reused["rust-build-meta"]["platforms"]["host"]["libdir"]["path"],
                             str(extracted_paths[0] / "target/nextest/libdirs/host"))
            if run_failure:
                raise subprocess.CalledProcessError(100, command)
            return subprocess.CompletedProcess(command, 0)

        with tempfile.TemporaryDirectory() as directory:
            command = [
                "cargo", "nextest", "run", "--archive-file",
                str(Path(directory) / "fixture.tar.zst"),
                "--workspace-remap", "/repo", "-E", "test(real_case)",
                "--no-tests=pass", "--partition", "slice:2/3",
            ]
            with mock.patch("ci_test_plan.subprocess.run", side_effect=nextest), mock.patch(
                "ci_test_plan._run_test_command",
                side_effect=lambda run_command: nextest(run_command, check=True),
            ):
                try:
                    _run_macos_archive(command, label="fixture archive")
                finally:
                    self.assertEqual(len(extracted_paths), 1)
                    self.assertFalse(extracted_paths[0].exists(), "extraction must be cleaned up")
        return commands

    def test_run_reuses_the_nonempty_unpartitioned_listing_extraction(self):
        listing, run = self.exercise()
        self.assertIn("--archive-file", listing)
        self.assertIn("--extract-to", listing)
        self.assertNotIn("--partition", listing)
        self.assertNotIn("--no-tests=pass", listing)
        self.assertNotIn("--archive-file", run)
        self.assertNotIn("--extract-to", run)
        for flag in ("--cargo-metadata", "--binaries-metadata", "--target-dir-remap"):
            self.assertIn(flag, run)
        for command in (listing, run):
            self.assertEqual(command[command.index("-E") + 1], "test(real_case)")
            self.assertEqual(command[command.index("--workspace-remap") + 1], "/repo")
        self.assertEqual(run[-3:], ["--no-tests=pass", "--partition", "slice:2/3"])

    def test_empty_selector_still_fails_before_run(self):
        with self.assertRaisesRegex(PlanError, "selected zero tests"):
            self.exercise(listing={"rust-suites": {}})

    def test_missing_build_metadata_fails_before_run(self):
        with self.assertRaisesRegex(PlanError, "missing nextest build metadata"):
            self.exercise(missing_metadata=True)

    def test_missing_mapped_platforms_fails_before_run(self):
        with self.assertRaisesRegex(PlanError, "invalid nextest platform metadata"):
            self.exercise(missing_platforms=True)

    def test_mismatched_platform_identity_fails_before_run(self):
        with self.assertRaisesRegex(PlanError, "platform identities differ"):
            self.exercise(mismatched_platform=True)

    def test_failed_test_run_propagates_and_cleans_up(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.exercise(run_failure=True)

    def test_failed_extraction_propagates_and_cleans_up(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.exercise(list_failure=True)


class AppFrontendJobTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.workflow = (Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        cls.predicate = (
            "needs.detect-changes.outputs.verified-release-merge != 'true' && "
            "needs.detect-changes.outputs.trusted-release-candidate != 'true' && "
            "needs.detect-changes.outputs.app == 'true'"
        )
        # Ordinary PRs leave the macOS app-check to the merge queue.
        cls.macos_prefix = "needs.detect-changes.outputs.macos-allowed == 'true' && "

    def guard(self, name):
        if name == "app-e2e":
            # Browser e2e runs once in the merge queue, not on ordinary PR pushes;
            # manual runs force it so a branch can be checked before queueing.
            return (
                "needs.detect-changes.outputs.verified-release-merge != 'true' && "
                "needs.detect-changes.outputs.trusted-release-candidate != 'true' && "
                "(github.event_name == 'workflow_dispatch' || "
                "(needs.detect-changes.outputs.app == 'true' && "
                "(github.event_name != 'pull_request' || "
                "startsWith(github.head_ref, 'release-please--branches--'))))"
            ) + self.queue_skip(name)
        if name == "app-check":
            return self.macos_prefix + self.predicate
        return self.predicate + self.queue_skip(name)

    @staticmethod
    def queue_skip(name):
        # Linux lanes the merge queue already passed on the same commit are
        # skipped on the main push (scripts/ci_queue_tested.py).
        return " && !contains(needs.detect-changes.outputs.queue-passed-jobs, '\"" + name + "\"')"

    def job(self, name):
        match = re.search(r"(?ms)^  " + re.escape(name) + r":\n(.*?)(?=^  [a-z][\w-]*:|\Z)", self.workflow)
        self.assertIsNotNone(match, f"missing required job {name}")
        return match.group(1)

    def test_native_frontend_and_browser_checks_start_in_parallel_with_their_guards(self):
        for name in ("app-check", "app-frontend", "app-e2e"):
            body = self.job(name)
            self.assertRegex(body, r"(?m)^    needs: detect-changes$")
            self.assertIn("    if: " + self.guard(name) + "\n", body)
        self.assertIn("    runs-on: ubuntu-24.04\n", self.job("app-frontend"))

    def test_frontend_keeps_full_suite_dist_guard_and_linux_browser_dependencies(self):
        body = self.job("app-frontend")
        commands = (
            "pnpm exec tsc -b", "pnpm exec tsc -p tooling/tsconfig.tools.json",
            "pnpm test:i18n", "pnpm test",
            "pnpm build && pnpm vitest run app/ui/__tests__/firstPaint.test.ts",
            "bash scripts/ci-retry.sh 3 300 pnpm exec playwright install --with-deps chromium",
            "pnpm test:e2e:review",
        )
        for command in commands:
            self.assertEqual(len(re.findall(r"(?m)^        run: " + re.escape(command) + r"$", body)), 1)
        paint = body.split("- name: First paint survives the production bundle\n", 1)[1].split("      - name:", 1)[0]
        self.assertIn('WENLAN_REQUIRE_DIST: "1"', paint)
        self.assertNotIn("review:build", body)
        self.assertNotIn("cargo ", body)

    def test_macos_keeps_real_review_bundle_and_nonempty_native_script_contracts(self):
        body = self.job("app-check")
        self.assertIn("runs-on: macos-15", body)
        for command in (
            "cargo clippy -p wenlan-app --all-targets -- -D warnings",
            "cargo test -p wenlan-app --lib", "cargo test -p tauri-plugin-updater --lib",
            "bash scripts/test-install-macos-app.sh",
            "pnpm vitest run scripts --passWithNoTests=false",
            "pnpm review:build && pnpm review:verify",
        ):
            self.assertIn("run: " + command + "\n", body)
        self.assertNotIn("run: pnpm test\n", body)

    def test_conclusion_requires_every_selected_app_lane(self):
        body = self.job("conclusion")
        needs = {name.strip() for name in body.split("needs: [", 1)[1].split("]", 1)[0].split(",")}
        for name in ("app-check", "app-frontend", "app-e2e"):
            self.assertIn(name, needs)
            self.assertIn("expect_job " + name + " '${{ " + self.guard(name) + " }}' '${{ needs." + name + ".result }}'", body)


class PackageClosureTests(unittest.TestCase):
    def test_server_source_runs_server_and_reverse_dependent_mcp_libs(self) -> None:
        plan = plan_for("crates/wenlan-server/src/routes.rs")

        # The closure stays server + MCP; wenlan-core joins only for the
        # repository drift guard, never for its whole lib suite.
        self.assertEqual(
            plan["workspace_lib"],
            {
                "mode": "filterset",
                "packages": ["wenlan-core", "wenlan-mcp", "wenlan-server"],
                "filterset": (
                    f"package(wenlan-mcp) | package(wenlan-server) | {GUARD}"
                ),
            },
        )
        self.assertEqual(
            plan["cli_server_integration"],
            {"mode": "packages", "packages": ["wenlan-server"]},
        )
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(
            plan["contract_integration"],
            {"mode": "packages", "packages": ["wenlan-mcp"]},
        )

    def test_types_source_runs_every_reverse_dependent_package_and_integration(self) -> None:
        plan = plan_for("crates/wenlan-types/src/responses.rs")

        self.assertEqual(plan["workspace_lib"]["mode"], "packages")
        self.assertEqual(
            plan["workspace_lib"]["packages"],
            [
                "wenlan",
                "wenlan-core",
                "wenlan-mcp",
                "wenlan-reader",
                "wenlan-server",
                "wenlan-types",
            ],
        )
        self.assertEqual(
            plan["cli_server_integration"],
            {"mode": "packages", "packages": ["wenlan", "wenlan-server"]},
        )
        self.assertEqual(plan["core_integration"], {"mode": "full"})
        self.assertEqual(
            plan["contract_integration"],
            {
                "mode": "packages",
                "packages": ["wenlan-mcp", "wenlan-types"],
            },
        )

    def test_unknown_source_inside_known_crate_uses_package_closure_not_module_guess(
        self,
    ) -> None:
        plan = plan_for("crates/wenlan-core/src/new_algorithm.rs")

        self.assertEqual(plan["workspace_lib"]["mode"], "packages")
        self.assertEqual(
            plan["workspace_lib"]["packages"],
            ["wenlan", "wenlan-core", "wenlan-mcp", "wenlan-reader", "wenlan-server"],
        )
        self.assertNotIn("filterset", plan["workspace_lib"])


class RepositoryGuardTests(unittest.TestCase):
    """wenlan-core's drift guard reads routing text across the workspace.

    Package closure cannot see that edge: a server-only change never selects
    wenlan-core, so main went red when a server file gained `cfg!(unix)`
    without being registered for the native lanes.
    """

    def test_server_only_change_selects_the_drift_guard(self) -> None:
        plan = plan_for("crates/wenlan-server/src/rulesync_skill_sent.rs")

        self.assertEqual(plan["mode"], "differential")
        self.assertIn(GUARD, plan["workspace_lib"]["filterset"].split(" | "))
        self.assertIn("wenlan-core", plan["workspace_lib"]["packages"])
        # The guard does not widen core's integration suite or Clippy.
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertNotIn(
            "wenlan-core", affected_package_names(plan, cargo_metadata())
        )

    def test_workflow_change_selects_the_drift_guard(self) -> None:
        plan = plan_for(".github/workflows/ci-time-budget.yml")

        self.assertEqual(
            plan["workspace_lib"],
            {"mode": "filterset", "packages": ["wenlan-core"], "filterset": GUARD},
        )
        self.assertEqual(affected_package_names(plan, cargo_metadata()), [])

    def test_core_source_change_keeps_the_whole_core_lib_suite(self) -> None:
        plan = plan_for("crates/wenlan-core/src/lib.rs")

        self.assertEqual(plan["workspace_lib"]["mode"], "packages")
        self.assertIn("wenlan-core", plan["workspace_lib"]["packages"])

    def test_guard_does_not_hide_a_drifted_isolated_owner(self) -> None:
        # The guard always matches, so the other owners must be proven alone.
        listed: list[str] = []

        def nextest(command, **_kwargs):
            selector = command[command.index("-E") + 1]
            listed.append(selector)
            status = "matches" if selector == GUARD else "mismatch"
            listing = {
                "rust-suites": {
                    "wenlan-core::lib": {
                        "testcases": {
                            "case": {
                                "ignored": False,
                                "filter-match": {"status": status},
                            }
                        }
                    }
                }
            }
            return subprocess.CompletedProcess(command, 0, json.dumps(listing))

        command = [
            "cargo", "nextest", "run", "-p", "wenlan-core", "--lib",
            "-E", f"{GUARD} | {SECURITY}", "--no-tests=pass",
        ]
        with mock.patch("ci_test_plan.subprocess.run", side_effect=nextest):
            with self.assertRaisesRegex(PlanError, "selected zero tests"):
                _require_filterset_match(command)
        self.assertEqual(listed, [SECURITY])

    def test_macos_lanes_drop_the_linux_owned_guard(self) -> None:
        # macos-archive-contract hands macOS the canonical plan.
        plan = plan_for("crates/wenlan-server/tests/port_discovery.rs")
        self.assertIn(GUARD, plan["workspace_lib"]["filterset"])

        archives = macos_archive_commands_for(
            plan,
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            include_m4=False,
        )
        runs = macos_archive_run_commands_for(
            plan,
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            workspace_remap="/repo",
            partition="slice:1/2",
            include_m4=False,
        )

        for command in [*archives, *runs]:
            self.assertNotIn("workspace-lib.tar.zst", " ".join(command))
            self.assertNotIn(GUARD, command)

    def test_macos_lanes_keep_other_owners_when_dropping_the_guard(self) -> None:
        plan = plan_for("crates/wenlan-core/src/lint/pages/security_test.rs")

        runs = macos_archive_run_commands_for(
            plan,
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            workspace_remap="/repo",
            partition="slice:1/2",
            include_m4=False,
        )

        selectors = [c[c.index("-E") + 1] for c in runs if "-E" in c]
        self.assertEqual(selectors, [SECURITY])

    def test_non_rust_non_workflow_change_does_not_select_the_guard(self) -> None:
        plan = plan_for("crates/wenlan-core/src/drift_guard/r4_test_support_api_manifest.txt")

        self.assertNotIn(GUARD, plan["workspace_lib"]["filterset"].split(" | "))

    def test_platform_plan_never_runs_the_linux_owned_guard(self) -> None:
        plan = build_platform_plan(
            ["crates/wenlan-server/src/rulesync_skill_sent.rs"],
            cargo_metadata(),
            event_name="pull_request",
            existing_paths={"crates/wenlan-server/src/rulesync_skill_sent.rs"},
        )

        self.assertEqual(
            plan["workspace_lib"], {"mode": "packages", "packages": ["wenlan-server"]}
        )


class PlatformPlanTests(unittest.TestCase):
    INFRASTRUCTURE_PATHS = (
        ".config/nextest.toml",
        ".github/workflows/ci.yml",
        ".githooks/pre-push",
        "scripts/ci_test_plan.py",
        "scripts/ci_test_plan.test.py",
        "scripts/release_targets.py",
        "scripts/release_targets.test.py",
        "scripts/build-release-binaries.sh",
        "scripts/release-workflow-contract.test.py",
        "crates/wenlan-cli/tests/distribution.rs",
        "crates/wenlan-core/src/drift_guard.rs",
    )

    def platform_plan_for(self, *paths: str) -> dict:
        return build_platform_plan(
            paths,
            cargo_metadata(),
            event_name="pull_request",
            existing_paths=set(paths),
        )

    def test_infrastructure_only_diff_skips_every_platform_behavior_suite(self) -> None:
        plan = self.platform_plan_for(*self.INFRASTRUCTURE_PATHS)

        self.assertEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(plan["contract_integration"], {"mode": "skip"})
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_archive_contract_uses_canonical_fail_closed_plan_only_when_routed(self) -> None:
        canonical = plan_for(*MACOS_ARCHIVE_CONTRACT_PATHS)
        platform = self.platform_plan_for(*MACOS_ARCHIVE_CONTRACT_PATHS)

        self.assertEqual(canonical["mode"], "full")
        self.assertEqual(canonical["workspace_lib"], {"mode": "full"})
        self.assertEqual(canonical["cli_server_integration"], {"mode": "full"})
        self.assertEqual(platform["workspace_lib"], {"mode": "skip"})
        self.assertEqual(platform["cli_server_integration"], {"mode": "skip"})
        self.assertFalse(any(required_suite_outputs(platform).values()))

    def test_m5_reader_inventory_diff_skips_platform_and_release_suites(self) -> None:
        plan = self.platform_plan_for(*M5_READER_PATHS)

        self.assertEqual(plan["mode"], "differential")
        self.assertFalse(any(required_suite_outputs(plan).values()))

        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        release_block = workflow.split("            release-preflight:\n", 1)[1]
        release_block = release_block.split("            mcp-platform:\n", 1)[0]
        patterns = re.findall(r"^\s+- '([^']+)'\s*$", release_block, re.MULTILINE)
        self.assertTrue(patterns)
        self.assertFalse(
            any(fnmatchcase(M5_READER_PATHS[0], pattern) for pattern in patterns),
            patterns,
        )

    def test_lifecycle_regression_keeps_native_and_windows_scale_gates(self) -> None:
        path = "crates/wenlan-core/src/lint/snapshot_tests.rs"
        suite = plan_for(path)["workspace_lib"]
        self.assertEqual(suite["mode"], "packages")
        self.assertIn("wenlan-core", suite["packages"])
        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        for name in ("rust", "windows", "windows-lint", "workspace-platform"):
            with self.subTest(filter=name):
                block = workflow.split(f"            {name}:\n", 1)[1]
                block = re.split(
                    r"^ {12}[A-Za-z0-9_-]+:\s*$", block, maxsplit=1, flags=re.MULTILINE
                )[0]
                patterns = re.findall(r"^\s+- '([^']+)'\s*$", block, re.MULTILINE)
                self.assertTrue(
                    any(fnmatchcase(path, pattern) for pattern in patterns),
                    f"{name} filter does not route the lifecycle regression",
                )

    def test_app_filter_covers_every_app_only_planner_input(self) -> None:
        """Missing app globs would silently skip app-check, the sole owner.

        This drift happened once for app-release.yml and was caught only by
        manual review; keep the planner's app-only ownership and CI's app
        filter connected by an executable invariant.
        """
        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        app_marker = "            app:\n"
        app_start = workflow.find(app_marker)
        self.assertGreaterEqual(app_start, 0, "ci.yml app filter boundary is missing")
        app_body_start = app_start + len(app_marker)
        next_filter = re.search(
            r"^ {12}[A-Za-z0-9_-]+:\s*$",
            workflow[app_body_start:],
            re.MULTILINE,
        )
        self.assertIsNotNone(next_filter, "ci.yml app filter has no following boundary")
        app_block = workflow[app_body_start : app_body_start + next_filter.start()]
        # fnmatchcase's `*` crosses `/`, unlike picomatch; collapsing exact
        # paths into shorthands like `scripts/*.mjs` could keep this tooth green
        # while GitHub misses nested files. Keep APP_JOB_FILES exact and filter
        # globs conservative.
        patterns = re.findall(r"^\s+- '([^']+)'\s*$", app_block, re.MULTILINE)
        self.assertTrue(patterns)

        for path in sorted(APP_JOB_FILES):
            self.assertTrue(
                any(fnmatchcase(path, pattern) for pattern in patterns),
                f"{path!r} is not matched by the ci.yml app filter: {patterns!r}",
            )

        for prefix in APP_JOB_PREFIXES:
            representative = f"{prefix}/x"
            self.assertTrue(
                any(fnmatchcase(representative, pattern) for pattern in patterns),
                f"{prefix!r} is not matched by the ci.yml app filter: {patterns!r}",
            )

    def test_relay_ci_is_required_and_uses_its_own_toolchain(self) -> None:
        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        self.assertTrue("relay:   ${{ steps.filter.outputs.relay }}" in workflow,
                        "relay path-filter output is missing")
        relay_filter = workflow.split("            relay:\n", 1)[1].split("            macos:\n", 1)[0]
        for path in ("relay/**", "crates/wenlan-mcp/src/tools.rs", "app/icons/128x128.png",
                     ".github/workflows/ci.yml", "scripts/ci_test_plan.test.py"):
            self.assertIn(f"- '{path}'", relay_filter)
        job = workflow.split("\n  relay-check:\n", 1)[1].split("\n  # Desktop app", 1)[0]
        predicate = (
            "(needs.detect-changes.outputs.relay == 'true' || github.event_name == 'workflow_dispatch') && "
            "!contains(needs.detect-changes.outputs.queue-passed-jobs, '\"relay-check\"')"
        )
        self.assertIn(f"    if: {predicate}\n", job)
        self.assertIn("    timeout-minutes: 15\n", job)
        self.assertIn("    needs: detect-changes\n", job)
        self.assertIn("      WENLAN_NO_AUTOSTART: '1'\n", job)
        self.assertIn("node-version: \"24\"", job)
        self.assertIn("run: npm ci --prefix relay", job)
        self.assertIn("run: npm ls --prefix relay --all", job)
        self.assertIn("run: npm audit --prefix relay --audit-level=high", job)
        self.assertIn("run: npm test --prefix relay", job)
        self.assertNotIn("continue-on-error", job)
        self.assertNotIn("secrets.", job)
        conclusion = workflow.split("\n  conclusion:\n", 1)[1].split("\n  plugin:\n", 1)[0]
        self.assertIn("relay-check", conclusion.split("    steps:", 1)[0])
        self.assertIn(f"expect_job relay-check '${{{{ {predicate} }}}}' '${{{{ needs.relay-check.result }}}}'", conclusion)

    def test_infrastructure_does_not_widen_mixed_server_change(self) -> None:
        product = "crates/wenlan-server/src/bind_addr_tests.rs"
        focused = self.platform_plan_for(product)
        mixed = self.platform_plan_for(product, *self.INFRASTRUCTURE_PATHS)

        for suite in (
            "workspace_lib",
            "cli_server_integration",
            "core_integration",
            "contract_integration",
            "canonical_smokes",
        ):
            self.assertEqual(mixed[suite], focused[suite])
        self.assertEqual(
            mixed["workspace_lib"]["packages"],
            ["wenlan-server"],
        )
        self.assertEqual(
            mixed["cli_server_integration"],
            {"mode": "packages", "packages": ["wenlan-server"]},
        )

    def test_platform_workspace_lib_excludes_compile_only_reverse_dependents(self) -> None:
        plan = self.platform_plan_for("crates/wenlan-types/src/lib.rs")

        self.assertEqual(
            plan["workspace_lib"]["packages"],
            ["wenlan", "wenlan-core", "wenlan-reader", "wenlan-server"],
        )
        self.assertNotIn("wenlan-mcp", plan["workspace_lib"]["packages"])
        self.assertNotIn("wenlan-types", plan["workspace_lib"]["packages"])

    def test_platform_workspace_lib_selects_icon_and_tray_sources(self) -> None:
        icon = self.platform_plan_for("crates/wenlan-cli/src/commands/icon.rs")
        tray = self.platform_plan_for("crates/wenlan-tray/src/main.rs")

        self.assertEqual(icon["workspace_lib"]["packages"], ["wenlan"])
        self.assertEqual(tray["workspace_lib"]["packages"], ["wenlan-tray"])

    def test_platform_workspace_lib_keeps_remote_link_behavior_owner(self) -> None:
        plan = self.platform_plan_for(
            "crates/wenlan-remote-link/src/remote_relay/shutdown.rs"
        )

        self.assertIn("wenlan-remote-link", plan["workspace_lib"]["packages"])
        self.assertNotIn("wenlan-mcp", plan["workspace_lib"]["packages"])
        self.assertNotIn("wenlan-types", plan["workspace_lib"]["packages"])

    def test_platform_filterset_excludes_reverse_dependents_from_expression(
        self,
    ) -> None:
        plan = self.platform_plan_for(
            "crates/wenlan-server/src/bind_addr_tests.rs",
            "crates/wenlan-core/src/lint/pages/security_test.rs",
        )

        self.assertEqual(plan["workspace_lib"]["mode"], "filterset")
        self.assertEqual(
            plan["workspace_lib"]["packages"],
            ["wenlan-core", "wenlan-server"],
        )
        self.assertNotIn("package(wenlan-mcp)", plan["workspace_lib"]["filterset"])

    def test_manifest_native_and_toolchain_inputs_still_fail_closed_full(self) -> None:
        for path in (
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            "crates/wenlan-core/Cargo.toml",
            "crates/wenlan-core/build.rs",
            "crates/wenlan-core/native/bridge.cpp",
        ):
            with self.subTest(path=path):
                self.assertEqual(self.platform_plan_for(path)["mode"], "full")

    def test_nextest_config_uses_platform_smokes_not_full_behavior_suites(self) -> None:
        plan = self.platform_plan_for(".config/nextest.toml")

        self.assertEqual(plan["mode"], "differential")
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_push_platform_plan_uses_differential_routing(self) -> None:
        plan = build_platform_plan(
            self.INFRASTRUCTURE_PATHS,
            cargo_metadata(),
            event_name="push",
            existing_paths=set(self.INFRASTRUCTURE_PATHS),
        )

        self.assertEqual(plan["mode"], "differential")
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_merge_group_plans_from_its_diff_like_a_pull_request(self) -> None:
        # The merge queue reruns CI on each queued PR plus current main. A full
        # backstop there would make every queued PR pay for the whole workspace.
        paths = ["crates/wenlan-types/src/lib.rs", *self.INFRASTRUCTURE_PATHS]
        for build in (build_plan, build_platform_plan):
            with self.subTest(build=build.__name__):
                plans = {
                    event_name: build(
                        paths,
                        cargo_metadata(),
                        event_name=event_name,
                        existing_paths=set(paths),
                    )
                    for event_name in ("merge_group", "pull_request")
                }

                self.assertEqual(plans["merge_group"], plans["pull_request"])
                self.assertNotIn(
                    "merge_group keeps the full backstop",
                    plans["merge_group"].get("reasons", []),
                )

    def test_filtered_m4_only_pr_inventory_skips_generic_platform_suites(
        self,
    ) -> None:
        plan = build_platform_plan(
            [],
            cargo_metadata(),
            event_name="pull_request",
            existing_paths=set(),
        )

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(
            plan["reasons"], ["no generic platform behavioral inputs changed"]
        )
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_filtered_empty_push_inventory_skips_platform_suites(self) -> None:
        plan = build_platform_plan(
            [],
            cargo_metadata(),
            event_name="push",
            existing_paths=set(),
        )

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(
            plan["reasons"], ["no generic platform behavioral inputs changed"]
        )
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_canonical_plan_guards_the_filtered_platform_projection(self) -> None:
        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        canonical_marker = "      - name: Plan affected Rust tests\n"
        platform_marker = "      - name: Plan affected platform behavior tests\n"
        next_marker = "      - name: Test release target inventory\n"

        canonical_index = workflow.index(canonical_marker)
        platform_index = workflow.index(platform_marker)
        next_index = workflow.index(next_marker, platform_index)
        canonical_body = workflow[canonical_index:platform_index]
        platform_body = workflow[platform_index:next_index]
        release_guard = (
            "if: steps.release-proof.outputs.verified-release-merge != 'true'"
        )

        self.assertLess(canonical_index, platform_index)
        self.assertIn(
            "CHANGED_FILES_JSON: ${{ (github.event_name == 'pull_request' || github.event_name == 'merge_group' || github.event_name == 'push') && steps.filter.outputs.impact_files || '[]' }}",
            canonical_body,
        )
        self.assertIn(release_guard, canonical_body)
        self.assertIn(release_guard, platform_body)
        self.assertNotIn("continue-on-error:", canonical_body)
        for status_override in ("always()", "failure()", "!cancelled()"):
            self.assertNotIn(status_override, platform_body)
        for marker in (
            "MACOS_FILES_JSON: ${{ steps.filter.outputs.macos_files }}",
            "MACOS_M4_FILES_JSON: ${{ steps.filter.outputs['macos-m4_files'] }}",
            "M5_PLATFORM_FILES_JSON: ${{ steps.filter.outputs['m5-platform_files'] }}",
            "WINDOWS_FILES_JSON: ${{ steps.filter.outputs.windows_files }}",
            "'(($macos - $macos_m4 - $m5_platform) "
            "+ ($windows - $m5_platform)) | unique'",
        ):
            self.assertIn(marker, platform_body)

    def test_release_manual_and_unknown_platform_events_keep_full_backstop(
        self,
    ) -> None:
        for event_name in ("release-please", "workflow_dispatch", "schedule"):
            with self.subTest(event_name=event_name):
                plan = build_platform_plan(
                    [],
                    cargo_metadata(),
                    event_name=event_name,
                    existing_paths=set(),
                )

                self.assertEqual(plan["mode"], "full")
                self.assertTrue(all(required_suite_outputs(plan).values()))

    def test_mcp_platform_filter_routes_and_compiles_examples(self) -> None:
        """Unix-sensitive MCP examples must reach the mcp-platform job.

        The reviewer-library seeder carries unix cfg branches, but the
        mcp-platform filter once covered only `src`. Keep the filter and the
        macOS/Windows compile-only examples step connected by an executable
        invariant, without executing the seeder.
        """
        workflow_path = Path(__file__).resolve().parents[1] / ".github/workflows/ci.yml"
        workflow = workflow_path.read_text(encoding="utf-8")
        mcp_marker = "            mcp-platform:\n"
        mcp_start = workflow.find(mcp_marker)
        self.assertGreaterEqual(mcp_start, 0, "ci.yml mcp-platform filter is missing")
        mcp_body_start = mcp_start + len(mcp_marker)
        next_filter = re.search(
            r"^ {12}[A-Za-z0-9_-]+:\s*$",
            workflow[mcp_body_start:],
            re.MULTILINE,
        )
        self.assertIsNotNone(next_filter, "ci.yml mcp-platform filter has no following boundary")
        mcp_block = workflow[mcp_body_start : mcp_body_start + next_filter.start()]
        patterns = re.findall(r"^\s+- '([^']+)'\s*$", mcp_block, re.MULTILINE)
        self.assertIn("crates/wenlan-mcp/examples/**", patterns)

        for path in (
            "crates/wenlan-mcp/examples/seed_reviewer_library.rs",
            "crates/wenlan-mcp/examples/support/fixture.rs",
        ):
            self.assertTrue(
                any(fnmatchcase(path, pattern) for pattern in patterns),
                f"{path!r} is not routed to the mcp-platform job: {patterns!r}",
            )

        job = workflow.split("\n  mcp-platform:\n", 1)[1].split(
            "\n  canonical-acceptance:\n", 1
        )[0]
        self.assertIn(
            "    timeout-minutes: ${{ matrix.os == 'windows-2022' && 30 || 20 }}\n",
            job,
        )
        self.assertIn("run: cargo check -p wenlan-mcp --lib --bins", job)
        self.assertIn("run: cargo check -p wenlan-mcp --examples", job)
        self.assertNotIn("--all-targets", job)
        self.assertNotIn("cargo run", job)

        # Example compilation pulls wenlan-core/server dev-dependencies. The
        # existing workspace-platform prerequisite steps skip exactly when
        # TEST_OWNS_PLATFORM is true or workspace-platform is false, so one
        # complementary Windows step must cover that gap before compilation.
        prereq_name = "Set up Windows prerequisites (MCP examples compile)"
        prereq_index = job.index(f"- name: {prereq_name}\n")
        examples_index = job.index("- name: Compile MCP examples (compile-only)\n")
        self.assertLess(prereq_index, examples_index)
        prereq_body = job[prereq_index:examples_index]
        self.assertIn(
            "if: matrix.os == 'windows-2022' && "
            "(needs.detect-changes.outputs.workspace-platform != 'true' || "
            "env.TEST_OWNS_PLATFORM == 'true')",
            prereq_body,
        )
        self.assertIn("shell: pwsh", prereq_body)
        for marker in (
            "vcpkg install sqlite3:x64-windows-static-md",
            "scripts/setup-vulkan-sdk-windows.test.ps1",
            "scripts/setup-vulkan-sdk-windows.ps1",
            "scripts/setup-msvc-ninja-windows.test.ps1",
            "scripts/setup-msvc-ninja-windows.ps1",
        ):
            self.assertIn(marker, prereq_body)


class NarrowOwnerTests(unittest.TestCase):
    R4_MANIFESTS = (
        "crates/wenlan-core/src/drift_guard/r4_test_support_api_manifest.txt",
        "crates/wenlan-core/src/drift_guard/r4_test_support_raw_manifest.txt",
    )

    def test_m5_reader_diff_selects_only_the_exact_inventory_contract(self) -> None:
        plan = plan_for(*M5_READER_PATHS)

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(
            plan["workspace_lib"],
            {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": M5_READER_FILTERSET,
            },
        )
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(plan["contract_integration"], {"mode": "skip"})
        self.assertEqual(plan["canonical_smokes"], {"mode": "skip"})
        outputs = required_suite_outputs(plan)
        self.assertTrue(outputs["workspace-lib-required"])
        self.assertTrue(outputs["rust-ci-required"])
        self.assertFalse(outputs["canonical-acceptance-required"])

    def test_rulesync_real_renderer_script_selects_only_its_list_guard(self) -> None:
        plan = plan_for("scripts/rulesync-real-renderer-tests.sh")

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(
            plan["workspace_lib"],
            {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": (
                    "package(wenlan-core) & test(/^drift_guard::rulesync_real_renderer_test::"
                    "ci_runs_every_portable_real_renderer_test$/)"
                ),
            },
        )
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertFalse(required_suite_outputs(plan)["canonical-acceptance-required"])

    def test_removed_m5_reader_sweep_fails_closed_to_every_suite(self) -> None:
        plan = plan_for(M5_READER_PATHS[0], existing_paths=set())

        self.assertEqual(plan["mode"], "full")
        outputs = required_suite_outputs(plan)
        self.assertTrue(all(outputs[name] for name in RUST_SUITE_OUTPUTS))
        self.assertFalse(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_broad_core_change_overrides_exact_m5_reader_filter(self) -> None:
        core_path = "crates/wenlan-core/src/search.rs"
        core_only = plan_for(core_path)
        mixed = plan_for(core_path, M5_READER_PATHS[0])

        for suite in (
            "workspace_lib",
            "cli_server_integration",
            "core_integration",
            "contract_integration",
            "canonical_smokes",
        ):
            self.assertEqual(mixed[suite], core_only[suite])

    def test_r4_manifests_select_only_their_canonical_contract_module(self) -> None:
        for path in self.R4_MANIFESTS:
            with self.subTest(path=path):
                plan = plan_for(path)

                self.assertEqual(plan["mode"], "differential")
                self.assertEqual(
                    plan["workspace_lib"],
                    {
                        "mode": "filterset",
                        "packages": ["wenlan-core"],
                        "filterset": (
                            "package(wenlan-core) & "
                            "test(/^drift_guard::r4_test_support_test::/)"
                        ),
                    },
                )
                self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
                self.assertEqual(plan["core_integration"], {"mode": "skip"})
                self.assertEqual(plan["contract_integration"], {"mode": "skip"})
                self.assertEqual(plan["canonical_smokes"], {"mode": "skip"})
                outputs = required_suite_outputs(plan)
                self.assertTrue(outputs["rust-ci-required"])
                self.assertFalse(outputs["canonical-acceptance-required"])

    def test_removed_r4_manifest_fails_closed_to_every_suite(self) -> None:
        for path in self.R4_MANIFESTS:
            with self.subTest(path=path):
                plan = plan_for(path, existing_paths=set())

                self.assertEqual(plan["mode"], "full")
                outputs = required_suite_outputs(plan)
                self.assertTrue(all(outputs[name] for name in RUST_SUITE_OUTPUTS))
                self.assertFalse(outputs["fmt-required"])
                self.assertTrue(outputs["clippy-required"])

    def test_unknown_r4_manifest_sibling_stays_fail_closed(self) -> None:
        path = "crates/wenlan-core/src/drift_guard/new_manifest.txt"
        plan = plan_for(path)

        self.assertEqual(plan["mode"], "full")
        outputs = required_suite_outputs(plan)
        self.assertTrue(all(outputs[name] for name in RUST_SUITE_OUTPUTS))
        self.assertFalse(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_explicit_isolated_test_module_selects_its_real_prefix(self) -> None:
        path = "crates/wenlan-core/src/lint/pages/security_test.rs"
        plan = plan_for(path)

        self.assertEqual(
            plan["workspace_lib"],
            {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": f"{GUARD} | {SECURITY}",
            },
        )
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})

    def test_extant_core_integration_file_selects_only_its_test_target(self) -> None:
        path = "crates/wenlan-core/tests/folder_ingest_e2e.rs"
        plan = plan_for(path)

        # Only the repository drift guard rides along in workspace-lib.
        self.assertEqual(plan["workspace_lib"], {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": GUARD,
            })
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(
            plan["core_integration"],
            {"mode": "targets", "targets": ["folder_ingest_e2e"]},
        )

    def test_extant_cli_integration_file_selects_only_its_test_target(self) -> None:
        path = "crates/wenlan-cli/tests/distribution.rs"
        plan = plan_for(path)

        # Only the repository drift guard rides along in workspace-lib.
        self.assertEqual(plan["workspace_lib"], {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": GUARD,
            })
        self.assertEqual(
            plan["cli_server_integration"],
            {
                "mode": "targets",
                "targets": {"wenlan": ["distribution"]},
            },
        )
        self.assertEqual(plan["core_integration"], {"mode": "skip"})

    def test_extant_contract_integration_selects_only_its_target(self) -> None:
        path = "crates/wenlan-mcp/tests/real_router.rs"
        plan = plan_for(path)

        # Only the repository drift guard rides along in workspace-lib.
        self.assertEqual(plan["workspace_lib"], {
                "mode": "filterset",
                "packages": ["wenlan-core"],
                "filterset": GUARD,
            })
        self.assertEqual(
            plan["contract_integration"],
            {
                "mode": "targets",
                "targets": {"wenlan-mcp": ["real_router"]},
            },
        )


class PluginOwnerTests(unittest.TestCase):
    PR_415_PATHS = (
        "plugin-codex/skills/setup/SKILL.md",
        "plugin/skills/setup/SKILL.md",
    )

    def test_pr_415_exact_paths_are_owned_without_full_rust_fallback(self) -> None:
        plan = plan_for(*self.PR_415_PATHS)

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(plan["contract_integration"], {"mode": "skip"})
        self.assertEqual(plan["canonical_smokes"], {"mode": "skip"})

    def test_mixed_rust_and_pr_415_diff_keeps_the_rust_only_plan(self) -> None:
        rust_path = "crates/wenlan-server/src/routes.rs"
        rust_only = plan_for(rust_path)
        mixed = plan_for(rust_path, *self.PR_415_PATHS)

        for suite in (
            "workspace_lib",
            "cli_server_integration",
            "core_integration",
            "contract_integration",
            "canonical_smokes",
        ):
            self.assertEqual(mixed[suite], rust_only[suite])
        self.assertEqual(mixed["mode"], "differential")

    def test_every_plugin_job_owned_path_is_ignored_by_cargo_ownership(self) -> None:
        paths = (
            "plugin/skills/setup/SKILL.md",
            "plugin-codex/skills/setup/SKILL.md",
            ".agents/plugins/wenlan/skills/setup/SKILL.md",
            ".claude-plugin/marketplace.json",
            "plugin-contract.json",
            "scripts/validate-codex-plugin-slice.py",
            "scripts/validate-plugin-contract.py",
            "scripts/validate-plugin-contract.test.sh",
            "scripts/gen-plugin-verbs.mjs",
            "scripts/gen-plugin-verbs.test.mjs",
            "scripts/gen-codex-plugin.mjs",
            "scripts/gen-codex-plugin.test.mjs",
            "tooling/plugin-agents/skills/wenlan/SKILL.md",
            "tooling/plugin-agents/overlay.json",
            "scripts/gen-agent-skills.mjs",
            "scripts/gen-agent-skills.test.mjs",
        )

        for path in paths:
            with self.subTest(path=path):
                plan = plan_for(path)
                self.assertEqual(plan["mode"], "differential")
                self.assertFalse(any(required_suite_outputs(plan).values()))


class NonRustOwnerTests(unittest.TestCase):
    def assert_non_rust_owner(self, *paths: str) -> None:
        plan = plan_for(*paths)
        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(plan["contract_integration"], {"mode": "skip"})
        self.assertEqual(plan["canonical_smokes"], {"mode": "skip"})
        self.assertFalse(any(required_suite_outputs(plan).values()))

    def test_exact_docs_only_paths_have_no_rust_suites(self) -> None:
        paths = (
            "README.md",
            "docs/windows-vulkan.md",
            "crates/wenlan-core/AGENTS.md",
            "LICENSE",
            "scripts/check-readme-translations.py",
            "scripts/check-readme-translations.test.sh",
            "scripts/update-readme-eval.py",
            "scripts/update-readme-eval.test.py",
            "scripts/validate-versions.sh",
            "scripts/validate-versions.test.sh",
            "scripts/check-agents-budget.py",
            "scripts/check-agents-budget.test.py",
        )

        for path in paths:
            with self.subTest(path=path):
                self.assert_non_rust_owner(path)

    def test_exact_npm_only_paths_have_no_rust_suites(self) -> None:
        for path in (
            "crates/wenlan-cli/npm/package.json",
            "crates/wenlan-mcp/npm/install.js",
        ):
            with self.subTest(path=path):
                self.assert_non_rust_owner(path)

    def test_git_hook_contract_paths_have_no_rust_suites(self) -> None:
        for path in (
            ".githooks/pre-commit",
            ".githooks/pre-push",
            "scripts/git-hooks.test.sh",
        ):
            with self.subTest(path=path):
                self.assert_non_rust_owner(path)

    def test_docs_npm_and_plugin_only_diff_stays_on_fast_lanes(self) -> None:
        self.assert_non_rust_owner(
            "docs/windows-vulkan.md",
            "crates/wenlan-mcp/npm/install.js",
            "plugin/skills/setup/SKILL.md",
        )

    def test_non_rust_owners_do_not_widen_a_mixed_rust_plan(self) -> None:
        rust_path = "crates/wenlan-server/src/routes.rs"
        rust_only = plan_for(rust_path)
        mixed = plan_for(
            rust_path,
            "docs/windows-vulkan.md",
            "crates/wenlan-mcp/npm/install.js",
            "plugin/skills/setup/SKILL.md",
        )

        for suite in (
            "workspace_lib",
            "cli_server_integration",
            "core_integration",
            "contract_integration",
            "canonical_smokes",
        ):
            self.assertEqual(mixed[suite], rust_only[suite])

    def test_cli_readme_is_owned_by_the_cli_package_not_docs(self) -> None:
        plan = plan_for("crates/wenlan-cli/README.md")

        self.assertNotEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertIn("wenlan", plan["workspace_lib"].get("packages", []))
        groups = command_groups_for("workspace-lib", plan, cargo_metadata())
        self.assertTrue(
            any("--bin" in group and "wenlan" in group for group in groups),
            groups,
        )

    def test_filterset_route_keeps_the_cli_bin_tests(self) -> None:
        # A README edit beside an isolated core test takes the filterset route;
        # the unarchived command must still run the `wenlan` bin drift test.
        plan = plan_for(
            "crates/wenlan-cli/README.md",
            "crates/wenlan-core/src/lint/pages/security_test.rs",
        )

        self.assertEqual(plan["workspace_lib"]["mode"], "filterset")
        groups = command_groups_for("workspace-lib", plan, cargo_metadata())
        self.assertEqual(len(groups), 1)
        self.assertEqual(groups[0][-2:], ["--bin", "wenlan"])
        self.assertNotIn("wenlan-server", groups[0])

    def test_other_crate_readmes_stay_on_the_docs_lane(self) -> None:
        for path in ("crates/wenlan-mcp/README.md", "crates/wenlan-server/README.md"):
            with self.subTest(path=path):
                self.assert_non_rust_owner(path)

    def test_markdown_test_fixture_is_not_misclassified_as_docs_only(self) -> None:
        plan = plan_for("crates/wenlan-core/tests/fixtures/example.md")

        self.assertEqual(plan["mode"], "full")
        self.assertTrue(required_suite_outputs(plan)["rust-ci-required"])


class AppOwnerTests(unittest.TestCase):
    def test_types_source_change_never_selects_wenlan_app(self) -> None:
        # wenlan-app path-depends on wenlan-types in real Cargo metadata, but
        # the app crate carries its own CI lane and must stay out of the
        # reverse-dependency closure the Rust planner selects.
        plan = plan_for("crates/wenlan-types/src/responses.rs")

        self.assertEqual(plan["workspace_lib"]["mode"], "packages")
        self.assertNotIn("wenlan-app", plan["workspace_lib"]["packages"])

    def test_app_only_diff_has_no_rust_suites(self) -> None:
        plan = plan_for("app/src/main.rs", "app/ui/App.tsx", "package.json")

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertEqual(plan["cli_server_integration"], {"mode": "skip"})
        self.assertEqual(plan["core_integration"], {"mode": "skip"})
        self.assertEqual(plan["contract_integration"], {"mode": "skip"})
        self.assertEqual(plan["canonical_smokes"], {"mode": "skip"})
        # App paths keep the fast fmt/clippy gate (rustfmt/clippy don't need
        # GTK to lint text), but select zero packages, so the workspace lint
        # step still runs with no wenlan-app compile in scope.
        outputs = required_suite_outputs(plan)
        self.assertFalse(outputs["workspace-lib-required"])
        self.assertFalse(outputs["cli-server-integration-required"])
        self.assertFalse(outputs["core-integration-required"])
        self.assertFalse(outputs["contract-integration-required"])
        self.assertFalse(outputs["canonical-smokes-required"])
        self.assertFalse(outputs["rust-ci-required"])
        self.assertEqual(clippy_command_for(plan, cargo_metadata()), [])

    def test_app_eval_fixture_falls_through_to_full_plan(self) -> None:
        # app/eval/** is consumed by wenlan-core tests, not app-only, so it
        # must keep the full-plan fallback rather than being swallowed by the
        # app-job classifier.
        plan = plan_for("app/eval/somefixture.json")

        self.assertEqual(plan["mode"], "full")
        self.assertIn("unowned changed path: app/eval/somefixture.json", plan["reasons"])

    def test_app_cargo_toml_is_app_owned_not_a_full_plan_trigger(self) -> None:
        plan = plan_for("app/Cargo.toml")

        self.assertEqual(plan["mode"], "differential")
        self.assertEqual(plan["workspace_lib"], {"mode": "skip"})
        self.assertFalse(required_suite_outputs(plan)["rust-ci-required"])
        self.assertEqual(clippy_command_for(plan, cargo_metadata()), [])


class SuiteOutputTests(unittest.TestCase):
    def test_behavioral_source_requires_lib_integration_and_canonical_smokes(
        self,
    ) -> None:
        outputs = required_suite_outputs(
            plan_for("crates/wenlan-server/src/routes.rs")
        )

        self.assertEqual(
            outputs,
            {
                "fmt-required": True,
                "clippy-required": True,
                "workspace-lib-required": True,
                "cli-server-integration-required": True,
                "core-integration-required": False,
                "contract-integration-required": True,
                "canonical-smokes-required": True,
                "canonical-acceptance-required": True,
                "linux-integration-required": True,
                "rust-ci-required": True,
            },
        )

    def test_direct_integration_requires_only_its_canonical_suite(self) -> None:
        outputs = required_suite_outputs(
            plan_for("crates/wenlan-cli/tests/distribution.rs")
        )

        # The repository drift guard is the only workspace-lib selection.
        self.assertTrue(outputs["workspace-lib-required"])
        self.assertTrue(outputs["cli-server-integration-required"])
        self.assertFalse(outputs["core-integration-required"])
        self.assertFalse(outputs["contract-integration-required"])
        self.assertFalse(outputs["canonical-smokes-required"])
        self.assertTrue(outputs["canonical-acceptance-required"])
        self.assertTrue(outputs["linux-integration-required"])
        self.assertTrue(outputs["rust-ci-required"])

    def test_linux_integration_output_requires_core_or_cli_suite(self) -> None:
        cli_only = required_suite_outputs(plan_for("crates/wenlan-cli/tests/distribution.rs"))
        core_only = required_suite_outputs(
            plan_for("crates/wenlan-core/tests/folder_ingest_e2e.rs")
        )

        self.assertTrue(cli_only["cli-server-integration-required"])
        self.assertFalse(cli_only["core-integration-required"])
        self.assertTrue(cli_only["linux-integration-required"])
        self.assertFalse(core_only["cli-server-integration-required"])
        self.assertTrue(core_only["core-integration-required"])
        self.assertTrue(core_only["linux-integration-required"])

    def test_isolated_and_plugin_paths_do_not_require_canonical_acceptance(
        self,
    ) -> None:
        isolated = required_suite_outputs(
            plan_for("crates/wenlan-core/src/lint/pages/security_test.rs")
        )
        plugin = required_suite_outputs(
            plan_for("plugin-codex/skills/setup/SKILL.md")
        )

        self.assertTrue(isolated["workspace-lib-required"])
        self.assertFalse(isolated["canonical-acceptance-required"])
        self.assertFalse(any(plugin.values()))

    def test_full_cargo_plan_requires_every_suite_and_only_relevant_daily_gate(
        self,
    ) -> None:
        outputs = required_suite_outputs(plan_for("Cargo.lock"))

        self.assertTrue(all(outputs[name] for name in RUST_SUITE_OUTPUTS))
        self.assertFalse(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_daily_gate_routes_exact_input_classes(self) -> None:
        cases = {
            "crates/wenlan-server/src/routes.rs": (True, True),
            "Cargo.toml": (False, True),
            "Cargo.lock": (False, True),
            "rust-toolchain.toml": (False, True),
            "clippy.toml": (False, True),
            "crates/wenlan-core/Cargo.toml": (False, True),
            "crates/wenlan-core/build.rs": (True, True),
            "crates/wenlan-core/native/bridge.cpp": (False, True),
            M5_READER_PATHS[0]: (False, False),
            ".config/nextest.toml": (False, False),
            ".github/workflows/ci.yml": (False, False),
            "scripts/ci_test_plan.py": (False, False),
            ".githooks/pre-commit": (False, False),
            ".githooks/pre-push": (False, False),
            "scripts/git-hooks.test.sh": (False, False),
            "docs/windows-vulkan.md": (False, False),
            "plugin-codex/skills/setup/SKILL.md": (False, False),
            "crates/wenlan-mcp/npm/install.js": (False, False),
        }

        for event_name in ("pull_request", "merge_group", "push"):
            for path, (fmt_required, clippy_required) in cases.items():
                with self.subTest(event_name=event_name, path=path):
                    outputs = required_suite_outputs(
                        plan_for(path, event_name=event_name)
                    )
                    self.assertEqual(outputs["fmt-required"], fmt_required)
                    self.assertEqual(outputs["clippy-required"], clippy_required)

    def test_mixed_contract_and_rust_source_requires_both_daily_gates(self) -> None:
        outputs = required_suite_outputs(
            plan_for(M5_READER_PATHS[0], "crates/wenlan-core/src/search.rs")
        )

        self.assertTrue(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_deleted_rust_and_non_rust_fallbacks_keep_clippy_fail_closed(
        self,
    ) -> None:
        cases = (
            (M5_READER_PATHS[0], set(), False),
            ("config/new-ci-input.json", {"config/new-ci-input.json"}, False),
            ("crates/wenlan-server/tests/graceful_shutdown.rs", set(), True),
        )

        for path, existing_paths, fmt_required in cases:
            with self.subTest(path=path):
                outputs = required_suite_outputs(
                    plan_for(path, existing_paths=existing_paths)
                )
                self.assertEqual(outputs["fmt-required"], fmt_required)
                self.assertTrue(outputs["clippy-required"])

    def test_daily_gate_output_fields_reject_missing_or_non_boolean_mutations(
        self,
    ) -> None:
        for field, mutation in (
            ("fmt_required", None),
            ("fmt_required", "true"),
            ("clippy_required", None),
            ("clippy_required", 1),
        ):
            with self.subTest(field=field, mutation=mutation):
                plan = plan_for("crates/wenlan-core/src/search.rs")
                if mutation is None:
                    plan.pop(field)
                else:
                    plan[field] = mutation
                with self.assertRaisesRegex(PlanError, "has no boolean"):
                    required_suite_outputs(plan)

    def test_non_pr_empty_inventory_keeps_both_daily_gate_backstops(self) -> None:
        plan = build_plan(
            [],
            cargo_metadata(),
            event_name="workflow_dispatch",
            existing_paths=set(),
        )

        outputs = required_suite_outputs(plan)
        self.assertTrue(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_plan_command_writes_each_required_suite_output(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            metadata_path = Path(directory) / "metadata.json"
            output_path = Path(directory) / "github-output.txt"
            metadata_path.write_text(json.dumps(cargo_metadata()), encoding="utf-8")
            result = subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).with_name("ci_test_plan.py")),
                    "plan",
                    "--changed-files-json",
                    json.dumps(["Cargo.lock"]),
                    "--metadata-file",
                    str(metadata_path),
                    "--event-name",
                    "pull_request",
                    "--github-output",
                    str(output_path),
                ],
                check=False,
                capture_output=True,
                text=True,
                cwd=Path(__file__).parent.parent,
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            output = output_path.read_text(encoding="utf-8")
            for name in (
                *RUST_SUITE_OUTPUTS,
                "clippy-required",
            ):
                self.assertIn(f"{name}=true\n", output)
            self.assertIn("fmt-required=false\n", output)

    def test_platform_plan_command_accepts_empty_filtered_push_inventory(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as directory:
            metadata_path = Path(directory) / "metadata.json"
            output_path = Path(directory) / "github-output.txt"
            metadata_path.write_text(json.dumps(cargo_metadata()), encoding="utf-8")
            result = subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).with_name("ci_test_plan.py")),
                    "plan",
                    "--scope",
                    "platform",
                    "--changed-files-json",
                    "[]",
                    "--metadata-file",
                    str(metadata_path),
                    "--event-name",
                    "push",
                    "--github-output",
                    str(output_path),
                ],
                check=False,
                capture_output=True,
                text=True,
                cwd=Path(__file__).parent.parent,
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            output = output_path.read_text(encoding="utf-8")
            for name in (*RUST_SUITE_OUTPUTS, "fmt-required", "clippy-required"):
                self.assertIn(f"{name}=false\n", output)

class FailClosedTests(unittest.TestCase):
    def test_deleted_integration_target_falls_back_to_owning_package_suite(self) -> None:
        path = "crates/wenlan-server/tests/graceful_shutdown.rs"
        plan = plan_for(path, existing_paths=set())

        self.assertEqual(
            plan["cli_server_integration"],
            {"mode": "packages", "packages": ["wenlan-server"]},
        )

    def test_shared_test_helper_falls_back_to_all_suites(self) -> None:
        plan = plan_for("crates/wenlan-core/src/lint/test_support.rs")

        self.assertEqual(plan["mode"], "full")
        self.assertEqual(plan["workspace_lib"], {"mode": "full"})
        self.assertEqual(plan["cli_server_integration"], {"mode": "full"})
        self.assertEqual(plan["core_integration"], {"mode": "full"})
        self.assertEqual(plan["contract_integration"], {"mode": "full"})

    def test_unknown_workspace_rust_path_falls_back_to_all_suites(self) -> None:
        plan = plan_for("crates/new-crate/src/lib.rs")

        self.assertEqual(plan["mode"], "full")

    def test_unknown_non_plugin_repository_path_stays_fail_closed(self) -> None:
        plan = plan_for("config/new-ci-input.json")

        self.assertEqual(plan["mode"], "full")
        self.assertEqual(plan["canonical_smokes"], {"mode": "full"})
        outputs = required_suite_outputs(plan)
        self.assertTrue(all(outputs[name] for name in RUST_SUITE_OUTPUTS))
        self.assertFalse(outputs["fmt-required"])
        self.assertTrue(outputs["clippy-required"])

    def test_cargo_build_native_and_ci_inputs_fall_back_to_all_suites(self) -> None:
        for path in [
            "Cargo.lock",
            "crates/wenlan-core/Cargo.toml",
            "crates/wenlan-core/build.rs",
            "crates/wenlan-core/native/bridge.cpp",
            ".config/nextest.toml",
            ".github/workflows/ci.yml",
            "scripts/ci_test_plan.py",
        ]:
            with self.subTest(path=path):
                self.assertEqual(plan_for(path)["mode"], "full")

    def test_push_uses_the_same_differential_plan_as_pull_request(self) -> None:
        path = "crates/wenlan-server/src/routes.rs"
        pull_request = plan_for(path)
        push = plan_for(path, event_name="push")

        self.assertEqual(push, pull_request)
        self.assertEqual(push["mode"], "differential")

    def test_release_manual_and_unknown_events_keep_full_backstop(self) -> None:
        for event_name in ("release-please", "workflow_dispatch", "schedule"):
            with self.subTest(event_name=event_name):
                plan = build_plan(
                    [],
                    cargo_metadata(),
                    event_name=event_name,
                    existing_paths=set(),
                )

                self.assertEqual(plan["mode"], "full")
                self.assertTrue(all(required_suite_outputs(plan).values()))

    def test_differential_event_without_diff_inventory_fails_closed(self) -> None:
        for event_name in ("pull_request", "push"):
            with self.subTest(event_name=event_name):
                with self.assertRaisesRegex(
                    PlanError, "changed path inventory is empty"
                ):
                    build_plan(
                        [],
                        cargo_metadata(),
                        event_name=event_name,
                        existing_paths=set(),
                    )

    def test_push_deletions_and_unknown_paths_stay_fail_closed_full(self) -> None:
        for path, existing_paths in (
            (M5_READER_PATHS[0], set()),
            ("config/new-ci-input.json", {"config/new-ci-input.json"}),
        ):
            with self.subTest(path=path):
                plan = plan_for(
                    path,
                    existing_paths=existing_paths,
                    event_name="push",
                )
                self.assertEqual(plan["mode"], "full")

    def run_plan_command(self, event_name: str, scope: str, *paths: str) -> dict:
        with tempfile.TemporaryDirectory() as raw:
            metadata_path = Path(raw, "metadata.json")
            metadata_path.write_text(json.dumps(cargo_metadata()), encoding="utf-8")
            output_path = Path(raw, "output")
            subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).with_name("ci_test_plan.py")),
                    "plan",
                    "--scope",
                    scope,
                    "--changed-files-json",
                    json.dumps(paths),
                    "--metadata-file",
                    str(metadata_path),
                    "--event-name",
                    event_name,
                    "--github-output",
                    str(output_path),
                ],
                check=True,
                capture_output=True,
                cwd=Path(__file__).parent.parent,
            )
            lines = output_path.read_text(encoding="utf-8").splitlines()
        return dict(line.split("=", 1) for line in lines)

    def test_merge_queue_skips_only_the_linux_rust_test_jobs(self) -> None:
        path = "crates/wenlan-server/src/routes.rs"
        pull_request = self.run_plan_command("pull_request", "canonical", path)
        queue = self.run_plan_command("merge_group", "canonical", path)

        skipped = {
            "workspace-lib-required",
            "linux-integration-required",
            "contract-integration-required",
            "canonical-smokes-required",
        }
        self.assertEqual({pull_request[name] for name in skipped}, {"true"})
        self.assertEqual(queue, pull_request | dict.fromkeys(skipped, "false"))
        # Windows and macOS jobs read the platform plan, which stays whole.
        self.assertEqual(
            self.run_plan_command("merge_group", "platform", path),
            self.run_plan_command("pull_request", "platform", path),
        )

    def test_main_push_tests_the_whole_tree_whatever_changed(self) -> None:
        # GitHub drops a waiting main run when the next PR lands, so the run
        # that finishes must cover what the dropped one would have.
        output = self.run_plan_command("push", "canonical", "README.md")

        self.assertEqual(json.loads(output.pop("test-plan"))["mode"], "full")
        self.assertEqual(set(output.values()), {"true"})

    def test_malformed_metadata_fails_instead_of_emitting_empty_plan(self) -> None:
        with self.assertRaises(PlanError):
            build_plan(
                ["crates/wenlan-server/src/routes.rs"],
                {"packages": []},
                event_name="pull_request",
                existing_paths={"crates/wenlan-server/src/routes.rs"},
            )


class CommandGenerationTests(unittest.TestCase):
    def test_pr_clippy_uses_affected_dependency_closure(self) -> None:
        plan = plan_for("crates/wenlan-server/src/routes.rs")

        self.assertEqual(
            affected_package_names(plan, cargo_metadata()),
            ["wenlan-mcp", "wenlan-server"],
        )
        self.assertEqual(
            clippy_command_for(plan, cargo_metadata()),
            [
                "cargo",
                "clippy",
                "-p",
                "wenlan-mcp",
                "-p",
                "wenlan-server",
                "--lib",
                "--bins",
                "--profile",
                "test",
                "--",
                "-D",
                "warnings",
            ],
        )

    def test_direct_integration_change_keeps_test_target_clippy(self) -> None:
        plan = plan_for("crates/wenlan-mcp/tests/real_router.rs")

        self.assertEqual(
            clippy_command_for(plan, cargo_metadata()),
            [
                "cargo",
                "clippy",
                "-p",
                "wenlan-mcp",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )

    def test_main_plan_keeps_full_workspace_clippy_backstop(self) -> None:
        plan = plan_for("Cargo.lock")

        self.assertEqual(
            clippy_command_for(plan, cargo_metadata()),
            [
                "cargo",
                "clippy",
                "--workspace",
                "--exclude",
                "wenlan-app",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )

    def test_local_push_defers_the_full_workspace_suite_to_ci(self) -> None:
        # A shared build input widens the plan to the whole workspace. CI still
        # runs that suite through `workspace-lib-required`; pre-push stops at
        # Clippy so a broad change stays pushable from every platform.
        plan = plan_for("Cargo.lock")

        self.assertEqual(plan["workspace_lib"]["mode"], "full")
        self.assertEqual(local_test_commands_for(plan, cargo_metadata()), [])
        self.assertEqual(
            clippy_command_for(plan, cargo_metadata()),
            [
                "cargo",
                "clippy",
                "--workspace",
                "--exclude",
                "wenlan-app",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )

    def test_local_push_runs_affected_libs_and_only_direct_integration(self) -> None:
        source_plan = plan_for("crates/wenlan-server/src/routes.rs")
        target_plan = plan_for("crates/wenlan-mcp/tests/real_router.rs")

        self.assertEqual(
            local_test_commands_for(source_plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "test",
                    "-p",
                    "wenlan-mcp",
                    "-p",
                    "wenlan-server",
                    "--lib",
                ],
                [
                    "cargo",
                    "test",
                    "-p",
                    "wenlan-server",
                    "--bin",
                    "wenlan-server",
                ],
                ["cargo", "test", "-p", "wenlan-core", "--lib", "drift_guard::"],
            ],
        )
        self.assertEqual(
            local_test_commands_for(target_plan, cargo_metadata()),
            [
                ["cargo", "test", "-p", "wenlan-core", "--lib", "drift_guard::"],
                ["cargo", "test", "-p", "wenlan-mcp", "--test", "real_router"],
            ],
        )

    def test_local_push_runs_isolated_modules_by_exact_cargo_prefix(self) -> None:
        plan = plan_for(
            "crates/wenlan-core/src/drift_guard/r4_test_support_raw_manifest.txt"
        )

        self.assertEqual(
            local_test_commands_for(plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "test",
                    "-p",
                    "wenlan-core",
                    "--lib",
                    "drift_guard::r4_test_support_test::",
                ]
            ],
        )

    def test_m5_reader_owner_uses_exact_local_and_nextest_commands(self) -> None:
        plan = plan_for(M5_READER_PATHS[0])

        self.assertEqual(
            local_test_commands_for(plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "test",
                    "-p",
                    "wenlan-core",
                    "--lib",
                    "drift_guard::m5_reader_inventory_matches_current_tree",
                    "--",
                    "--exact",
                ]
            ],
        )
        self.assertEqual(
            command_groups_for("workspace-lib", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan-core",
                    "--lib",
                    "-E",
                    M5_READER_FILTERSET,
                ]
            ],
        )

    def test_m5_reader_archive_defers_exact_selector_to_run(self) -> None:
        plan = plan_for(M5_READER_PATHS[0])

        archive = archive_command_for(
            plan,
            cargo_metadata(),
            archive_file="/tmp/workspace-lib.tar.zst",
        )
        run = command_groups_for(
            "workspace-lib",
            plan,
            cargo_metadata(),
            partition="slice:1/2",
            archive_file="/tmp/workspace-lib.tar.zst",
            workspace_remap="/repo",
        )

        self.assertEqual(
            archive,
            [
                "cargo",
                "nextest",
                "archive",
                "--archive-file",
                "/tmp/workspace-lib.tar.zst",
                "-p",
                "wenlan-core",
                "--lib",
            ],
        )
        self.assertNotIn("-E", archive)
        self.assertEqual(
            run,
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "--archive-file",
                    "/tmp/workspace-lib.tar.zst",
                    "--workspace-remap",
                    "/repo",
                    "-E",
                    M5_READER_FILTERSET,
                    "--no-tests=pass",
                    "--partition",
                    "slice:1/2",
                ]
            ],
        )

    def test_local_push_preserves_mixed_broad_and_isolated_owners(self) -> None:
        plan = plan_for(
            "crates/wenlan-mcp/src/tools.rs",
            "crates/wenlan-core/src/lint/pages/security_test.rs",
        )

        self.assertEqual(plan["workspace_lib"]["mode"], "filterset")
        self.assertEqual(
            local_test_commands_for(plan, cargo_metadata()),
            [
                ["cargo", "test", "-p", "wenlan-mcp", "--lib"],
                ["cargo", "test", "-p", "wenlan-core", "--lib", "drift_guard::"],
                [
                    "cargo",
                    "test",
                    "-p",
                    "wenlan-core",
                    "--lib",
                    "lint::pages::fs::tests::security_cases::",
                ],
            ],
        )

    def test_local_push_rejects_unrecognized_filterset_text(self) -> None:
        plan = plan_for(
            "crates/wenlan-core/src/drift_guard/r4_test_support_raw_manifest.txt"
        )
        plan["workspace_lib"]["filterset"] = "all()"

        with self.assertRaisesRegex(PlanError, "not locally executable"):
            local_test_commands_for(plan, cargo_metadata())

    def test_contract_target_generates_required_target_only_command(self) -> None:
        plan = plan_for("crates/wenlan-types/tests/page_draft_wire.rs")

        self.assertEqual(
            command_groups_for("contract-integration", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan-types",
                    "--test",
                    "page_draft_wire",
                ]
            ],
        )

    def test_partition_rejects_shell_text_and_non_workspace_suites(self) -> None:
        plan = plan_for("Cargo.lock")
        for partition in ["slice:0/2", "slice:3/2", "slice:1/2;echo unsafe"]:
            with self.subTest(partition=partition):
                with self.assertRaisesRegex(PlanError, "invalid nextest partition"):
                    command_groups_for(
                        "workspace-lib",
                        plan,
                        cargo_metadata(),
                        partition=partition,
                    )
        with self.assertRaisesRegex(PlanError, "only supported for workspace-lib"):
            command_groups_for(
                "core-integration",
                plan,
                cargo_metadata(),
                partition="slice:1/2",
            )

    def test_workspace_partition_is_appended_without_changing_the_plan(self) -> None:
        plan = plan_for("Cargo.lock")

        self.assertEqual(
            command_groups_for(
                "workspace-lib",
                plan,
                cargo_metadata(),
                partition="slice:1/2",
            ),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "--workspace",
                    "--exclude",
                    "wenlan-app",
                    "--lib",
                    "--bin",
                    "wenlan-server",
                    "--bin",
                    "wenlan",
                    "--partition",
                    "slice:1/2",
                ]
            ],
        )

    def test_live_workspace_full_run_excludes_wenlan_app_without_an_archive(
        self,
    ) -> None:
        # A direct `run --suite workspace-lib` without --archive-file hits the
        # unarchived nextest-run branch of a full plan. A full plan must never
        # compile wenlan-app through this surface either, not just the
        # archive-file path exercised above.
        plan = plan_for("Cargo.lock")

        self.assertEqual(
            command_groups_for("workspace-lib", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "--workspace",
                    "--exclude",
                    "wenlan-app",
                    "--lib",
                    "--bin",
                    "wenlan-server",
                    "--bin",
                    "wenlan",
                ]
            ],
        )

    def test_workspace_package_plan_is_an_argv_vector_without_shell_text(self) -> None:
        plan = plan_for("crates/wenlan-server/src/routes.rs")

        self.assertEqual(
            command_groups_for("workspace-lib", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan-core",
                    "-p",
                    "wenlan-mcp",
                    "-p",
                    "wenlan-server",
                    "--lib",
                    "-E",
                    f"package(wenlan-mcp) | package(wenlan-server) | {GUARD}",
                    "--bin",
                    "wenlan-server",
                ]
            ],
        )

    def test_full_workspace_archive_compiles_the_complete_lib_inventory(self) -> None:
        plan = plan_for("Cargo.lock")

        self.assertEqual(
            archive_command_for(
                plan,
                cargo_metadata(),
                archive_file="/tmp/workspace-lib.tar.zst",
            ),
            [
                "cargo",
                "nextest",
                "archive",
                "--archive-file",
                "/tmp/workspace-lib.tar.zst",
                "--workspace",
                "--exclude",
                "wenlan-app",
                "--lib",
                "--bin",
                "wenlan-server",
                "--bin",
                "wenlan",
            ],
        )

    def test_macos_archive_builds_each_no_feature_owner_once(self) -> None:
        plan = plan_for("Cargo.lock")

        commands = macos_archive_commands_for(
            plan,
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            include_m4=True,
        )

        self.assertEqual(len(commands), 2)
        selection = ["--workspace", "--exclude", "wenlan-app"]
        self.assertEqual(
            commands[0],
            [
                "cargo",
                "nextest",
                "archive",
                "--archive-file",
                str(Path("/tmp/macos-nextest/workspace-lib.tar.zst")),
                *selection,
                "--lib",
                "--bin",
                "wenlan-server",
                "--bin",
                "wenlan",
            ],
        )
        # The same package selection, or Cargo compiles the dependencies again.
        integration = commands[1]
        self.assertEqual(
            integration[3:8],
            [
                "--archive-file",
                str(Path("/tmp/macos-nextest/cli-server-integration-1.tar.zst")),
                *selection,
            ],
        )
        names = {
            integration[index + 1]
            for index, argument in enumerate(integration)
            if argument == "--test"
        }
        targets = {
            package["name"]: {
                target["name"] for target in package["targets"] if "test" in target["kind"]
            }
            for package in macos_metadata()["packages"]
        }
        self.assertEqual(
            names, targets["wenlan"] | targets["wenlan-server"] | {"m4_community_gates"}
        )
        self.assertEqual(
            integration[-2:],
            [
                "-E",
                "package(=wenlan) | package(=wenlan-server) | "
                "(package(=wenlan-core) & binary(=m4_community_gates))",
            ],
        )
        self.assertNotIn("--features", [argument for command in commands for argument in command])

    def test_macos_archive_keeps_narrow_plans_narrow(self) -> None:
        commands = macos_archive_commands_for(
            plan_for("crates/wenlan-server/src/routes.rs"),
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            include_m4=True,
        )

        self.assertTrue(all("--workspace" not in command for command in commands))
        self.assertEqual(commands[-1][-4:], ["-p", "wenlan-core", "--test", "m4_community_gates"])

    def test_macos_archive_runs_every_owner_over_the_same_three_slices(self) -> None:
        plan = plan_for("Cargo.lock")

        commands = macos_archive_run_commands_for(
            plan,
            macos_metadata(),
            archive_dir="/tmp/macos-nextest",
            workspace_remap="/repo",
            partition="slice:2/3",
            include_m4=True,
        )

        self.assertEqual(len(commands), 3)
        self.assertTrue(
            all(command[-2:] == ["--partition", "slice:2/3"] for command in commands)
        )
        self.assertEqual(
            [
                Path(command[command.index("--archive-file") + 1]).name
                for command in commands
            ],
            [
                "workspace-lib.tar.zst",
                "cli-server-integration-1.tar.zst",
                "cli-server-integration-1.tar.zst",
            ],
        )
        m4 = "package(=wenlan-core) & binary(=m4_community_gates)"
        self.assertEqual(
            [command[command.index("-E") + 1] for command in commands[1:]],
            [f"not ({m4})", m4],
        )
        self.assertTrue(all("--workspace-remap" in command for command in commands))

    def test_macos_archive_rejects_a_missing_m4_target(self) -> None:
        metadata = macos_metadata()
        core = next(
            package for package in metadata["packages"] if package["name"] == "wenlan-core"
        )
        core["targets"] = [
            target for target in core["targets"] if target["name"] != "m4_community_gates"
        ]

        with self.assertRaisesRegex(PlanError, "no m4_community_gates target"):
            macos_archive_commands_for(
                plan_for("Cargo.lock"),
                metadata,
                archive_dir="/tmp/macos-nextest",
                include_m4=True,
            )

    def test_package_archive_compiles_only_selected_package_libs(self) -> None:
        plan = plan_for("crates/wenlan-server/src/routes.rs")

        self.assertEqual(
            archive_command_for(
                plan,
                cargo_metadata(),
                archive_file="/tmp/workspace-lib.tar.zst",
            ),
            [
                "cargo",
                "nextest",
                "archive",
                "--archive-file",
                "/tmp/workspace-lib.tar.zst",
                "-p",
                "wenlan-core",
                "-p",
                "wenlan-mcp",
                "-p",
                "wenlan-server",
                "--lib",
                "--bin",
                "wenlan-server",
            ],
        )

    def test_filterset_archive_defers_test_selector_until_partition_run(self) -> None:
        plan = plan_for(
            "crates/wenlan-core/src/lint/pages/security_test.rs"
        )
        filterset = f"{GUARD} | {SECURITY}"

        archive = archive_command_for(
            plan,
            cargo_metadata(),
            archive_file="/tmp/workspace-lib.tar.zst",
        )
        run = command_groups_for(
            "workspace-lib",
            plan,
            cargo_metadata(),
            partition="slice:2/2",
            archive_file="/tmp/workspace-lib.tar.zst",
            workspace_remap="/repo",
        )

        self.assertEqual(
            archive,
            [
                "cargo",
                "nextest",
                "archive",
                "--archive-file",
                "/tmp/workspace-lib.tar.zst",
                "-p",
                "wenlan-core",
                "--lib",
            ],
        )
        self.assertNotIn("-E", archive)
        self.assertEqual(
            run,
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "--archive-file",
                    "/tmp/workspace-lib.tar.zst",
                    "--workspace-remap",
                    "/repo",
                    "-E",
                    filterset,
                    "--no-tests=pass",
                    "--partition",
                    "slice:2/2",
                ]
            ],
        )

    def test_archive_run_requires_a_safe_workspace_remap(self) -> None:
        plan = plan_for("Cargo.lock")

        with self.assertRaisesRegex(PlanError, "requires workspace-remap"):
            command_groups_for(
                "workspace-lib",
                plan,
                cargo_metadata(),
                archive_file="/tmp/workspace-lib.tar.zst",
            )
        with self.assertRaisesRegex(PlanError, "non-empty path argument"):
            archive_command_for(
                plan,
                cargo_metadata(),
                archive_file="--unexpected-option",
            )

    def test_isolated_module_uses_literal_nextest_filterset_argument(self) -> None:
        plan = plan_for(
            "crates/wenlan-core/src/lint/pages/security_test.rs"
        )

        self.assertEqual(
            command_groups_for("workspace-lib", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan-core",
                    "--lib",
                    "-E",
                    f"{GUARD} | {SECURITY}",
                ]
            ],
        )

    def test_owned_cli_target_is_executed_without_other_integration_targets(
        self,
    ) -> None:
        plan = plan_for("crates/wenlan-cli/tests/distribution.rs")

        self.assertEqual(
            command_groups_for(
                "cli-server-integration", plan, cargo_metadata()
            ),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan",
                    "--test",
                    "distribution",
                ]
            ],
        )

    def test_full_core_command_excludes_only_explicit_manual_targets(self) -> None:
        plan = plan_for("Cargo.lock")

        self.assertEqual(
            command_groups_for("core-integration", plan, cargo_metadata()),
            [
                [
                    "cargo",
                    "nextest",
                    "run",
                    "-p",
                    "wenlan-core",
                    "--features",
                    "eval-harness",
                    "--test",
                    "folder_ingest_e2e",
                    "--test",
                    "read_scope",
                ]
            ],
        )

    def test_new_core_target_is_automatically_owned_by_full_plan(self) -> None:
        metadata = cargo_metadata()
        core = next(
            package
            for package in metadata["packages"]
            if package["name"] == "wenlan-core"
        )
        core["targets"].append(
            {
                "name": "new_required_target",
                "kind": ["test"],
                "src_path": (
                    f"{WORKSPACE_ROOT}/crates/wenlan-core/tests/"
                    "new_required_target.rs"
                ),
            }
        )
        plan = build_plan(
            ["Cargo.lock"],
            metadata,
            event_name="pull_request",
            existing_paths={"Cargo.lock"},
        )

        commands = command_groups_for("core-integration", plan, metadata)

        self.assertIn("new_required_target", commands[0])

    def test_skipped_suite_executes_no_command(self) -> None:
        plan = plan_for("crates/wenlan-core/tests/folder_ingest_e2e.rs")

        self.assertEqual(
            command_groups_for(
                "cli-server-integration", plan, cargo_metadata()
            ),
            [],
        )


class NativePlatformContractTests(unittest.TestCase):
    def test_lifecycle_cannot_restore_destructive_supervisor_fallback(self) -> None:
        root = Path(__file__).resolve().parents[1]
        source = (root / "crates/wenlan-cli/src/commands/service.rs").read_text(encoding="utf-8")
        # Runtime-state tests exercise the ownership policy; this protects its
        # caller boundary against adding a separate force-stop escape hatch.
        self.assertNotIn("ServiceStopCtx", source)
        self.assertNotIn('"/end"', source)
        self.assertNotIn('"bootout"', source)
        self.assertNotIn('"unload"', source)
        self.assertNotIn('"kickstart", "-k"', source)
        self.assertNotIn(".stop(", source)
        start = source.split("pub fn start_registered(", 1)[1].split("pub fn is_installed", 1)[0]
        self.assertLess(start.index("verify_registered_stopped()?"), start.index("run_schtasks("))
        stop = source.split("async fn stop()", 1)[1].split("pub async fn restart()", 1)[0]
        # The stays-off marker is written before the daemon is asked to shut
        # down, so it cannot follow verify_registered_stopped(), which refuses
        # while the job still runs. The icon's Quit item runs `wenlan stop` in
        # the daemon's own systemd group on Linux, and systemd may end that
        # group the moment the daemon exits. What the order still guards:
        # ownership is proven before any change, the stop is proven stopped,
        # and a stop that is refused or not proven gives the marker back.
        self.assertLess(stop.index("verify_registered_root()?"), stop.index("write_autostart_off_marker()?"))
        self.assertLess(stop.index("write_autostart_off_marker()?"), stop.index("verify_registered_stopped()?"))
        self.assertIn("remove_autostart_off_marker()", stop)

    def test_native_behavior_lane_is_required_on_all_supported_host_families(self) -> None:
        root = Path(__file__).resolve().parents[1]
        workflow = (root / ".github/workflows/ci.yml").read_text(encoding="utf-8")
        job = workflow.split("  native-platform-contracts:\n", 1)[1].split("  conclusion:\n", 1)[0]
        self.assertIn("os: ${{ fromJSON(needs.detect-changes.outputs.native-contracts-os) }}", job)
        # The host list is built in detect-changes: Linux always, native hosts
        # whenever their lane is allowed (scripts/ci_native_lane.py).
        native_os = workflow.split("      - id: native-os\n", 1)[1].split("      - id: matrix\n", 1)[0]
        self.assertIn("contracts='[\"ubuntu-24.04\"]'", native_os)
        for host in ("macos-15", "windows-2022"):
            self.assertIn(host, native_os)
        self.assertIn("cargo test --manifest-path scripts/platform-contracts/Cargo.toml --locked", job)
        conclusion = workflow.split("  conclusion:\n", 1)[1]
        self.assertIn("app-e2e, native-platform-contracts]", conclusion)
        self.assertIn("expect_job native-platform-contracts", conclusion)
        self.assertIn("scripts/resolve-backend-dir.test.ps1", job)
        self.assertIn("scripts/setup-vulkan-sdk-windows.test.ps1", job)


if __name__ == "__main__":
    unittest.main(verbosity=2)
