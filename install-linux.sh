#!/bin/sh
# Installs Inkline for this user, or for everyone with PREFIX=/usr/local. Remove it with --uninstall.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bin=$prefix/bin/inkline
menu=$prefix/share/applications/inkline.desktop
icon=$prefix/share/icons/hicolor/scalable/apps/inkline.svg

if [ "${1:-}" = --uninstall ]; then
  rm -f "$bin" "$menu" "$icon"
  echo "Inkline is removed. Your settings and themes are still in ~/.local/share/inkline."
  exit 0
fi

# A downloaded copy has the program beside this script; a copy of the source builds it first.
program=$here/inkline
if [ ! -f "$program" ]; then
  (cd "$here" && cargo build --release)
  program=${CARGO_TARGET_DIR:-$here/target}/release/inkline
fi
install -Dm755 "$program" "$bin"
install -Dm644 "$here/assets/icon.svg" "$icon"
mkdir -p "$(dirname "$menu")"
sed "s|^Exec=inkline|Exec=\"$bin\"|" "$here/assets/linux/inkline.desktop" > "$menu"
echo "Inkline is installed. Find it in your menu, or run $bin"
