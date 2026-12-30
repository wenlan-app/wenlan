#!/usr/bin/env python3
"""Fail closed when deciding whether PR CI may omit duplicate platform tests.

The Release PR may omit the base tree's duplicate debug/test lanes only when
the exact base main commit already has a successful push CI run. When that run
is still pending or failed, the candidate is classified untrusted at once, so
it runs the complete matrix on its own tree instead of waiting on main.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import sys
from pathlib import Path


VALIDATOR_PATH = Path(__file__).with_name("validate-release-candidate.py")
SPEC = importlib.util.spec_from_file_location("release_candidate_validator", VALIDATOR_PATH)
assert SPEC and SPEC.loader
VALIDATOR = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(VALIDATOR)


def _load_promotion():
    path = Path(__file__).with_name("release-promotion.py")
    spec = importlib.util.spec_from_file_location("release_promotion", path)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    # dataclasses resolve their module through sys.modules while loading, and
    # release-promotion.py imports its sibling helpers by plain name.
    sys.modules.setdefault(spec.name, module)
    scripts = str(path.parent)
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    spec.loader.exec_module(module)
    return module


def base_main_ci_succeeded(
    api: object, repository: str, base_sha: str, line: str
) -> None:
    """Raise unless the exact base commit's push CI already succeeded on its line.

    No waiting: a pending or failed main run means the candidate runs the full
    matrix itself rather than holding the Release PR for main.
    """
    _load_promotion().verify_main_ci(
        api, repository, base_sha, line=line, wait_seconds=0
    )


def classify(
    *,
    event_name: str,
    event: object,
    api: object,
    repository: str,
    main_ci=None,
) -> tuple[bool, str]:
    if event_name != "pull_request":
        return False, "event is not pull_request"
    if not isinstance(event, dict):
        return False, "event payload is not an object"
    try:
        version, head_sha = VALIDATOR.validate_trusted_release_candidate(
            event, api, repository
        )
    except Exception as error:
        return False, f"{type(error).__name__}: {error}"
    if main_ci is not None:
        base = event["pull_request"]["base"]
        base_sha = base["sha"]
        try:
            main_ci(api, repository, base_sha, base["ref"])
        except Exception as error:
            return False, (
                f"base main CI at {base_sha} has not succeeded "
                f"({type(error).__name__}: {error}); running the complete matrix here"
            )
    return True, f"trusted release candidate {version} at {head_sha}"


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", required=True, type=Path)
    parser.add_argument("--event-name", required=True)
    parser.add_argument("--repository", required=True)
    parser.add_argument("--github-output", required=True, type=Path)
    parser.add_argument(
        "--api-url", default=os.environ.get("GITHUB_API_URL", "https://api.github.com")
    )
    args = parser.parse_args(argv)

    try:
        event = json.loads(args.event.read_text(encoding="utf-8"))
        api = VALIDATOR.GitHubApi(os.environ.get("GITHUB_TOKEN", ""), args.api_url)
        trusted, reason = classify(
            event_name=args.event_name,
            event=event,
            api=api,
            repository=args.repository,
            main_ci=base_main_ci_succeeded,
        )
    except Exception as error:
        trusted = False
        reason = f"{type(error).__name__}: {error}"
    with args.github_output.open("a", encoding="utf-8") as output:
        output.write(f"trusted-release-candidate={'true' if trusted else 'false'}\n")
    print(f"trusted-release-candidate={str(trusted).lower()}: {reason}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
