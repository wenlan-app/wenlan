#!/usr/bin/env python3

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

from ci_native_lane import LaneError, lane_allowed, native_only, native_relevant  # noqa: E402

SCRIPT = ROOT / "scripts" / "ci_native_lane.py"


class NativeLaneTests(unittest.TestCase):
    def test_frontend_and_workflow_paths_never_need_native_runners(self):
        for path in [
            ".github/workflows/ci.yml",
            "app/ui/components/Home.tsx",
            "app/ui/web/main.tsx",
            "app/e2e/page-canvas-drag.spec.ts",
            "tooling/preview/main.tsx",
            "tooling/review/tauri-core.ts",
            "tooling/tsconfig.tools.json",
            "app/public/fonts/x.woff2",
            "vite.config.ts",
            "tsconfig.json",
        ]:
            self.assertFalse(native_relevant(path), path)

    def test_native_paths_stay_relevant(self):
        for path in [
            "app/src/lib.rs",
            "crates/wenlan-core/src/config.rs",
            "Cargo.lock",
            "package.json",
            "pnpm-lock.yaml",
            "scripts/install-macos-app.sh",
            "scripts/ci_test_plan.py",
            "scripts/platform-contracts/check.sh",
            ".github/workflows/release.yml",
            "app/vendor/tauri-plugin-updater/src/lib.rs",
            "srcx/file",
            "tooling/vite.review.config.ts",
        ]:
            self.assertTrue(native_relevant(path), path)

    def test_merge_queue_never_runs_macos(self):
        # 2026-11-18: queue entries were dropped three times in one day because
        # no hosted macOS arm64 runner picked up their jobs within 15 minutes.
        # macOS now runs on the main push after merge and on the Release PR.
        for files in (
            [],
            ["app/src/lib.rs"],
            ["app/vendor/tauri-plugin-updater/src/lib.rs", "Cargo.lock"],
            ["crates/wenlan-core/build.rs", "rust-toolchain.toml"],
            [".github/workflows/release.yml", ".github/workflows/ci.yml"],
        ):
            for platform in ("macos", "darwin-preflight"):
                self.assertFalse(
                    lane_allowed(
                        platform=platform, event_name="merge_group", head_ref="", files=files
                    ),
                    (platform, files),
                )

    def test_only_native_code_needs_a_native_runner(self):
        for path in [
            "app/src/lib.rs",
            "app/tauri.conf.json",
            "crates/wenlan-remote-link/src/remote_relay/shutdown.rs",
            "crates/wenlan-remote-link/src/remote_relay/store.rs",
            "scripts/first-run/windows-zip.ps1",
            "scripts/stage-onnxruntime-windows.ps1",
            "crates/wenlan-core/build.rs",
            "crates/wenlan-core/native/shim.c",
            "crates/wenlan-cli/src/commands/service_windows.rs",
            "crates/wenlan-cli/src/commands/service.rs",
            "crates/wenlan-cli/src/commands/icon.rs",
            "crates/wenlan-tray/src/gui.rs",
            "crates/wenlan-tray/src/main.rs",
        ]:
            self.assertTrue(native_only(path), path)
        for path in [
            "crates/wenlan-core/src/config.rs",
            "crates/wenlan-server/src/routes.rs",
            "crates/wenlan-mcp/src/lib.rs",
            "Cargo.lock",
            "package.json",
            "scripts/ci_test_plan.py",
            "app/ui/App.tsx",
            ".github/workflows/ci.yml",
        ]:
            self.assertFalse(native_only(path), path)

    def test_pull_requests_and_the_queue_run_windows_only_for_native_code(self):
        # 2026-12-02: the Windows service tests had grown from 16 to 38 minutes
        # and set the pace of every PR. Shared Rust, CLI, MCP and web changes
        # are proved on Linux; Windows follows on the main push and the
        # Release PR.
        for event in ("pull_request", "merge_group"):
            for files in (
                [],
                [".github/workflows/ci.yml", "app/ui/App.tsx"],
                ["Cargo.lock", "crates/c/src/shared.rs"],
            ):
                self.assertFalse(
                    lane_allowed(platform="windows", event_name=event, head_ref="x", files=files),
                    (event, files),
                )
            for files in (
                ["crates/c/src/shared.rs", "app/src/lib.rs"],
                ["crates/wenlan-remote-link/src/remote_relay/shutdown.rs"],
                ["scripts/first-run/windows-nsis.ps1"],
            ):
                self.assertTrue(
                    lane_allowed(platform="windows", event_name=event, head_ref="x", files=files),
                    (event, files),
                )

    def test_only_a_manual_run_has_the_macos_tests(self):
        release = "release-please--branches--main"
        for event, head_ref, macos_input, macos, darwin, windows in (
            ("pull_request", "x", True, False, False, True),
            ("merge_group", "", True, False, False, True),
            ("push", "", True, False, False, True),
            ("pull_request", release, True, False, True, True),
            ("workflow_dispatch", "", True, True, True, True),
            ("workflow_dispatch", "", False, False, False, True),
        ):
            for platform, wanted in (("macos", macos), ("darwin-preflight", darwin), ("windows", windows)):
                with self.subTest(event=event, head_ref=head_ref, macos_input=macos_input, platform=platform):
                    self.assertEqual(
                        lane_allowed(
                            platform=platform,
                            event_name=event,
                            head_ref=head_ref,
                            files=["app/a.rs"],
                            macos_input=macos_input,
                        ),
                        wanted,
                    )

    def test_tray_changes_run_windows_pr_lane(self):
        for path in (
            "crates/wenlan-cli/src/commands/icon.rs",
            "crates/wenlan-tray/src/gui.rs",
            "crates/wenlan-tray/src/main.rs",
        ):
            with self.subTest(path=path):
                self.assertTrue(
                    lane_allowed(
                        platform="windows",
                        event_name="pull_request",
                        head_ref="feature",
                        files=[path],
                    )
                )

    def test_backstop_events_keep_windows(self):
        for event in ("push", "workflow_dispatch"):
            self.assertTrue(
                lane_allowed(platform="windows", event_name=event, head_ref="", files=[])
            )

    def test_unknown_inputs_fail_closed(self):
        with self.assertRaises(LaneError):
            lane_allowed(platform="linux", event_name="push", head_ref="", files=[])
        with self.assertRaises(LaneError):
            lane_allowed(platform="macos", event_name="schedule", head_ref="", files=[])

    def test_cli_unions_file_lists_and_writes_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "out"
            result = subprocess.run(
                [
                    sys.executable,
                    str(SCRIPT),
                    "--platform",
                    "windows",
                    "--event-name",
                    "merge_group",
                    "--files-json",
                    '["app/ui/a.tsx"]',
                    "--files-json",
                    "",
                    "--files-json",
                    '["app/src/lib.rs"]',
                    "--github-output",
                    str(output),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(output.read_text(), "allowed=true\n")

    def test_cli_rejects_malformed_file_lists(self):
        result = subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--platform",
                "macos",
                "--event-name",
                "merge_group",
                "--files-json",
                '{"a": 1}',
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)


if __name__ == "__main__":
    unittest.main()
