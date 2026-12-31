# Release a version

Multitoad is released on GitHub only.

1. Set the version in `src-tauri/Cargo.toml`, and write what changed in `CHANGELOG.md`.
2. Check:

   ```bash
   (cd src-tauri && cargo test --lib --locked && cargo deny check)
   python3 scripts/licences.py --check
   ```

3. Build the download:

   ```bash
   scripts/release-mac.sh
   ```

4. Open the `.dmg`, install the app and try the three shortcuts.
5. Make a GitHub release named `v` and the version. Add the `.dmg`, its `.sha256` file and the `.spdx.json` file (the list of parts), and paste the changelog.
6. Download it from the release page and compare the SHA-256.
