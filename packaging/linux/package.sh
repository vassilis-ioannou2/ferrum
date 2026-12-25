#!/bin/sh
# Builds Ferrum and packs it for Linux. The results appear in dist/:
#
#   ferrum-VERSION-linux-ARCH.tar.gz   for every distribution
#   ferrum_VERSION_ARCH.deb            for Debian, Ubuntu and their relatives
#
# The program runs on systems whose C library is at least as new as the one of
# the system it was built on.
set -eu
umask 022
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
arch=$(uname -m)
target=${CARGO_TARGET_DIR:-target}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Panic messages name source files. Nobody needs to know whose computer they were on.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=ferrum --remap-path-prefix=$HOME="

cargo build --locked --profile dist -p ferrum -p ferrum-engine

name=ferrum-$version-linux-$arch
tree=$work/$name
mkdir -p dist "$tree/bin" "$tree/share/applications" "$tree/share/doc/ferrum" \
    "$tree/share/icons/hicolor/256x256/apps" "$tree/share/icons/hicolor/scalable/apps"
install -m 755 "$target/dist/ferrum" "$target/dist/ferrum-uci" "$tree/bin/"
install -m 644 packaging/linux/ferrum.desktop "$tree/share/applications/"
install -m 644 crates/app/assets/icon.png "$tree/share/icons/hicolor/256x256/apps/ferrum.png"
install -m 644 crates/app/assets/icon.svg "$tree/share/icons/hicolor/scalable/apps/ferrum.svg"
install -m 644 docs/GUIDE.md "$tree/share/doc/ferrum/"
cargo run --locked --quiet -p ferrum-tools -- \
    notices --out "$tree/share/doc/ferrum/THIRD-PARTY-LICENSES.txt"

install -m 755 packaging/linux/install.sh "$tree/install.sh"
tar -C "$work" --owner=0 --group=0 --sort=name -czf "dist/$name.tar.gz" "$name"
echo "dist/$name.tar.gz"

if command -v dpkg-deb > /dev/null; then
    deb_arch=$(dpkg --print-architecture)
    root=$work/deb
    mkdir -p "$root/DEBIAN" "$root/usr"
    cp -r "$tree/bin" "$tree/share" "$root/usr/"
    # Debian expects licences in a file called copyright.
    mv "$root/usr/share/doc/ferrum/THIRD-PARTY-LICENSES.txt" "$root/usr/share/doc/ferrum/copyright"
    libc=$(objdump -T "$target/dist/ferrum" "$target/dist/ferrum-uci" | grep -v ' w ' |
        grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)
    cat > "$root/DEBIAN/control" <<CONTROL
Package: ferrum
Version: $version
Architecture: $deb_arch
Section: games
Priority: optional
Maintainer: ${MAINTAINER:-Ferrum <ferrum@localhost>}
Installed-Size: $(du -sk "$root/usr" | cut -f 1)
Depends: libc6 (>= $libc), libgcc-s1, libegl1, libgl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0
Recommends: libasound2t64 | libasound2
Suggests: zenity
Description: desktop chess analysis with a built-in engine
 Ferrum analyses chess positions and games. It shows the best move, other
 candidates and the evaluation while pieces are moved, lets any position be
 set up by hand and can play games itself. The engine was written for this
 application and also works in other chess programs through the UCI protocol.
CONTROL
    dpkg-deb --root-owner-group --build "$root" "dist/ferrum_${version}_$deb_arch.deb" > /dev/null
    echo "dist/ferrum_${version}_$deb_arch.deb"
fi
