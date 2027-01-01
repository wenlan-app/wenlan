#!/usr/bin/env bash
set -euo pipefail
unset WENLAN_ALLOW_NO_BUILDER

root=$(git rev-parse --show-toplevel)
tmp=$(mktemp -d "${TMPDIR:-/tmp}/wenlan-commit-msg.XXXXXXXX")
trap 'rm -rf "$tmp"' EXIT
git init -q "$tmp/source"
git -C "$tmp/source" config user.name 'Hook test'
git -C "$tmp/source" config user.email hook@example.test
git -C "$tmp/source" config commit.gpgsign false
printf 'documentation\n' > "$tmp/source/README.md"
git -C "$tmp/source" add README.md
git -C "$tmp/source" -c core.hooksPath=/dev/null commit -qm 'Initial documentation'
git clone -q --no-hardlinks "$tmp/source" "$tmp/clone"
cd "$tmp/clone"
git config user.name 'Hook test'
git config user.email hook@example.test
git config commit.gpgsign false
mkdir hooks
cp "$root/.githooks/commit-msg" hooks/commit-msg
chmod +x hooks/commit-msg
git config core.hooksPath hooks

printf 'code\n' > code.rs
git add code.rs
if git commit -m 'Add code' >"$tmp/refusal" 2>&1; then
  printf 'Missing builder was accepted\n' >&2
  exit 1
fi
grep -Fq 'Add one of these lines:' "$tmp/refusal"
grep -Fq 'Built-by: Terra' "$tmp/refusal"
grep -Fq 'Built-by: Luna' "$tmp/refusal"
grep -Fq 'Sonnet, Opus, Haiku and Fable count as Claude' "$tmp/refusal"
grep -Fq 'WENLAN_ALLOW_NO_BUILDER=1' "$tmp/refusal"
printf '%s\n' 'Scratch clone refused a code commit without a builder.'
git commit -qm 'Add code' -m 'Built-by: Terra'
git log -1 --format=%B | grep -Fxq 'Built-by: Terra'
printf '%s\n' 'Scratch clone accepted a code commit with Built-by: Terra.'

printf 'more code\n' >> code.rs
git add code.rs
check() {
  local expected=$1 message=$2 result=0
  printf '%b\n' "$message" > "$tmp/message"
  hooks/commit-msg "$tmp/message" >"$tmp/output" 2>&1 || result=$?
  if [[ $expected == pass && $result != 0 ]] || [[ $expected == fail && $result == 0 ]]; then
    printf 'Unexpected result for %s (exit %s)\n' "$message" "$result" >&2
    cat "$tmp/output" >&2
    exit 1
  fi
  if [[ $expected == fail ]]; then
    grep -Fq 'Add one of these lines:' "$tmp/output"
  fi
}
check pass 'Change\n\nBuilt-by: Muse'
check pass 'Change\n\nbuilt-by: terra\r'
check pass 'Change\n\nBUILT-BY: Claude, neither was available  \r'
check pass 'Change\n\nBuilt-by: Luna  '
check pass 'Change\n\nBuilt-by: Claude, neither was available'
check pass 'Change\n\nBuilt-by: a person'
check pass 'Change\n\nBuilt-by: automation'
check fail 'Change'
check fail 'Change\n\nBuilt-by: Claude'
check fail 'Change\n\nBuilt-by: Claude, too slow'
check fail 'Change\n\nBuilt-by: Claude, <why neither of them>'
check fail 'Change\n\nBuilt-by: Sonnet'
check fail 'Change\n\nBuilt-by: Opus'
check fail 'Change\n\nBuilt-by: Haiku'
check fail 'Change\n\nBuilt-by: Fable'
check fail 'Change\n\nBUILT-BY: Claude, too slow  \r'
check fail 'Change\n\nBUILT-BY: Claude, reason > three words'
check fail 'Change\n\nbuilt-by: terra\r\nBUILT-BY: Muse '
check fail 'Change\n\nBuilt-by: Terra\nBuilt-by: Muse'
check pass 'Change\n\nBuilt-by: Terra\n\nMore text'
check pass 'Change\n\nBody\n---\nMore body\n\nBuilt-by: Terra'
check pass 'Change\n\nBuilt-by: Terra\n\nCo-Authored-By: Someone <someone@example.test>'
check pass 'Revert "Change"'
check pass 'fixup! Change'
check pass 'squash! Change'
git rev-parse HEAD > .git/MERGE_HEAD
check pass 'Merge branch example'
rm .git/MERGE_HEAD
git rev-parse HEAD > .git/CHERRY_PICK_HEAD
check pass 'Finish cherry-pick'
rm .git/CHERRY_PICK_HEAD
WENLAN_ALLOW_NO_BUILDER=1 check pass 'Change'

git reset -q HEAD -- code.rs
printf 'notes\n' > 'my notes.md'
git add 'my notes.md'
git commit -qm 'Notes only'
mkdir -p docs
printf 'docs\n' > docs/example.rs
printf 'image\n' > picture.png
printf 'lock\n' > Cargo.lock
printf 'notes\n' > notes.txt
printf 'notes\n' > notes.md
mkdir -p nested
printf 'docs\n' > README.MD
printf 'image\n' > photo.JPG
printf 'license\n' > nested/LICENSE
printf 'ignore\n' > nested/.gitignore
git add docs/example.rs picture.png Cargo.lock notes.txt notes.md README.MD photo.JPG nested/LICENSE nested/.gitignore
check pass 'Documentation only'
printf 'code\n' > 'file with spaces.rs'
git add 'file with spaces.rs'
check fail 'Mixed files'
printf '%s\n' 'commit-msg tests passed.'
