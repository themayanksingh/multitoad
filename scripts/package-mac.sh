#!/bin/bash
# Builds Multitoad.app into src-tauri/target/release/bundle.
# The fixed signing rule keeps the macOS permissions when a new version replaces the old one.
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
export CMAKE_POLICY_VERSION_MINIMUM=3.5
# Error messages hold source paths; this keeps the builder's home folder and user name out of them.
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
export CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build" CXXFLAGS="${CXXFLAGS:-} -ffile-prefix-map=$HOME=/build"
cargo build --release --locked "$@"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
app=target/release/bundle/Multitoad.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
sed "s/>VERSION</>$version</" Info.plist > "$app/Contents/Info.plist"
cp target/release/multitoad "$app/Contents/MacOS/"
cp icons/icon.icns "$app/Contents/Resources/"
cp -R resources "$app/Contents/Resources/"
python3 ../scripts/licences.py --html "$app/Contents/Resources/THIRD_PARTY_NOTICES.html"
codesign --force --sign - --options runtime --entitlements Entitlements.plist \
  --requirements '=designated => identifier "app.multitoad.desktop"' "$app"
codesign --verify --strict "$app"
if LC_ALL=C grep -qaF "$HOME/" "$app/Contents/MacOS/multitoad"; then
  echo "The app contains paths from this Mac: $HOME" >&2
  exit 1
fi
echo "$PWD/$app"
