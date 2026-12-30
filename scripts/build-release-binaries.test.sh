#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

mkdir -p "$tmp/bin"
cat > "$tmp/bin/cargo" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
printf '%s\n' "$*" > "$CARGO_LOG"
target=""
while (($#)); do
  if [[ "$1" == "--target" ]]; then
    target="$2"
    break
  fi
  shift
done
[[ -n "$target" ]]
suffix=""
[[ "$target" == "x86_64-pc-windows-msvc" ]] && suffix=".exe"
mkdir -p "$CARGO_TARGET_DIR/$target/release"
for binary in wenlan wenlan-server wenlan-mcp wenlan-tray; do
  if [[ "${OMIT_MCP:-0}" == "1" && "$binary" == "wenlan-mcp" ]]; then
    continue
  fi
  if [[ "$binary" == "wenlan-tray" ]]; then
    printf '#!/usr/bin/env bash\n[[ "${1:-}" == "--version" ]]\n' > "$CARGO_TARGET_DIR/$target/release/$binary$suffix"
    chmod +x "$CARGO_TARGET_DIR/$target/release/$binary$suffix"
    continue
  fi
  cat > "$CARGO_TARGET_DIR/$target/release/$binary$suffix" <<'BIN'
#!/usr/bin/env bash
[[ "${1:-}" == "--help" ]]
BIN
  chmod +x "$CARGO_TARGET_DIR/$target/release/$binary$suffix"
done
EOF
chmod +x "$tmp/bin/cargo"

# The daemon embeds the web bundle at compile time, so the script builds it
# before cargo. This job has no Node toolchain: record the call instead.
cat > "$tmp/bin/pnpm" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ ! -e "$CARGO_LOG" ]]
printf '%s\n' "$*" > "$PNPM_LOG"
EOF
chmod +x "$tmp/bin/pnpm"

export PATH="$tmp/bin:$PATH"
export CARGO_LOG="$tmp/cargo.log"
export PNPM_LOG="$tmp/pnpm.log"
export CARGO_TARGET_DIR="$tmp/target"

bash "$repo_root/scripts/build-release-binaries.sh" x86_64-unknown-linux-gnu
expected="build --release -p wenlan -p wenlan-server -p wenlan-mcp -p wenlan-tray --features wenlan-tray/linux-gui --target x86_64-unknown-linux-gnu"
[[ "$(cat "$CARGO_LOG")" == "$expected" ]]
[[ "$(cat "$PNPM_LOG")" == "build:web" ]]
rm "$CARGO_LOG" "$PNPM_LOG"

mkdir -p "$tmp/release-tools/scripts"
cp "$repo_root/scripts/build-release-binaries.sh" \
  "$repo_root/scripts/release_targets.py" \
  "$repo_root/scripts/release_lines.py" \
  "$tmp/release-tools/scripts/"
WENLAN_REPO_ROOT="$repo_root" \
  bash "$tmp/release-tools/scripts/build-release-binaries.sh" aarch64-apple-darwin
expected="build --release -p wenlan -p wenlan-server -p wenlan-mcp -p wenlan-tray --features wenlan-tray/linux-gui --target aarch64-apple-darwin"
[[ "$(cat "$CARGO_LOG")" == "$expected" ]]
[[ "$(cat "$PNPM_LOG")" == "build:web" ]]
rm "$CARGO_LOG" "$PNPM_LOG"

rm -rf "$CARGO_TARGET_DIR/x86_64-unknown-linux-gnu"
if OMIT_MCP=1 \
  bash "$repo_root/scripts/build-release-binaries.sh" x86_64-unknown-linux-gnu; then
  echo "release smoke unexpectedly accepted a missing wenlan-mcp binary" >&2
  exit 1
fi

rm -f "$CARGO_LOG" "$PNPM_LOG"
if bash "$repo_root/scripts/build-release-binaries.sh" x86_64-apple-darwin; then
  echo "unsupported release target unexpectedly succeeded" >&2
  exit 1
fi
[[ ! -e "$CARGO_LOG" ]]
[[ ! -e "$PNPM_LOG" ]]
