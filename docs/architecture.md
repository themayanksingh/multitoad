# How Multitoad is built

One Rust program. [Rune](https://github.com/anomalyco/rune) draws every window, and the speech engine runs in a process of its own, so a crash
there doesn't take the app down.

## Where things are (`src-tauri/src`)

- `ui/`: the settings window, the talking bar and the Fix Text window. `theme.rs` holds colours and icons, `preview.rs` the made-up data.
- `shot/`: screenshots. `desk.rs` is the editor's logic without a window. `draw.rs` is the one renderer for the screen and the file, so they can't differ.
- `rewrite.rs`, `selected_text.rs`: Fix Text. `llm_client.rs`: requests to AI providers.
- `secrets.rs`: API keys in the Keychain.
- `managers/`, `engine_supervisor/`, `audio_toolkit/`: recording, history, models and speech to text.
- `catalog/`: the speech models, with their licences and hashes.
- `host.rs`: the few services the rest calls, such as events, folders and background work.
- `locales/`: menu bar texts. The windows are in English only.

Names such as `handy_app_lib` and `HANDY_*` come from [the project this one began with](../THIRD_PARTY_NOTICES.md). They stay, so its fixes are easy to take over.

## Rules

- Nothing waits for setup. Each page asks only for what its own job needs, beside the control.
- Settings show few words. A rare option goes in a section that is closed at first.
- Work that can wait for the disk, the network or a macOS prompt never runs on the screen's thread.
- An error says what happened and what to do, in one sentence. The log gets the details, but never text, keys or recordings.
- Every network address is in `PRIVACY.md`. A new one is added there in the same change.
- There is no updater. Don't add one without signed releases of our own.
- TinyASR stays on the revision in `vendor/tinyasr/REVISION` or a later Apache-2.0 one, never an earlier one.

## Release

`scripts/release-mac.sh` builds the `.dmg`. [docs/releasing.md](releasing.md) has the steps.
