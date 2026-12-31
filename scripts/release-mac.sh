#!/bin/bash
# Builds the .dmg people download, into src-tauri/target/release/bundle.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml | head -1)
out=src-tauri/target/release/bundle
app="$out/Multitoad.app"
dmg="$out/Multitoad-$version-macOS-arm64.dmg"

python3 scripts/licences.py --check
scripts/package-mac.sh

codesign --verify --deep --strict "$app"
[ "$(lipo -archs "$app/Contents/MacOS/multitoad")" = arm64 ]

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg" "$dmg.sha256"
hdiutil create -quiet -volname "Multitoad $version" -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg"


(cd "$out" && shasum -a 256 "$(basename "$dmg")" | tee "$(basename "$dmg").sha256")
if command -v syft >/dev/null; then
  SYFT_CHECK_FOR_APP_UPDATE=false syft scan file:src-tauri/Cargo.lock --quiet --output "spdx-json=$out/Multitoad-$version.spdx.json"
else
  echo "syft is not installed, so there is no list of parts (SBOM)." >&2
fi
echo "$PWD/$dmg"
