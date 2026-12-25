#!/bin/sh
# Installs (or replaces) OpenSchema on macOS from the latest GitHub release:
#   curl -fsSL https://raw.githubusercontent.com/mattia33011/open-schema/main/install.sh | sh
# It writes only OpenSchema.app, in /Applications (or ~/Applications if you can't write there; set
# OPENSCHEMA_DIR to choose). No sudo. Projects and settings are not touched.
set -eu

fail() { echo "OpenSchema: $*" >&2; exit 1; }

# In a function, so that a script cut off while downloading does nothing.
main() {
  repo=https://github.com/mattia33011/open-schema
  [ "$(uname -s)" = Darwin ] || fail "this script is for macOS. Windows and Linux installers: $repo/releases/latest"

  dir=${OPENSCHEMA_DIR:-/Applications}
  if [ -z "${OPENSCHEMA_DIR:-}" ] && [ ! -w "$dir" ]; then dir=$HOME/Applications; fi
  mkdir -p "$dir"
  app=$dir/OpenSchema.app
  if pgrep -f "$app/Contents/MacOS/OpenSchema" >/dev/null; then fail "the app is open: quit it and try again."; fi

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' INT TERM

  url=$(curl -fsSL "$repo/releases/latest/download/latest.json" |
    sed -n 's/.*"url": "\(https:[^"]*_universal\.app\.tar\.gz\)".*/\1/p' | head -n 1)
  case $url in
    "$repo"/releases/download/*) ;;
    *) fail "no macOS package found in the latest release: $repo/releases/latest" ;;
  esac

  echo "Downloading ${url##*/}"
  curl -fL --progress-bar -o "$tmp/app.tar.gz" "$url"
  tar -xzf "$tmp/app.tar.gz" -C "$tmp"
  # Every file of the app must match the seal made when it was built.
  codesign --verify --deep --strict "$tmp/OpenSchema.app" || fail "the download is damaged: try again."

  if [ -e "$app" ]; then mv "$app" "$tmp/old.app" || fail "can't replace $app"; fi
  if ! mv "$tmp/OpenSchema.app" "$app"; then
    rm -rf "$app"
    if [ -e "$tmp/old.app" ]; then mv "$tmp/old.app" "$app"; fi
    fail "can't write to $dir"
  fi
  echo "Installed: $app"
  echo "Open it from Launchpad, or with: open '$app'"
}

main
