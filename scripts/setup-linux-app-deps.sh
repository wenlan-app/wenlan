#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Installs what `pnpm tauri build` needs to compile and bundle the Linux desktop
# app on an Ubuntu runner: the WebKitGTK 4.1 webview, the tray library, the
# SVG/icon loader and the tools the AppImage bundler shells out to. xvfb and
# minisign are for scripts/verify-linux-app-bundle.sh (launch smoke, updater
# signature check).
#
# The daemon sidecars need nothing from here: they build on a stock runner, as
# the Linux CLI archives already do.
set -euo pipefail

packages=(
  libwebkit2gtk-4.1-dev
  libayatana-appindicator3-dev
  librsvg2-dev
  libssl-dev
  libxdo-dev
  patchelf
  file
  xdg-utils
  xvfb
  minisign
)

sudo_cmd=()
if [[ "$(id -u)" -ne 0 ]]; then
  sudo_cmd=(sudo)
fi

bash "$(dirname "${BASH_SOURCE[0]}")/ci-apt-prepare.sh"

attempt=1
# A hung mirror once held a release build for 57 min; each try is capped.
until "${sudo_cmd[@]}" timeout -k 30 300 apt-get update -q; do
  if [[ "$attempt" -ge 3 ]]; then
    echo "error: apt-get update failed after $attempt attempts" >&2
    exit 1
  fi
  sleep $((15 * attempt))
  attempt=$((attempt + 1))
done

attempt=1
until "${sudo_cmd[@]}" timeout -k 30 600 env DEBIAN_FRONTEND=noninteractive apt-get install -y -q --no-install-recommends "${packages[@]}"; do
  if [[ "$attempt" -ge 3 ]]; then
    echo "error: installing the Linux desktop build packages failed after $attempt attempts" >&2
    exit 1
  fi
  # A killed install can leave dpkg half-configured; finish it before retrying.
  "${sudo_cmd[@]}" timeout -k 30 300 env DEBIAN_FRONTEND=noninteractive dpkg --configure -a || true
  sleep $((15 * attempt))
  attempt=$((attempt + 1))
done

# Tauri fetches these five files itself, with no retry, after compiling for up to half
# an hour: one HTTP 503 there failed a build on 2026-12-26 in the 0.24.4 release and
# again in PR #2074. It uses the copies in its cache folder when they are there (names
# and addresses: tauri-bundler, bundle/linux/appimage/linuxdeploy.rs). If they can't be
# fetched here either, Tauri still tries for itself. Five minutes at most in all, since
# one caller only compiles and has 30 minutes.
tools="${XDG_CACHE_HOME:-$HOME/.cache}/tauri"
mkdir -p "$tools"
stop_at=$((SECONDS + 180))
while read -r name url; do
  [[ ! -s "$tools/$name" ]] || continue
  if ((SECONDS < stop_at)) && curl --proto '=https' --fail --silent --show-error --location --retry 6 --retry-all-errors \
    --retry-max-time 60 --connect-timeout 10 --max-time 45 --output "$tools/$name.part" "$url"; then
    chmod 755 "$tools/$name.part"
    mv "$tools/$name.part" "$tools/$name"
  else
    rm -f "$tools/$name.part"
    echo "::warning title=AppImage tool not fetched::$name; Tauri will try again while it bundles" >&2
  fi
done <<'TOOLS'
AppRun-x86_64 https://github.com/tauri-apps/binary-releases/releases/download/apprun-old/AppRun-x86_64
linuxdeploy-x86_64.AppImage https://github.com/tauri-apps/binary-releases/releases/download/linuxdeploy/linuxdeploy-x86_64.AppImage
linuxdeploy-plugin-gtk.sh https://raw.githubusercontent.com/tauri-apps/linuxdeploy-plugin-gtk/master/linuxdeploy-plugin-gtk.sh
linuxdeploy-plugin-gstreamer.sh https://raw.githubusercontent.com/tauri-apps/linuxdeploy-plugin-gstreamer/master/linuxdeploy-plugin-gstreamer.sh
linuxdeploy-plugin-appimage.AppImage https://github.com/linuxdeploy/linuxdeploy-plugin-appimage/releases/download/continuous/linuxdeploy-plugin-appimage-x86_64.AppImage
TOOLS

pkg-config --modversion webkit2gtk-4.1 >/dev/null
echo "Linux desktop build dependencies installed (webkit2gtk-4.1 $(pkg-config --modversion webkit2gtk-4.1))"
