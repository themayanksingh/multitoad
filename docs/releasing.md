# Release a version

Version 0.1.0 is a beta without a Developer ID, so people must choose Open Anyway once. The steps below are for a signed version.

You need an Apple Developer account with a **Developer ID Application** certificate in your Keychain, and a notary profile:

```bash
xcrun notarytool store-credentials multitoad
```

1. Set the version in `src-tauri/Cargo.toml`, and write what changed in `CHANGELOG.md`.
2. Check:

   ```bash
   (cd src-tauri && cargo test --lib --locked && cargo deny check)
   python3 scripts/licences.py --check
   ```

3. Build, sign, notarise and staple:

   ```bash
   SIGN_AS="Developer ID Application: NAME (TEAM)" NOTARY=multitoad scripts/release-mac.sh
   ```

4. Copy the `.dmg` to another Mac, or another user account. Open it from Finder and try the three shortcuts.
5. Make a GitHub release named `v` and the version. Add the `.dmg`, its `.sha256` file and the `.spdx.json` file (the list of parts), and paste the changelog.
6. Download it from the release page and compare the SHA-256.

Without `SIGN_AS` the script makes the same files for a test on your own Mac. macOS blocks that build on other Macs until the person chooses Open Anyway.

Moving from a build you made yourself to a signed one changes the app's signature. macOS then asks for its permissions again, once.
