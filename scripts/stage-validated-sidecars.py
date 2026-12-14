#!/usr/bin/env python3
"""Put the tested release binaries where the desktop bundle takes its sidecars.

The release workflow downloads the receipt-validated archives with
`release-promotion.py download-assets`, which checks every archive's size and
SHA-256 against the closed receipt. This script takes the target's full
archive (the one carrying all four executables), extracts it with the same
hostile-input checks the receipt validation uses, and writes the four
executables into the Cargo output directory that `scripts/prepare-sidecars.sh`
reads with WENLAN_SIDECARS_PREBUILT=1. The app then ships the same bytes the
CLI archives ship, instead of compiling them a second time.
"""

from __future__ import annotations

import argparse
import hashlib
import shutil
import sys
import tempfile
from pathlib import Path

from release_archive import ArchiveError, safe_extract_archive
from release_targets import TargetError, release_assets, require_target

SIDECARS = ("wenlan", "wenlan-server", "wenlan-mcp", "wenlan-tray")


def sidecar_names(target: str) -> list[str]:
    suffix = ".exe" if "windows" in target else ""
    return [f"{name}{suffix}" for name in SIDECARS]


def full_archive(target: str) -> dict:
    """The one archive of this target that carries every sidecar."""

    wanted = set(sidecar_names(target))
    matches = [
        asset
        for asset in release_assets(target=target)
        if wanted.issubset(asset["members"])
    ]
    if len(matches) != 1:
        raise TargetError(
            f"{target} needs exactly one release archive with all four "
            f"executables, found {len(matches)}"
        )
    return matches[0]


def stage(target: str, assets_dir: Path, dest: Path) -> list[Path]:
    require_target(target)
    asset = full_archive(target)
    archive = assets_dir / asset["name"]
    if archive.is_symlink() or not archive.is_file():
        raise ArchiveError(f"validated archive is missing: {archive}")
    names = sidecar_names(target)
    dest.mkdir(parents=True, exist_ok=True)
    # A fresh release checkout has no build output. Anything already here came
    # from somewhere else and must not be mixed with the tested bytes.
    present = [name for name in names if (dest / name).exists() or (dest / name).is_symlink()]
    if present:
        raise ArchiveError(f"{dest} already holds {', '.join(present)}; refusing to mix builds")
    with tempfile.TemporaryDirectory(prefix="wenlan-validated-sidecars-") as scratch:
        extracted = Path(scratch) / "extracted"
        safe_extract_archive(archive, extracted, asset["archive"], list(asset["members"]))
        staged: list[Path] = []
        for name in names:
            output = dest / name
            with (extracted / name).open("rb") as source, output.open("xb") as target_file:
                shutil.copyfileobj(source, target_file)
            output.chmod(0o755)
            staged.append(output)
    return staged


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True)
    parser.add_argument("--assets-dir", required=True, type=Path)
    parser.add_argument("--dest", required=True, type=Path)
    args = parser.parse_args(argv)
    try:
        staged = stage(args.target, args.assets_dir, args.dest)
    except (ArchiveError, TargetError, OSError) as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 1
    for path in staged:
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        print(f"staged {path} sha256={digest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
