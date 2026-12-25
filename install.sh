#!/bin/sh
# Installs (or replaces) OpenSchema on macOS and Linux from the latest GitHub release:
#   curl -fsSL https://raw.githubusercontent.com/mattia33011/open-schema/main/install.sh | sh
# No sudo. Projects and settings are not touched. It writes only:
#   macOS  OpenSchema.app in /Applications (or ~/Applications if you can't write there; OPENSCHEMA_DIR to choose)
#   Linux  the AppImage in ~/.local/share/OpenSchema, and its icon and menu entry in ~/.local/share
# Windows has its own script: install.ps1
set -eu

repo=https://github.com/mattia33011/open-schema
latest=$repo/releases/latest/download

fail() { echo "OpenSchema: $*" >&2; exit 1; }

# download <end of the file name>: the package in $tmp/package, checked against the release's checksums.
download() {
  curl -fsSL -o "$tmp/sums" "$latest/SHA256SUMS" || fail "can't read the latest release: $repo/releases/latest"
  line=$(grep -F "$1" "$tmp/sums" | head -n 1)
  [ -n "$line" ] || fail "the latest release has no package for this system: $repo/releases/latest"
  sum=${line%% *}
  name=${line##* }
  echo "Downloading $name"
  curl -fL --progress-bar -o "$tmp/package" "$latest/$name"
  if command -v sha256sum >/dev/null; then got=$(sha256sum "$tmp/package"); else got=$(shasum -a 256 "$tmp/package"); fi
  [ "${got%% *}" = "$sum" ] || fail "the download is damaged: try again."
}

install_macos() {
  dir=${OPENSCHEMA_DIR:-/Applications}
  if [ -z "${OPENSCHEMA_DIR:-}" ] && [ ! -w "$dir" ]; then dir=$HOME/Applications; fi
  mkdir -p "$dir"
  app=$dir/OpenSchema.app
  if pgrep -f "$app/Contents/MacOS/OpenSchema" >/dev/null; then fail "the app is open: quit it and try again."; fi

  download _universal.app.tar.gz
  tar -xzf "$tmp/package" -C "$tmp"
  codesign --verify --deep --strict "$tmp/OpenSchema.app" || fail "the app is damaged: try again."

  if [ -e "$app" ]; then mv "$app" "$tmp/old.app" || fail "can't replace $app"; fi
  if ! mv "$tmp/OpenSchema.app" "$app"; then
    rm -rf "$app"
    if [ -e "$tmp/old.app" ]; then mv "$tmp/old.app" "$app"; fi
    fail "can't write to $dir"
  fi
  echo "Installed: $app"
  echo "Open it from Launchpad, or with: open '$app'"
}

install_linux() {
  [ "$(uname -m)" = x86_64 ] || fail "on Linux there is only a package for x86_64, and this is $(uname -m)."
  data=${XDG_DATA_HOME:-$HOME/.local/share}
  app=$data/OpenSchema/OpenSchema.AppImage
  icon=$data/icons/hicolor/256x256/apps/OpenSchema.png

  download _amd64.AppImage
  chmod +x "$tmp/package"
  mkdir -p "$data/OpenSchema" "$data/applications" "${icon%/*}"
  # Copied next to it first: the old app, even if open, is replaced only by a complete file.
  cp "$tmp/package" "$app.new"
  mv -f "$app.new" "$app"

  (cd "$tmp" && ./package --appimage-extract 'usr/share/icons/*' >/dev/null 2>&1) || true
  png=$tmp/squashfs-root/usr/share/icons/hicolor/256x256@2/apps/OpenSchema.png
  if [ -f "$png" ]; then cp "$png" "$icon"; fi
  cat >"$data/applications/OpenSchema.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=OpenSchema
Comment=Database modeling and schema sync
Exec="$app"
Icon=$icon
StartupWMClass=OpenSchema
Categories=Development;Database;
Terminal=false
EOF
  if command -v update-desktop-database >/dev/null; then update-desktop-database -q "$data/applications" || true; fi

  echo "Installed: $app"
  echo "Open it from the applications menu, or with: '$app'"
  if ! command -v fusermount3 >/dev/null && ! command -v fusermount >/dev/null; then
    echo "It needs FUSE to start: install the package 'fuse3' of your distribution."
  fi
  # The AppImage leaves these to the system, as they belong to the graphics driver. Desktops usually have them.
  libs=$(PATH=$PATH:/sbin:/usr/sbin ldconfig -p 2>/dev/null) || libs=
  for lib in libEGL.so.1 libGLESv2.so.2; do
    case $libs in
      "" | *$lib*) ;;
      *) echo "It needs $lib to start. On Debian and Ubuntu: sudo apt install libegl1 libgles2" ;;
    esac
  done
}

# Called on the last line, so that a script cut off while downloading does nothing.
main() {
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' INT TERM
  case $(uname -s) in
    Darwin) install_macos ;;
    Linux) install_linux ;;
    *) fail "this script is for macOS and Linux. On Windows use install.ps1: $repo#install" ;;
  esac
}

main
