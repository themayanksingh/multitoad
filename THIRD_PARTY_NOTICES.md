# Third-party notices

Multitoad is MIT licensed, but not everything in it is. Each part below keeps its own licence and notice.
Texts are in [`licenses/`](licenses). The app shows all of them in About > Open source licences.

## Source code

- **Handy**, Copyright (c) 2025 CJ Pais, MIT. Multitoad began as an independent fork of [Handy](https://github.com/cjpais/Handy). Recording,
  model management, the speech engine process, shortcuts, pasting and the menu bar contain substantial parts of its source, changed for Multitoad.
  Some internal names, such as `handy_app_lib`, still come from it. Handy's notice is in [LICENSE](LICENSE). Handy and its contributors don't endorse Multitoad.
- **TinyASR integration**, first written by izzzzzi as Handy pull request 2701, MIT.
- **TinyASR** and its language detector and paragraph splitter, [dkaraush/tinyasr](https://github.com/dkaraush/tinyasr), Apache-2.0
  ([text](licenses/Apache-2.0.txt)). Its source is in `src-tauri/vendor/tinyasr`, unchanged from the revision in its `REVISION` file.
- **transcribe.cpp** (MIT), which contains **ggml** (MIT) and **miniz** (MIT).
- **Rune**, Copyright (c) 2026 Anomaly, MIT. It draws the windows. Its SVG part is also BSD-3-Clause, and it carries fonts under the OFL.
- **SQLite**, public domain. **libopus**, BSD-3-Clause.
- **Symphonia**, MPL-2.0 ([text](licenses/MPL-2.0.txt)). It is used unchanged. Its source is at
  [pdeljanov/Symphonia](https://github.com/pdeljanov/Symphonia) and on crates.io, in the versions that `src-tauri/Cargo.lock` names.
- **OpenCC** dictionaries, inside ferrous-opencc, Apache-2.0.
- Every other Rust library, with its version, licence and address: [licenses/rust-libraries.txt](licenses/rust-libraries.txt).

## Models, fonts and icons

- **Silero VAD**, Copyright (c) 2020-present Silero Team, MIT ([text](licenses/Silero-VAD.txt)).
- **Inter**, SIL Open Font License 1.1 ([text](licenses/Inter-OFL-1.1.txt)).
- **IBM Plex Mono**, SIL Open Font License 1.1 ([text](licenses/IBM-Plex-OFL-1.1.txt)).
- **Lucide**, ISC ([text](licenses/Lucide.txt)). Some icon shapes follow it.
- Speech models are downloaded separately, under their own licences: [docs/model-licenses.md](docs/model-licenses.md).
- Other pictures and sounds: [docs/asset-sources.md](docs/asset-sources.md).

Names of other products belong to their owners.
