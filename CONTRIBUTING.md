# Contributing

Thank you for helping. Bug reports with exact steps are the most useful.

For anything bigger than a small fix, open an issue first. Multitoad does three jobs, and stays small on purpose.

## Work on it

You need a Mac with Apple silicon, Rust, CMake and Xcode's command line tools.

```bash
cd src-tauri
export CMAKE_POLICY_VERSION_MINIMUM=3.5
cargo test --lib --locked
```

Some tests are ignored because they need a screen, a microphone or a model.

- **Look at a screen** without your own data: `MULTITOAD_PREVIEW=window target/debug/multitoad --snap out.png --scene general`.
  The scenes are listed in `src/ui/preview.rs`.
- **Run it with separate settings:** `MULTITOAD_DATA_DIR=/tmp/multitoad target/debug/multitoad`.
- **Build the app:** `scripts/package-mac.sh`.

## Before you open a pull request

- `cargo test --lib --locked` passes, and new logic has a small test beside it.
- A changed screen works in light and dark, with the keyboard alone, and with a long name in it. Add a picture.
- After a change of dependencies, run `python3 scripts/licences.py` and `cargo deny check`.
- Never add a real key, recording or screenshot. Use made-up data.
- Text, keys and recordings never go in the log.

Where things are is described in [docs/architecture.md](docs/architecture.md). By contributing you agree that your work is released under the
[MIT licence](LICENSE).
