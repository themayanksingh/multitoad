#!/bin/bash
# Builds the .dmg people download, into src-tauri/target/release/bundle.
#
#   scripts/release-mac.sh              signed for this Mac only, to try the whole path. Don't publish it.
#   SIGN_AS="Developer ID Application: …" NOTARY=<profile> scripts/release-mac.sh
#
# NOTARY is a profile made once with `xcrun notarytool store-credentials`, which keeps the password in the Keychain.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' src-tauri/Cargo.toml | head -1)
out=src-tauri/target/release/bundle
app="$out/Multitoad.app"
dmg="$out/Multitoad-$version-macOS-arm64.dmg"

if [ -n "${SIGN_AS:-}" ]; then
  : "${NOTARY:?Set NOTARY to the notarytool profile}"
  [ -z "$(git status --porcelain)" ] || { echo "Commit or set aside your changes first." >&2; exit 1; }
fi
python3 scripts/licences.py --check
scripts/package-mac.sh

if [ -n "${SIGN_AS:-}" ]; then
  codesign --force --sign "$SIGN_AS" --options runtime --timestamp --entitlements src-tauri/Entitlements.plist "$app"
fi
codesign --verify --deep --strict "$app"
[ "$(lipo -archs "$app/Contents/MacOS/multitoad")" = arm64 ]

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg" "$dmg.sha256"
hdiutil create -quiet -volname "Multitoad $version" -srcfolder "$stage" -fs HFS+ -format UDZO "$dmg"

if [ -n "${SIGN_AS:-}" ]; then
  codesign --force --sign "$SIGN_AS" --timestamp "$dmg"
  xcrun notarytool submit "$dmg" --keychain-profile "$NOTARY" --wait
  xcrun stapler staple "$dmg"
  xcrun stapler validate "$dmg"
  spctl --assess --type open --context context:primary-signature --verbose "$dmg"
fi

(cd "$out" && shasum -a 256 "$(basename "$dmg")" | tee "$(basename "$dmg").sha256")
if command -v syft >/dev/null; then
  SYFT_CHECK_FOR_APP_UPDATE=false syft scan file:src-tauri/Cargo.lock --quiet --output "spdx-json=$out/Multitoad-$version.spdx.json"
else
  echo "syft is not installed, so there is no list of parts (SBOM)." >&2
fi
if [ -z "${SIGN_AS:-}" ]; then
  echo "Not for publishing: this build has no Developer ID signature and is not notarised." >&2
fi
echo "$PWD/$dmg"
