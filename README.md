# Multitoad

**3 in 1: voice typing, writing fixes and screenshots. One Mac menu bar app, three shortcuts.**

![The Multitoad settings window, with a shortcut each for Talk, Fix Text and Screenshot](docs/media/general.png)

Multitoad is free, open source and written in Rust. Version 0.1.0 is a public beta: expect rough edges, and please
[report them](https://github.com/themayanksingh/multitoad/issues).

## Download

Get the `.dmg` file from [the latest release](https://github.com/themayanksingh/multitoad/releases/latest), then follow
[Install](#install). Apple has not checked this beta, so macOS blocks it the first time. You can also
[build it yourself](#build-it-yourself).

You need:

- a Mac with Apple silicon (M1 or later)
- macOS 14 or later (tested so far on macOS 27)

## The three shortcuts

- **Talk:** left `Ctrl` + `Space`
- **Fix Text:** `Option` + `Space`
- **Screenshot:** `Cmd` + `Shift` + `D`

Each one can be changed, and each is set up on its own. Use one and ignore the others if you like.

### Talk

Hold the shortcut, speak, and let go. The words appear where your cursor is.

- Speech becomes text on your Mac. Your voice is not sent anywhere.
- Live words show in a small bar while you speak, with models that support it.
- Pick the languages you speak, and Multitoad suggests a model. The suggested ones are about 30 to 38 MB each.
- Drop an audio file on the window to get its text.

### Fix Text

Select text in any app and press the shortcut. Mistakes are corrected in place.

![Fix Text showing each change, with removed words struck through and new words underlined](docs/media/fix-text.png)

- With nothing selected, a window opens where you can paste text, see each change, and undo it.
- Grammar is built in. Add your own tools with your own instructions.
- **The text you select is sent to the AI provider you choose.** See [AI providers](#ai-providers).

### Screenshots

Press the shortcut and drag. Copy it, save it, pin it, or mark it up.

![The screenshot editor with an arrow, a number and a blurred line](docs/media/editor.png)

- Capture an area, a window, the whole screen, or a page that scrolls.
- Draw, blur, crop, measure, pick colours, and add a background.
- Copy text and QR codes straight from the screen. This is read on your Mac.

Everything it can do is in [docs/screenshots.md](docs/screenshots.md).

## Install

1. Open the downloaded `.dmg` file. If you built it yourself, skip to step 2.
2. Drag Multitoad to Applications.
3. Open it. macOS says it can't check the app. Close that message.
4. Go to System Settings > Privacy & Security, scroll down to Multitoad and choose **Open Anyway**. You do this once.
5. A toad appears in the menu bar.

To check the download, compare its SHA-256 with the one on the release page:

```bash
shasum -a 256 ~/Downloads/Multitoad-0.1.0-macOS-arm64.dmg
```

## Small and fast

Multitoad is a native Mac app with no browser inside. Its suggested speech models are
[TinyASR](https://github.com/dkaraush/tinyasr), an open-source project by dkaraush. They run on your Mac's processor.

- **About 10 seconds** to turn 10 minutes of speech into text
- **About 0.1 seconds** to turn a short sentence into text
- **32 MB** for the English speech model
- **39 MB** of memory while it waits in the menu bar

Measured with version 0.1.0 on an Apple M4 with 24 GB of memory, using computer-made English speech and a model that was already
loaded. Memory is before the first dictation. Your Mac may differ. To time a recording of your own, use a 16 kHz mono WAV file:

```bash
/Applications/Multitoad.app/Contents/MacOS/multitoad --transcribe-file speech.wav --json --repeat 3
```

## Permissions

macOS asks only when you set up the job that needs it.

- **Microphone:** for Talk.
- **Accessibility:** to type into other apps, and to read and replace the text you select.
- **Screen Recording:** for Screenshots.

If you said no, turn it on in System Settings > Privacy & Security. The page of that job in Multitoad has a button for it.

## Privacy

There is no account, no cloud service and no tracking. Multitoad uses the internet only to:

- download a speech model when you ask for one
- send text to the AI provider you chose, when you use Fix Text or turn on AI cleanup for Talk
- check an API key when you save it, and list that provider's models

The details, and how to delete everything, are in [PRIVACY.md](PRIVACY.md).

## AI providers

Fix Text needs a provider. Choose one in Settings > Fix Text and paste your own API key. It is kept in your Mac's Keychain, and
Multitoad never shows it again. The provider may charge you, and its own privacy terms apply to the text you send.

You can choose OpenAI, Anthropic, Google Gemini, DeepSeek, Groq, Cerebras, OpenRouter, Z.AI or a server of your own. A server on
the same Mac, such as Ollama, keeps the text on your Mac.

## Build it yourself

You need Rust, CMake and Xcode's command line tools.

```bash
git clone https://github.com/themayanksingh/multitoad.git
cd multitoad
scripts/package-mac.sh
```

The app is written to `src-tauri/target/release/bundle/Multitoad.app`. It is signed for your own use, not notarised by Apple.

## Contributing

Bug reports and small fixes are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Report a security problem as
[SECURITY.md](SECURITY.md) says, not in a public issue.

## Licence

Created by Mayank Singh. Multitoad is released under the [MIT licence](LICENSE). It includes open source software by other people, and the
speech models have licences of their own: see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
