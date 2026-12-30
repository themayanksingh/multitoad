# Privacy

Multitoad has no account, no cloud service of its own, and no tracking or crash reporting. Its author receives nothing from it.

## What stays on your Mac

- **Your voice.** Speech is turned into text by a model on your Mac.
- **Dictation history.** The last 5 dictations are kept, with their recordings, so you can copy or try them again. Change that,
  or turn it off, in History > Storage.
- **Screenshots.** They go to your clipboard, and to a folder if you choose one. Screenshot history is off until you turn it on. It keeps the last 50
  with their originals, so you can edit them again. That means the picture under a blur is still there. The copy you save or share has the blur baked in.
- **Text and QR codes in a screenshot.** They are read on your Mac.
- **API keys.** They are kept in your Mac's Keychain, never in a settings file.
- **Logs.** They say what the app did and what failed. They never hold your text, recordings, keys or provider answers.

## What is sent, and when

- **Fix Text** sends the selected text, the tool's instructions, and anything you type in "Extra instructions" to the provider you chose.
- **AI cleanup for Talk** does the same with the transcribed text. It is off until you turn it on. Your voice is never sent.
- **Saving an API key** sends one small request to that provider to check the key. Choosing a model asks it for its list of models.
- **Downloading a speech model** connects to Hugging Face, or to GitHub for TinyASR. They see your IP address and which file you asked for.
- **Opening a link** in the app opens it in your browser.

Nothing else uses the internet. Multitoad does not check for updates.

A provider has its own terms for what it does with the text. Read them before you send something private. With a server on
your own Mac the text does not leave it. Multitoad refuses a remote server that doesn't use HTTPS, and a key saved for one server is not sent to another.

## Your clipboard

In apps that don't let Multitoad read the selection directly, Fix Text copies it, pastes the result, and then puts back what was on your clipboard.
Clipboard managers may record the text in between.

## Delete everything

1. In History > Storage, choose Delete All Dictation. In Screenshots, choose Clear Screenshot History.
2. In Fix Text, remove each API key.
3. Choose Open Data Folder in History > Storage, quit Multitoad, and delete that folder. It is `~/Library/Application Support/app.multitoad.desktop`.
   Delete the logs too, in `~/Library/Logs/app.multitoad.desktop`.
4. Speech models from Hugging Face are in `~/.cache/huggingface`, which other apps may share. Remove a model in Multitoad to delete its files.
5. Move Multitoad to the Trash.
