#!/bin/bash
# Builds Ferrum on a Mac and packs it. The result appears in dist/:
#
#   ferrum-VERSION-macos.dmg   open it and drag Ferrum into the Applications folder
#
# It runs on Macs with Apple's processors and on those with Intel's. Needs Rust from
# https://rustup.rs and Apple's command line tools (xcode-select --install).
set -euo pipefail
cd "$(dirname "$0")/../.."

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
target=${CARGO_TARGET_DIR:-target}
# The oldest macOS it is made for.
export MACOSX_DEPLOYMENT_TARGET=11.0
platforms="aarch64-apple-darwin x86_64-apple-darwin"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
app=$work/Ferrum/Ferrum.app
inside=$app/Contents

# Panic messages name source files. Nobody needs to know whose computer they were on.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$PWD=ferrum --remap-path-prefix=$HOME="

for platform in $platforms; do
    rustup target add "$platform"
    cargo build --locked --profile dist --target "$platform" -p ferrum -p ferrum-engine
done

mkdir -p "$inside/MacOS" "$inside/Resources" dist
# The menu of the application shows the name of the program.
lipo -create -output "$inside/MacOS/Ferrum" "$target"/*-apple-darwin/dist/ferrum
lipo -create -output "$inside/MacOS/ferrum-uci" "$target"/*-apple-darwin/dist/ferrum-uci
sed "s/@VERSION@/$version/; s/@OLDEST@/$MACOSX_DEPLOYMENT_TARGET/" packaging/macos/Info.plist \
    > "$inside/Info.plist"
cp crates/app/assets/icon.icns "$inside/Resources/Ferrum.icns"
cp docs/GUIDE.md "$inside/Resources/"
cargo run --locked --quiet -p ferrum-tools -- \
    notices --out "$inside/Resources/THIRD-PARTY-LICENSES.txt"

# This is no signature by somebody Apple knows, which costs money every year. It only shows
# that nothing has been changed, but without it Ferrum would not even start.
codesign --force --sign - "$inside/MacOS/ferrum-uci"
codesign --force --sign - "$app"

ln -s /Applications "$work/Ferrum/Applications"
# Macs examine every new program, and hdiutil fails for as long as that takes.
tries=1
until hdiutil create -quiet -ov -volname Ferrum -srcfolder "$work/Ferrum" -format ULMO \
    "dist/ferrum-$version-macos.dmg"; do
    [ $((tries++)) -lt 5 ] || exit 1
    sleep 3
done
echo "dist/ferrum-$version-macos.dmg"
