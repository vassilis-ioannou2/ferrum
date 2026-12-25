#!/bin/sh
# Builds the Windows packages on Linux. The results are the same as those of
# package.ps1. Needed once, on Debian and Ubuntu:
#
#   sudo apt install gcc-mingw-w64-x86-64 nsis zip
#   rustup target add x86_64-pc-windows-gnu
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
triple=x86_64-pc-windows-gnu
target=${CARGO_TARGET_DIR:-target}
name=ferrum-$version-windows-x86_64
out=$PWD/dist
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# Panic messages name source files. Nobody needs to know whose computer they were on.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=ferrum --remap-path-prefix=$HOME="

cargo build --locked --profile dist --target $triple -p ferrum -p ferrum-engine

mkdir -p "$out" "$work/$name"
cp "$target/$triple/dist/ferrum.exe" "$target/$triple/dist/ferrum-uci.exe" "$work/$name/"
cp docs/GUIDE.md "$work/$name/"
# The compiler puts parts of its own library into the programs, and their notice belongs to them.
mingw=$(dirname "$(x86_64-w64-mingw32-gcc -print-file-name=libmingw32.a)")
cargo run --locked --quiet -p ferrum-tools -- notices --out "$work/$name/THIRD-PARTY-LICENSES.txt" \
    --also "MinGW-w64 runtime=$mingw/../../share/doc/mingw-w64-common/copyright"

rm -f "$out/$name.zip"
(cd "$work" && zip -qr9 "$out/$name.zip" "$name")
echo "dist/$name.zip"

if command -v makensis > /dev/null; then
    makensis -V2 "-XTarget amd64-unicode" "-DVERSION=$version" "-DSOURCE=$work/$name" "-DOUT=$out/$name-setup.exe" \
        packaging/windows/installer.nsi
    echo "dist/$name-setup.exe"
else
    echo "makensis was not found, so there is no installer."
fi
