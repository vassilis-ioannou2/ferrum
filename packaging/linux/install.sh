#!/bin/sh
# Installs Ferrum for the current user, or removes it again.
#
#   ./install.sh               install into ~/.local
#   ./install.sh --uninstall   remove it from there
#
# Set PREFIX to use another place, for example PREFIX=/usr/local with sudo.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}

# Every file that belongs to Ferrum, relative to the prefix.
files="bin/ferrum
bin/ferrum-uci
share/applications/ferrum.desktop
share/icons/hicolor/256x256/apps/ferrum.png
share/icons/hicolor/scalable/apps/ferrum.svg
share/doc/ferrum/GUIDE.md
share/doc/ferrum/THIRD-PARTY-LICENSES.txt"

refresh() {
    # These only make the menu entry show up sooner.
    update-desktop-database "$prefix/share/applications" 2>/dev/null || true
    icons=$prefix/share/icons/hicolor
    # Only refresh a cache that exists. A new one would hide icons that other
    # programs add later.
    if [ -f "$icons/icon-theme.cache" ]; then
        gtk-update-icon-cache -q -t "$icons" 2>/dev/null || true
    elif [ -d "$icons" ]; then
        touch "$icons"
    fi
}

case ${1-} in
--uninstall)
    for file in $files; do rm -f "$prefix/$file"; done
    rmdir "$prefix/share/doc/ferrum" 2>/dev/null || true
    refresh
    echo "Ferrum has been removed from $prefix."
    echo "Settings and the last game are still in ~/.config/ferrum and ~/.local/share/ferrum."
    ;;
"")
    for file in $files; do
        mkdir -p "$prefix/$(dirname "$file")"
        # A program that is running cannot be overwritten, only replaced.
        rm -f "$prefix/$file"
        cp "$here/$file" "$prefix/$file"
    done
    chmod 755 "$prefix/bin/ferrum" "$prefix/bin/ferrum-uci"
    # The menu does not necessarily know where ~/.local/bin is.
    sed "s|^Exec=ferrum|Exec=\"$prefix/bin/ferrum\"|" \
        "$here/share/applications/ferrum.desktop" > "$prefix/share/applications/ferrum.desktop"
    refresh
    echo "Ferrum has been installed. Start it from the application menu or with:"
    echo "  $prefix/bin/ferrum"
    ;;
*)
    echo "usage: $0 [--uninstall]" >&2
    exit 2
    ;;
esac
