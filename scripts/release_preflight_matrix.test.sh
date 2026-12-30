#!/usr/bin/env bash
set -euo pipefail

targets() {
  python3 scripts/release_targets.py preflight-matrix "$@" |
    python3 -c 'import json, sys; print(",".join(item["target"] for item in json.load(sys.stdin)["include"]))'
}

assert_targets() {
  label="$1"
  expected="$2"
  shift 2
  actual="$(targets "$@")"
  if [[ "$actual" != "$expected" ]]; then
    echo "$label: expected $expected, got $actual" >&2
    exit 1
  fi
}

non_windows="aarch64-apple-darwin,aarch64-unknown-linux-gnu,x86_64-unknown-linux-gnu"
all_targets="$non_windows,x86_64-pc-windows-msvc"
# PR pushes, the merge queue and main leave darwin to the nightly run and the Release PR.
linux_only="aarch64-unknown-linux-gnu,x86_64-unknown-linux-gnu"

assert_targets ordinary-pr "$linux_only" \
  --event-name pull_request \
  --ref refs/pull/431/merge \
  --head-ref codex/promote-release-artifacts
assert_targets release-sensitive-main "x86_64-pc-windows-msvc" \
  --event-name push \
  --ref refs/heads/main
assert_targets push-to-release "x86_64-pc-windows-msvc" \
  --event-name push \
  --ref refs/heads/release
if targets --event-name push --ref refs/heads/topic 2>/dev/null; then
  echo "a push outside the release lines got a matrix" >&2
  exit 1
fi
assert_targets release-please "$all_targets" \
  --event-name pull_request \
  --ref refs/pull/430/merge \
  --head-ref release-please--branches--main
assert_targets merge-queue "$linux_only" \
  --event-name merge_group \
  --ref refs/heads/gh-readonly-queue/main/pr-847-a8108f257f70016a74ede72a829bb6e9dcc5035f \
  --head-ref ""
assert_targets merge-queue-of-release "$linux_only" \
  --event-name merge_group \
  --ref refs/heads/gh-readonly-queue/release/pr-847-a8108f257f70016a74ede72a829bb6e9dcc5035f \
  --head-ref ""
# The flag changes nothing in the queue: darwin is never there.
assert_targets merge-queue-no-macos "$linux_only" \
  --event-name merge_group \
  --ref refs/heads/gh-readonly-queue/main/pr-847-a8108f257f70016a74ede72a829bb6e9dcc5035f \
  --head-ref "" \
  --macos-allowed false
# Ordinary PRs pass false and keep their matrix.
assert_targets ordinary-pr-flag "$linux_only" \
  --event-name pull_request \
  --ref refs/pull/431/merge \
  --head-ref codex/promote-release-artifacts \
  --macos-allowed false
assert_targets workflow-dispatch "$all_targets" \
  --event-name workflow_dispatch \
  --ref refs/heads/main
assert_targets workflow-dispatch-no-macos "$linux_only,x86_64-pc-windows-msvc" \
  --event-name workflow_dispatch \
  --ref refs/heads/main \
  --macos-allowed false
if targets --event-name pull_request --ref refs/pull/430/merge \
  --head-ref release-please--branches--main --macos-allowed false 2>/dev/null; then
  echo "a Release PR dropped the darwin build" >&2
  exit 1
fi

echo "release preflight event matrices: PASS"
