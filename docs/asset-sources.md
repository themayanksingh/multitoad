# Where the pictures, sounds and data come from

- **App icon and menu bar icons** (`src-tauri/icons`, `src-tauri/resources/tray_*.png`): drawn for Multitoad. The source is the SVG in
  `src-tauri/icons/drawn`, turned into pictures by `scripts/draw-icons.swift`.
- **Icons in the windows** (`src-tauri/src/ui/theme.rs`): written by hand for Multitoad. Some shapes follow common outline icons such as
  Lucide's, so Lucide's ISC notice is included.
- **Start and stop sounds** (`src-tauri/resources/*.wav`): made by `scripts/draw-sounds.py` from sine waves. Nothing is sampled.
- **Fonts:** Inter and IBM Plex Mono, SIL Open Font License 1.1. They come with Rune.
- **Voice detector** (`src-tauri/resources/models/silero-vad-v6.2-F32.gguf`): Silero VAD, MIT.
- **TinyASR data** (`src-tauri/tinyasr`): Apache-2.0, from the revision in `src-tauri/vendor/tinyasr/REVISION`.
- **Menu bar translations** (`src-tauri/locales`): from the Handy project and its contributors, MIT.
- **Test sounds** (`src-tauri/tests/fixtures`): plain 440 Hz tones.
- **Pictures in the documents** (`docs/media`): drawn by the app itself with made-up data.
