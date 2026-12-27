#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Tests scripts/upload-release-asset.sh against a fake gh; nothing leaves this machine.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/upload-asset.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/bin"
# The fake keeps the release in $tmp/on: one file per asset, `<name>.state` beside it.
# Each line of $tmp/plan says what the next upload does: ok, hang or fail.
cat >"$tmp/bin/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo "$*" >>"$FAKE/calls"
case "$1 $2" in
  "api --method")
    if [[ $3 == DELETE ]]; then rm "$FAKE/on/${4##*/}" "$FAKE/on/${4##*/}.state"; else cat "$FAKE/tag"; fi ;;
  "release view")
    for f in "$FAKE"/on/*.state; do
      [[ -e $f ]] || continue
      n="$(basename "$f" .state)"; printf '%s\t%s\thttps://api.github.com/assets/%s\n' "$n" "$(cat "$f")" "$n"
    done ;;
  "release download") cp "$FAKE/on/$7" "$9/" ;;
  "release upload")
    n="$(basename "$4")"
    [[ ! -e $FAKE/on/$n.state ]] || { echo "already_exists" >&2; exit 1; }
    act="$(head -1 "$FAKE/plan")"; sed -i.bak 1d "$FAKE/plan"
    : >"$FAKE/on/$n"; echo starter >"$FAKE/on/$n.state"
    case "$act" in
      hang) exec sleep 30 ;;
      fail) exit 1 ;;
    esac
    cp "$4" "$FAKE/on/$n"; echo uploaded >"$FAKE/on/$n.state" ;;
  *) echo "unexpected gh call: $*" >&2; exit 9 ;;
esac
EOF
chmod +x "$tmp/bin/gh"
fails=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi; }
fresh() { rm -rf "$tmp/on" "$tmp/calls"; mkdir "$tmp/on"; echo abc >"$tmp/tag"; printf '%s\n' "$@" >"$tmp/plan"; }
run() {
  FAKE="$tmp" PATH="$tmp/bin:$PATH" GITHUB_REPOSITORY=o/r RELEASE_TAG=v1.0.0 RELEASE_SHA=abc \
    UPLOAD_LIMIT_SECONDS=1 bash "$here/upload-release-asset.sh" "$@" >"$tmp/out" 2>&1
}
echo one >"$tmp/a.dmg"; echo two >"$tmp/a.dmg.sig"

fresh ok ok
check "each file is uploaded" 'run "$tmp/a.dmg" "$tmp/a.dmg.sig" && cmp "$tmp/a.dmg" "$tmp/on/a.dmg" && cmp "$tmp/a.dmg.sig" "$tmp/on/a.dmg.sig"'
fresh hang ok
check "a hung upload is cut, its leftover removed, and tried again" \
  'run "$tmp/a.dmg" && cmp "$tmp/a.dmg" "$tmp/on/a.dmg" && [ "$(grep -c DELETE "$tmp/calls")" = 1 ]'
fresh fail fail fail
check "three failed tries fail" '! run "$tmp/a.dmg" && grep -q "could not upload a.dmg" "$tmp/out"'
fresh ok; echo one >"$tmp/on/a.dmg"; echo uploaded >"$tmp/on/a.dmg.state"
check "the same bytes already there are fine" 'run "$tmp/a.dmg" && ! grep -q "release upload" "$tmp/calls"'
fresh ok; echo other >"$tmp/on/a.dmg"; echo uploaded >"$tmp/on/a.dmg.state"
check "other bytes already there are never replaced" \
  '! run "$tmp/a.dmg" && grep -q "refusing to clobber" "$tmp/out" && [ "$(cat "$tmp/on/a.dmg")" = other ] && ! grep -q DELETE "$tmp/calls"'
fresh ok; echo moved >"$tmp/tag"
check "a moved tag stops the upload" '! run "$tmp/a.dmg" && ! grep -q "release upload" "$tmp/calls"'

((fails == 0)) || exit 1
echo "all passed"
