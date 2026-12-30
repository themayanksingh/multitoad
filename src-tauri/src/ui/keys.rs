//! An AI provider in the settings: its key, whether it answers, and its models.

use rune::{col, el, icon, row, text, El, LiveRegion};
use rune_kit::{Button, ButtonVariant, ComboboxOption, ControlSize};

use super::theme;
use super::window::{stored, Confirm, KeyState, Ui, Window};
use crate::llm_client::trouble;
use crate::secrets::{self, KeyPlace};
use crate::settings::PostProcessApiFormat;
use crate::shortcut;

pub fn has_key(s: &Window, provider: &str) -> bool {
    secrets::place(&s.settings, provider) == KeyPlace::Saved
}

pub fn label(s: &Window, provider: &str) -> String {
    s.settings.post_process_provider(provider).map_or(provider, |found| &found.label).to_string()
}

/// Asks the provider about the saved key. The models can come later than the answer.
pub fn check_key(s: &mut Window, provider: &str) {
    s.checks += 1;
    let turn = KeyState::Checking(s.checks);
    s.keys.insert(provider.to_string(), turn.clone());
    let (id, asked) = (provider.to_string(), provider.to_string());
    s.task(
        |app| shortcut::check_provider_key(app, asked),
        move |s, result| {
            // The key was changed, removed or checked again while the provider answered.
            if s.keys.get(&id) != Some(&turn) {
                return;
            }
            let state = match result {
                Ok(models) => {
                    match models {
                        Some(models) => drop(s.ai_models.insert(id.clone(), Ok(models))),
                        None => load_models(s, &id),
                    }
                    KeyState::Works
                }
                Err(why) => KeyState::Refused(why),
            };
            s.keys.insert(id, state);
        },
    );
}

fn load_models(s: &mut Window, provider: &str) {
    if !s.loading_models.insert(provider.to_string()) {
        return;
    }
    let (id, asked) = (provider.to_string(), provider.to_string());
    s.task(
        |app| shortcut::fetch_post_process_models(app, asked),
        move |s, result| {
            s.loading_models.remove(&id);
            s.ai_models.insert(id, result);
        },
    );
}

/// Writes the key away from the screen's thread: macOS may ask the person first.
fn store(s: &mut Window, provider: &str, key: String) {
    s.saving.insert(provider.to_string());
    let (id, target, removes) = (provider.to_string(), provider.to_string(), key.is_empty());
    s.task(
        |app| async move {
            crate::host::async_runtime::spawn_blocking(move || {
                shortcut::change_post_process_api_key_setting(app, target, key)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|result| result)
        },
        move |s, result| {
            s.saving.remove(&id);
            let stored = result.is_ok();
            s.done(result);
            if stored {
                s.edits.remove(&format!("key-{id}"));
                s.changing.remove(&id);
                s.keys.remove(&id);
                s.ai_models.remove(&id);
                if !removes && s.settings.post_process_provider(&id).is_some() {
                    check_key(s, &id);
                }
            }
        },
    );
}

/// The key and, once it is known, whether the provider takes it. `title` names the key.
pub fn key_rows(ui: &mut Ui, provider: &str, title: &str) -> Vec<El> {
    let c = ui.k.c.clone();
    let place = secrets::place(&ui.s.settings, provider);
    let saved = place == KeyPlace::Saved;
    let status = |words: &str, good: Option<bool>| {
        let glyph = good.map(|good| {
            let (glyph, color) = if good { (&theme::CHECK, c.bg_accent) } else { (&theme::NOTICE, theme::error(ui.dark)) };
            icon(glyph, 15.0).color(color)
        });
        row()
            .gap(6.0)
            .center_y()
            .role("status")
            .live_region(LiveRegion::Polite)
            .label(format!("{title}: {words}"))
            .children(glyph)
            .child(text(words).font(ui.k.ty.ui).color(if good.is_some() { c.text_base } else { c.text_muted }))
    };
    if ui.s.saving.contains(provider) {
        return vec![ui.row(title, "", status("Saving…", None))];
    }
    if saved && !ui.s.changing.contains(provider) {
        let id = provider.to_string();
        let change = ui.button_as("Change…", ButtonVariant::Ghost, move |s, _| {
            s.changing.insert(id.clone());
        });
        let control = row().gap(8.0).center_y().child(status("Saved in Keychain", Some(true))).child(change);
        let mut rows = vec![ui.row(title, "", control)];
        let words = match ui.s.keys.get(provider) {
            None => return rows,
            Some(KeyState::Checking(_)) => return {
                rows.push(ui.row("Connection", "", status("Checking…", None)));
                rows
            },
            Some(KeyState::Works) => return {
                rows.push(ui.row("Connection", "", status("Connected", Some(true))));
                rows
            },
            Some(KeyState::Refused(why)) => why.clone(),
        };
        let short = trouble(&words);
        let mut control = row().gap(8.0).center_y().child(status(short, Some(false)));
        // The same key would only be refused again.
        if short != "Key rejected" {
            let id = provider.to_string();
            control = control.child(ui.button("Check Again", move |s, _| check_key(s, &id)));
        }
        rows.push(ui.row("Connection", &words, control));
        return rows;
    }
    if place == KeyPlace::Settings && !ui.s.changing.contains(provider) {
        let (id, gone) = (provider.to_string(), provider.to_string());
        let control = row()
            .gap(8.0)
            .child(ui.button("Move to Keychain", move |s, _| {
                let key = s.settings.post_process_api_keys.get(&id).cloned().unwrap_or_default();
                store(s, &id, key);
            }))
            .child(ui.button_as("Change…", ButtonVariant::Ghost, move |s, _| {
                s.changing.insert(gone.clone());
            }));
        return vec![ui.row(title, "This key isn't in the Keychain yet, so it isn't used.", control)];
    }

    let field_key = format!("key-{provider}");
    let id = provider.to_string();
    let save = move |s: &mut Window| {
        let typed = s.edits.get(&format!("key-{id}")).map(|edit| edit.text.trim().to_string()).unwrap_or_default();
        if !typed.is_empty() {
            store(s, &id, typed);
        }
    };
    let empty = ui.s.edits.get(&field_key).is_none_or(|edit| edit.text.trim().is_empty());
    let hint = match ui.s.settings.post_process_provider(provider) {
        Some(provider) => format!("Paste your {} API key", provider.label),
        None => "Paste your key".to_string(),
    };
    let press = save.clone();
    let field = ui
        .field(&field_key, "", title, None)
        .secure()
        .placeholder(hint)
        .on_action(move |s: &mut Window, _| press(s))
        .build(ui.k);
    let button = Button::new("Save key")
        .variant(ButtonVariant::Contrast)
        .control_size(ControlSize::Regular)
        .disabled(empty)
        .on_press(move |s: &mut Window, _: &mut rune::Tx| save(s))
        .build(ui.k);
    let mut line = row().w_full().gap(8.0).center_y().child(el().grow(1.0).shrink().child(field)).child(button);
    if place == KeyPlace::Saved || place == KeyPlace::Settings {
        let id = provider.to_string();
        let gone = provider.to_string();
        line = line
            .child(ui.button_as("Cancel", ButtonVariant::Ghost, move |s, _| {
                s.edits.remove(&format!("key-{id}"));
                s.changing.remove(&id);
            }))
            .child(ui.button_as("Remove…", ButtonVariant::Ghost, move |s, _| {
                let gone = gone.clone();
                s.confirm = Some(Confirm {
                    title: "Remove saved key?".into(),
                    body: "It is deleted from this Mac.".into(),
                    action: "Remove",
                    run: std::rc::Rc::new(move |s| store(s, &gone, String::new())),
                });
            }));
    }
    let about = match place {
        KeyPlace::OtherServer(server) => format!("Your saved key is only for {server}. Add one for this server if it needs one."),
        _ => "Stored in macOS Keychain. It cannot be shown again.".to_string(),
    };
    vec![ui.tall_row(title, &about, line)]
}

/// The address and format of a provider the person runs or pays for elsewhere.
pub fn server_rows(ui: &mut Ui, provider: &str) -> Vec<El> {
    let found = ui.s.settings.post_process_provider(provider).filter(|found| found.allow_base_url_edit);
    let Some(found) = found.cloned() else { return Vec::new() };
    let id = found.id.clone();
    let address = ui.words(
        "Server URL",
        "",
        &found.base_url,
        "https://",
        crate::llm_client::address_trouble,
        move |s, url| {
            let result = shortcut::change_post_process_base_url_setting(s.app.clone(), id.clone(), url);
            s.ai_models.remove(&id);
            s.keys.remove(&id);
            s.done(result);
        },
    );
    let id = found.id.clone();
    let format = ui.choice_with(
        "API format",
        "",
        &stored(&found.api_format),
        vec![
            (stored(&PostProcessApiFormat::OpenAi), "OpenAI".into()),
            (stored(&PostProcessApiFormat::Anthropic), "Anthropic".into()),
        ],
        move |s, format| {
            if let Ok(format) = serde_json::from_value(format.into()) {
                let result = shortcut::change_post_process_api_format_setting(s.app.clone(), id.clone(), format);
                s.keys.remove(&id);
                s.done(result);
            }
        },
    );
    vec![address, format]
}

/// The model: a list once the provider has sent one. Only a server of your own takes a typed name.
pub fn model_row(
    ui: &mut Ui,
    provider: &str,
    current: &str,
    change: impl Fn(&mut Window, String) + Clone + 'static,
) -> El {
    let listed = match ui.s.ai_models.get(provider) {
        Some(Ok(models)) if !models.is_empty() => models.clone(),
        other => {
            let failed = other.and_then(|found| found.as_ref().err()).cloned().unwrap_or_default();
            if provider == "custom" {
                return ui.words("Model", &failed, current, "Model name", |_| None, move |s, name| change(s, name));
            }
            let id = provider.to_string();
            let shown = if current.is_empty() { "None yet" } else { current };
            let mut control = row().gap(8.0).center_y().child(
                text(shown.to_string()).font(ui.k.ty.ui).color(ui.k.c.text_muted).truncate().max_w(200.0),
            );
            control = control.child(if ui.s.loading_models.contains(provider) {
                text("Loading…").font(ui.k.ty.ui).color(ui.k.c.text_muted)
            } else {
                ui.button("Choose…", move |s, _| load_models(s, &id))
            });
            return ui.row("Model", &failed, control);
        }
    };
    let mut options =
        listed.iter().map(|model| ComboboxOption::new(model.clone(), model.clone())).collect::<Vec<_>>();
    let known = listed.iter().any(|model| model.strip_prefix("models/").unwrap_or(model) == current);
    if !current.is_empty() && !listed.iter().any(|model| model == current) {
        options.insert(0, ComboboxOption::new(current.to_string(), current.to_string()));
    }
    let picker = ui.search(
        &format!("models-{provider}"),
        Some(current).filter(|model| !model.is_empty()),
        "Choose a model",
        &options,
        move |s, model| change(s, model.to_string()),
    );
    let about = if known || current.is_empty() { "" } else { "This provider doesn't list that model. Choose another one." };
    ui.row("Model", about, picker)
}

/// A name and its instructions, as `<key>-name` and `<key>-body`.
pub fn text_form(ui: &Ui, key: &str, name: &str, body: &str) -> El {
    let body_key = format!("{key}-body");
    let edit = ui.s.edit(&body_key, body);
    let start = body.to_string();
    let label = |words: &str| text(words).font(ui.k.ty.small).color(ui.k.c.text_muted);
    col()
        .w_full()
        .gap(6.0)
        .child(label("Name"))
        .child(ui.field(&format!("{key}-name"), name, "Name", None).build(ui.k))
        .child(label("Instructions").pt(4.0))
        .child(
            rune_kit::TextArea::new(&edit)
                .label("Instructions")
                .width(None)
                .auto_grow(5, 14)
                .on_edit(move |s: &mut Window| {
                    s.edits.entry(body_key.clone()).or_insert_with(|| rune::TextEdit::new(start.clone()))
                })
                .build(ui.k),
        )
}
