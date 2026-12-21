#!/bin/sh
# Installs Inkline for this user, or for everyone with PREFIX=/usr/local. Remove it with --uninstall.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
bin=$prefix/bin/inkline
menu=$prefix/share/applications/inkline.desktop
icons=$prefix/share/icons/hicolor
icon=$icons/scalable/apps/inkline.svg
png=$icons/256x256/apps/inkline.png

# Taskbars look icons up through the icon folder's index and the menu's database; both must learn about changes.
refresh() {
  if [ -f "$icons/icon-theme.cache" ] && command -v gtk-update-icon-cache >/dev/null; then gtk-update-icon-cache -qtf "$icons" || true; fi
  if command -v update-desktop-database >/dev/null; then update-desktop-database -q "$(dirname "$menu")" || true; fi
  if command -v kbuildsycoca6 >/dev/null; then kbuildsycoca6 >/dev/null 2>&1 || true; fi
}

if [ "${1:-}" = --uninstall ]; then
  rm -f "$bin" "$menu" "$icon" "$png"
  refresh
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
install -Dm644 "$here/assets/icon.png" "$png"
mkdir -p "$(dirname "$menu")"
sed "s|^Exec=inkline|Exec=\"$bin\"|" "$here/assets/linux/inkline.desktop" > "$menu"
refresh
echo "Inkline is installed. Find it in your menu, or run $bin"
