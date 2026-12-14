#!/usr/bin/env python3
"""Tests for staging the tested release binaries as desktop sidecars."""

from __future__ import annotations

import importlib.util
import os
import tempfile
import unittest
from pathlib import Path

from release_archive import ArchiveError
from release_targets import release_assets, release_matrix

PACKAGE_PATH = Path(__file__).with_name("package-release-artifacts.py")
PACKAGE_SPEC = importlib.util.spec_from_file_location("package_release_artifacts", PACKAGE_PATH)
assert PACKAGE_SPEC and PACKAGE_SPEC.loader
PACKAGE = importlib.util.module_from_spec(PACKAGE_SPEC)
PACKAGE_SPEC.loader.exec_module(PACKAGE)

STAGE_PATH = Path(__file__).with_name("stage-validated-sidecars.py")
STAGE_SPEC = importlib.util.spec_from_file_location("stage_validated_sidecars", STAGE_PATH)
assert STAGE_SPEC and STAGE_SPEC.loader
STAGE = importlib.util.module_from_spec(STAGE_SPEC)
STAGE_SPEC.loader.exec_module(STAGE)

APP_TARGETS = ("aarch64-apple-darwin", "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc")


def package(root: Path, target: str) -> Path:
    """Real release archives for target, built the way the candidate builds them."""

    binary_dir = root / "bin"
    binary_dir.mkdir()
    members = {m for asset in release_assets(target=target) for m in asset["members"]}
    for member in members:
        (binary_dir / member).write_bytes(f"tested:{target}:{member}\n".encode())
    assets = root / "assets"
    PACKAGE.package_target(target, binary_dir, assets, 1_700_000_000)
    return assets


class StageValidatedSidecarsTests(unittest.TestCase):
    def test_every_app_target_has_one_full_archive(self) -> None:
        shipped = {entry["target"] for entry in release_matrix()["include"]}
        for target in APP_TARGETS:
            self.assertIn(target, shipped)
            asset = STAGE.full_archive(target)
            self.assertTrue(set(STAGE.sidecar_names(target)) <= set(asset["members"]))

    def test_stages_exactly_the_four_tested_executables(self) -> None:
        for target in APP_TARGETS:
            with self.subTest(target=target), tempfile.TemporaryDirectory() as scratch:
                root = Path(scratch)
                assets = package(root, target)
                dest = root / "target" / target / "release"
                staged = STAGE.stage(target, assets, dest)
                names = STAGE.sidecar_names(target)
                self.assertEqual(sorted(p.name for p in staged), sorted(names))
                self.assertEqual(sorted(p.name for p in dest.iterdir()), sorted(names))
                for name in names:
                    self.assertEqual(
                        (dest / name).read_bytes(), f"tested:{target}:{name}\n".encode()
                    )
                    if os.name == "posix":
                        self.assertEqual((dest / name).stat().st_mode & 0o777, 0o755)

    def test_refuses_to_mix_with_an_existing_build(self) -> None:
        target = "aarch64-apple-darwin"
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            assets = package(root, target)
            dest = root / "release"
            dest.mkdir()
            (dest / "wenlan-tray").write_bytes(b"compiled here\n")
            with self.assertRaisesRegex(ArchiveError, "refusing to mix"):
                STAGE.stage(target, assets, dest)
            self.assertEqual((dest / "wenlan-tray").read_bytes(), b"compiled here\n")
            self.assertFalse((dest / "wenlan-server").exists())

    def test_refuses_a_missing_or_tampered_archive(self) -> None:
        target = "x86_64-unknown-linux-gnu"
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            with self.assertRaisesRegex(ArchiveError, "missing"):
                STAGE.stage(target, root, root / "release")
            assets = package(root, target)
            archive = assets / STAGE.full_archive(target)["name"]
            archive.write_bytes(archive.read_bytes()[:-8])
            with self.assertRaises(ArchiveError):
                STAGE.stage(target, assets, root / "release")
            self.assertFalse((root / "release" / "wenlan").exists())

    def test_cli_stages_and_prints_each_digest(self) -> None:
        target = "x86_64-unknown-linux-gnu"
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            assets = package(root, target)
            code = STAGE.main(
                ["--target", target, "--assets-dir", str(assets), "--dest", str(root / "out")]
            )
            self.assertEqual(code, 0)
            self.assertEqual(len(list((root / "out").iterdir())), 4)

    def test_cli_reports_failure_without_traceback(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            code = STAGE.main(
                ["--target", "aarch64-apple-darwin", "--assets-dir", scratch, "--dest", f"{scratch}/out"]
            )
            self.assertEqual(code, 1)


if __name__ == "__main__":
    unittest.main()
