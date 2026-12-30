//! The Talk page: how it records, what it hears, and what it does with the words.

use rune::{col, el, row, text, El};
use rune_kit::{ButtonVariant, ComboboxOption};

use super::window::{stored, Ui, Window};
use super::{keys, models, setup, theme};
use crate::languages::language_name;
use crate::settings::{AutoSubmitKey, LanguageDetectionMode, TinyAsrSettings, APPLE_INTELLIGENCE_PROVIDER_ID};
use crate::{commands, shortcut};

fn pair(id: impl Into<String>, label: impl Into<String>) -> (String, String) {
    (id.into(), label.into())
}

pub fn view(ui: &mut Ui) -> El {
    let header = ui.header("Talk", "Hold the shortcut to speak. Release to type.", Some(ui.keys("transcribe", "Talk")));
    let header = ui.with_trouble("transcribe", header);
    let mut page = col().w_full().gap(22.0).child(header).children(setup::talk(ui));
    // Before there is a speech model, no other choice matters.
    if !setup::has_model(ui.s) {
        return page;
    }
    let recording = recording(ui);
    let speech = speech(ui);
    let output = output(ui);
    page = page
        .child(ui.group("Recording", recording))
        .child(ui.group("Speech", speech))
        .child(ui.group("Output", output));
    let more = col()
        .w_full()
        .gap(6.0)
        .child(ui.disclosure("talk-recording", "Advanced recording options", more_recording))
        .child(ui.disclosure("talk-recognition", "Advanced recognition", more_recognition))
        .child(ui.disclosure("talk-insertion", "Text insertion", insertion))
        .child(ui.disclosure("talk-models", "Manage speech models", models::manage));
    page.child(more)
}

/// The languages the person speaks, as a row.
pub fn languages(ui: &mut Ui) -> El {
    let picker = spoken_languages(ui);
    let about = if ui.s.settings.spoken_languages.is_empty() { "Choose at least one language." } else { "" };
    ui.tall_row("Languages you speak", about, picker)
}

/// Every language some model hears, by its short code.
fn all_languages(s: &Window) -> Vec<ComboboxOption> {
    let mut codes = s
        .models
        .iter()
        .flat_map(|model| &model.supported_languages)
        .map(|code| crate::catalog::language_identity(code))
        .filter(|code| crate::catalog::offers_language(code))
        .collect::<Vec<_>>();
    codes.sort_unstable();
    codes.dedup();
    let mut options = codes
        .into_iter()
        .map(|code| ComboboxOption::new(code.clone(), language_name(&code)))
        .collect::<Vec<_>>();
    options.sort_by(|a, b| a.label.cmp(&b.label));
    options
}

fn chip(ui: &Ui, label: &str, remove: impl Fn(&mut Window) + 'static) -> El {
    let c = &ui.k.c;
    row()
        .h(28.0)
        .pl(10.0)
        .pr(3.0)
        .gap(2.0)
        .center_y()
        .radius(14.0)
        .fill(c.layer_03)
        .child(text(label).font(ui.k.ty.small).color(c.text_base))
        .child(
            el().size(22.0, 22.0)
                .radius(11.0)
                .center()
                .role("button")
                .label(format!("Remove {label}"))
                .hover(c.hover)
                .on_press(move |s: &mut Window| remove(s))
                .child(rune::icon(&theme::CLOSE, 11.0).color(c.text_muted)),
        )
}

/// The languages the person speaks, and a way to add one.
fn spoken_languages(ui: &mut Ui) -> El {
    let spoken = ui.s.settings.spoken_languages.clone();
    let change = |s: &mut Window, languages: Vec<String>| {
        let result = shortcut::change_spoken_languages_setting(s.app.clone(), languages);
        s.done(result);
    };
    let options = all_languages(ui.s)
        .into_iter()
        .filter(|option| !spoken.contains(&option.id))
        .collect::<Vec<_>>();
    let mut chips = row().w_full().gap(6.0).flex_wrap().center_y();
    for code in &spoken {
        let gone = code.clone();
        chips = chips.child(chip(ui, &language_name(code), move |s| {
            let mut left = s.settings.spoken_languages.clone();
            left.retain(|code| *code != gone);
            change(s, left);
        }));
    }
    let add = ui.search("Add a language", None, "Add a language", &options, move |s, id| {
        let mut more = s.settings.spoken_languages.clone();
        more.push(id.to_string());
        change(s, more);
    });
    chips.child(add)
}

fn device_options(devices: &[commands::audio::AudioDevice]) -> Vec<(String, String)> {
    let mut options = vec![pair("Default", "Default")];
    options.extend(
        devices
            .iter()
            .filter(|device| !device.name.eq_ignore_ascii_case("default"))
            .map(|device| pair(&device.name, &device.name)),
    );
    options
}

fn recording(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    let set = &s.settings;
    let mut rows = vec![ui.choice_with(
        "Recording mode",
        "",
        &stored(&set.shortcut_activation),
        vec![
            pair("hold_or_toggle", "Hold or tap"),
            pair("push_to_talk", "Hold to talk"),
            pair("toggle", "Press to start and stop"),
        ],
        |s, id| {
            if let Ok(activation) = serde_json::from_value(id.into()) {
                let result = shortcut::change_shortcut_activation_setting(s.app.clone(), activation);
                s.done(result);
            }
        },
    )];
    let found = s.microphones.as_deref().unwrap_or_default();
    let missing = s.microphones.is_some() && found.is_empty();
    rows.push(ui.choice_with(
        "Microphone",
        if missing { "No microphone found. Connect one, then open this page again." } else { "" },
        set.selected_microphone.as_deref().unwrap_or("Default"),
        device_options(found),
        |s, id| {
            let name = if id == "Default" { "default" } else { id }.to_string();
            s.task(
                |app| commands::audio::set_selected_microphone(app, name),
                |s, result| {
                    s.done(result);
                    s.load_audio_devices();
                },
            );
        },
    ));
    rows.push(ui.toggle("Recording sounds", "", set.audio_feedback, shortcut::change_audio_feedback_setting));
    if set.audio_feedback {
        rows.push(ui.choice_with(
            "Output device",
            "",
            set.selected_output_device.as_deref().unwrap_or("Default"),
            device_options(&s.outputs),
            |s, id| {
                let name = if id == "Default" { "default" } else { id }.to_string();
                let result = commands::audio::set_selected_output_device(s.app.clone(), name);
                s.done(result);
            },
        ));
        let volume = set.audio_feedback_volume;
        rows.push(ui.slider("Volume", "", volume, 0.0..=1.0, 0.05, format!("{:.0}%", volume * 100.0), |s, value| {
            let result = shortcut::change_audio_feedback_volume_setting(s.app.clone(), value);
            s.done(result);
        }));
        rows.push(ui.choice(
            "Sound",
            "",
            &set.sound_theme,
            &[("marimba", "Marimba"), ("pop", "Pop"), ("custom", "Custom")],
            shortcut::change_sound_theme_setting,
        ));
    }
    rows.push(ui.toggle("Mute other audio", "", set.mute_while_recording, shortcut::change_mute_while_recording_setting));
    rows.push(ui.shortcut("cancel", "Cancel recording", ""));
    rows
}

fn speech(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    let set = &s.settings;
    let mut rows = vec![languages(ui)];
    let model = s.models.iter().find(|model| model.id == set.selected_model);
    if let Some(model) = model.filter(|m| m.supports_language_selection && m.supported_languages.len() > 1) {
        let mut named = model
            .supported_languages
            .iter()
            .map(|code| ComboboxOption::new(code.clone(), language_name(code)))
            .collect::<Vec<_>>();
        named.sort_by(|a, b| a.label.cmp(&b.label));
        let mut options = vec![ComboboxOption::new("auto", "Automatic")];
        options.extend(named);
        let picker = ui.search("Language", Some(&set.selected_language), "Automatic", &options, |s, id| {
            let result = shortcut::change_selected_language_setting(s.app.clone(), id.to_string());
            s.done(result);
        });
        rows.push(ui.row("Recognition language", "", picker));
    }
    let chinese = |code: &String| matches!(crate::catalog::language_identity(code).as_str(), "zh" | "yue" | "cmn");
    if set.spoken_languages.iter().any(chinese) {
        rows.push(ui.choice_with(
            "Chinese",
            "",
            &stored(&set.chinese_script),
            vec![
                pair("as_transcribed", "As transcribed"),
                pair("simplified", "Simplified"),
                pair("traditional_tw", "Traditional (Taiwan)"),
                pair("traditional_hk", "Traditional (Hong Kong)"),
            ],
            |s, id| {
                if let Ok(script) = serde_json::from_value(id.into()) {
                    let result = shortcut::change_chinese_script_setting(s.app.clone(), script);
                    s.done(result);
                }
            },
        ));
    }
    if model.is_some_and(|model| model.supports_translation) {
        rows.push(ui.toggle(
            "Translate to English",
            "",
            set.translate_to_english,
            shortcut::change_translate_to_english_setting,
        ));
    }
    let here = s.models.iter().filter(|model| model.is_downloaded).map(|model| pair(&model.id, &model.name)).collect();
    rows.push(ui.choice_with("Speech model", "", &set.selected_model, here, |s, id| models::use_model(s, id.to_string())));
    if tinyasr(set) {
        rows.push(ui.choice_with(
            "Speed and accuracy",
            "",
            &set.tinyasr.beam.to_string(),
            vec![pair("1", "Fastest"), pair("4", "Balanced"), pair("8", "Most accurate")],
            |s, id| change_tinyasr(s, |value| value.beam = id.parse().unwrap_or(4)),
        ));
    }
    rows.push(vocabulary(ui));
    rows
}

fn tinyasr(set: &crate::settings::AppSettings) -> bool {
    set.selected_model.starts_with("tinyasr-")
}

fn change_tinyasr(s: &mut Window, edit: impl FnOnce(&mut TinyAsrSettings)) {
    let mut value = s.settings.tinyasr.clone();
    edit(&mut value);
    let result = shortcut::change_tinyasr_settings(s.app.clone(), value);
    s.done(result);
}

fn vocabulary(ui: &mut Ui) -> El {
    fn add(s: &mut Window) {
        let word = s.edits.remove("word").map(|edit| edit.text.clone()).unwrap_or_default();
        let word = word.trim();
        if word.is_empty() {
            return;
        }
        if s.settings
            .custom_words
            .iter()
            .any(|known| known.eq_ignore_ascii_case(word))
        {
            s.message = Some(format!("\"{word}\" is already in the list."));
            return;
        }
        let mut words = s.settings.custom_words.clone();
        words.push(word.to_string());
        let result = shortcut::update_custom_words(s.app.clone(), words);
        s.done(result);
    }
    let entry = row()
        .gap(8.0)
        .center_y()
        .child(
            ui.field("word", "", "Custom word", Some(180.0))
                .placeholder("Add a word")
                .on_action(|s: &mut Window, _| add(s))
                .build(ui.k),
        )
        .child(ui.button("Add", |s, _| add(s)));
    let title = ui.row(
        "Custom vocabulary",
        "Names and special terms, in A-Z and numbers.",
        entry,
    );
    let words = &ui.s.settings.custom_words;
    if words.is_empty() {
        return title;
    }
    let chips = words.iter().map(|word| {
        let gone = word.clone();
        chip(ui, word, move |s| {
            let mut words = s.settings.custom_words.clone();
            words.retain(|word| *word != gone);
            let result = shortcut::update_custom_words(s.app.clone(), words);
            s.done(result);
        })
    });
    col().w_full().child(title).child(
        row()
            .w_full()
            .flex_wrap()
            .gap(6.0)
            .px(14.0)
            .pb(12.0)
            .children(chips),
    )
}

fn output(ui: &mut Ui) -> Vec<El> {
    let set = &ui.s.settings;
    let mac = cfg!(target_os = "macos");
    let mut rows = vec![ui.choice(
        "Dictation bar",
        "",
        &set.overlay_style,
        &[("live", "Live words"), ("minimal", "Small"), ("none", "Hidden")],
        shortcut::change_overlay_style_setting,
    )];
    if stored(&set.overlay_style) != "none" {
        rows.push(ui.choice(
            "Position",
            "",
            &set.overlay_position,
            &[("bottom", "Bottom"), ("top", "Top")],
            shortcut::change_overlay_position_setting,
        ));
    }
    rows.push(ui.choice(
        "After dictation",
        "",
        &set.clipboard_handling,
        &[("dont_modify", "Keep my clipboard"), ("copy_to_clipboard", "Copy the new text")],
        shortcut::change_clipboard_handling_setting,
    ));
    rows.push(ui.toggle(
        "Remove filler words",
        "",
        set.filler_word_removal_enabled,
        shortcut::change_filler_word_removal_enabled_setting,
    ));
    if tinyasr(set) {
        rows.push(ui.toggle_with("Add paragraphs", "", set.tinyasr.paragraphs, |s| {
            change_tinyasr(s, |value| value.paragraphs = !value.paragraphs);
        }));
    }
    rows.push(ui.toggle("Add trailing space", "", set.append_trailing_space, shortcut::change_append_trailing_space_setting));
    let submit = if set.auto_submit { stored(&set.auto_submit_key) } else { "off".to_string() };
    rows.push(ui.choice_with(
        "Send automatically",
        "Presses this key after typing, which can send a message.",
        &submit,
        vec![
            pair("off", "Off"),
            pair(stored(&AutoSubmitKey::Enter), "Return"),
            pair(stored(&AutoSubmitKey::CmdEnter), if mac { "Cmd + Return" } else { "Super + Enter" }),
            pair(stored(&AutoSubmitKey::CtrlEnter), "Ctrl + Return"),
        ],
        |s, id| {
            let on = id != "off";
            let mut result = shortcut::change_auto_submit_setting(s.app.clone(), on);
            if on && result.is_ok() {
                result = shortcut::change_auto_submit_key_setting(s.app.clone(), id.to_string());
            }
            s.done(result);
        },
    ));
    if tinyasr(set) {
        rows.push(ui.toggle_with("Reduce power use", "Live words update less often.", set.tinyasr.battery_saver, |s| {
            change_tinyasr(s, |value| value.battery_saver = !value.battery_saver);
        }));
    }
    rows.push(ui.toggle(
        "Clean up dictation with AI",
        "Adds a second shortcut. What you say with it is sent to the provider you choose.",
        set.post_process_enabled,
        |app, on| {
            let set = crate::settings::get_settings(&app);
            // Without instructions the second shortcut would clean up nothing.
            if let (true, None, Some(first)) = (on, &set.post_process_selected_prompt_id, set.post_process_prompts.first()) {
                shortcut::set_post_process_selected_prompt(app.clone(), first.id.clone())?;
            }
            shortcut::change_post_process_enabled_setting(app, on)
        },
    ));
    if set.post_process_enabled {
        rows.extend(cleanup(ui));
    }
    rows
}

/// Which AI cleans up dictation, and what it is told.
fn cleanup(ui: &mut Ui) -> Vec<El> {
    let set = &ui.s.settings;
    let provider = set.post_process_provider_id.clone();
    let mut rows = vec![
        ui.shortcut("transcribe_with_post_process", "AI cleanup shortcut", ""),
        ui.choice_with(
            "Cleanup provider",
            "",
            &provider,
            set.post_process_providers.iter().map(|provider| pair(&provider.id, &provider.label)).collect(),
            |s, id| {
                let result = shortcut::set_post_process_provider(s.app.clone(), id.to_string());
                s.done(result);
            },
        ),
    ];
    if provider == APPLE_INTELLIGENCE_PROVIDER_ID {
        if !commands::check_apple_intelligence_available() {
            rows.push(ui.row("Apple Intelligence isn't available on this Mac", "Choose another provider.", el()));
        }
    } else {
        rows.extend(keys::server_rows(ui, &provider));
        rows.extend(keys::key_rows(ui, &provider, "API key"));
        let current = ui.s.settings.post_process_models.get(&provider).cloned().unwrap_or_default();
        let id = provider.clone();
        rows.push(keys::model_row(ui, &provider, &current, move |s, model| {
            let result = shortcut::change_post_process_model_setting(s.app.clone(), id.clone(), model);
            s.done(result);
        }));
    }

    let set = &ui.s.settings;
    let selected = set.post_process_selected_prompt_id.clone().unwrap_or_default();
    let picker = ui.menu(
        "Instructions",
        &selected,
        set.post_process_prompts.iter().map(|prompt| pair(&prompt.id, &prompt.name)).collect(),
        |s, id| {
            let id = id.to_string();
            leave(s, move |s| {
                let result = shortcut::set_post_process_selected_prompt(s.app.clone(), id.clone());
                s.done(result);
            });
        },
    );
    let open = ui.s.more.contains("prompt");
    let edit = ui.button_as(if open { "Close" } else { "Edit…" }, ButtonVariant::Ghost, move |s, _| {
        if open {
            leave(s, |s| {
                s.more.remove("prompt");
            });
        } else {
            s.more.insert("prompt");
        }
    });
    let new = ui.icon_button(&theme::PLUS, "Add instructions", |s, _| {
        leave(s, |s| {
            let made = shortcut::add_post_process_prompt(
                s.app.clone(),
                "New instructions".to_string(),
                "Improve grammar and clarity for the following text: ${output}".to_string(),
            )
            .and_then(|prompt| shortcut::set_post_process_selected_prompt(s.app.clone(), prompt.id));
            s.more.insert("prompt");
            s.done(made);
        });
    });
    let prompt = ui.s.settings.post_process_prompts.iter().find(|prompt| prompt.id == selected).cloned();
    let edit = prompt.is_some().then_some(edit);
    rows.push(ui.row("Instructions", "", row().gap(6.0).center_y().child(picker).children(edit).child(new)));
    if let Some(prompt) = prompt.filter(|_| open) {
        let (id, gone) = (prompt.id.clone(), prompt.id.clone());
        let (name, body) = (prompt.name.clone(), prompt.prompt.clone());
        let save = ui.button_as("Save", ButtonVariant::Contrast, move |s, _| {
            let result = shortcut::update_post_process_prompt(
                s.app.clone(),
                id.clone(),
                s.edit("prompt-name", &name).text.clone(),
                s.edit("prompt-body", &body).text.clone(),
            );
            if result.is_ok() {
                forget(s);
                s.more.remove("prompt");
            }
            s.done(result);
        });
        let title = format!("Delete {}?", prompt.name);
        let delete = ui.button_as("Delete…", ButtonVariant::Ghost, move |s, _| {
            let gone = gone.clone();
            s.confirm = Some(super::window::Confirm {
                title: title.clone(),
                body: "This can't be undone.".into(),
                action: "Delete",
                run: std::rc::Rc::new(move |s| {
                    forget(s);
                    s.more.remove("prompt");
                    let result = shortcut::delete_post_process_prompt(s.app.clone(), gone.clone());
                    s.done(result);
                }),
            });
        });
        let form = keys::text_form(ui, "prompt", &prompt.name, &prompt.prompt)
            .child(ui.note("Write ${output} where the text you said should go."))
            .child(row().gap(8.0).pt(4.0).child(save).child(delete));
        rows.push(el().w_full().padding(14.0).child(form));
    }
    rows
}

fn forget(s: &mut Window) {
    s.edits.remove("prompt-name");
    s.edits.remove("prompt-body");
}

/// Does `then`, after asking when instructions were typed and not saved.
fn leave(s: &mut Window, then: impl Fn(&mut Window) + 'static) {
    let selected = s.settings.post_process_selected_prompt_id.clone().unwrap_or_default();
    let prompt = s.settings.post_process_prompts.iter().find(|prompt| prompt.id == selected);
    let (name, body) = prompt.map(|p| (p.name.clone(), p.prompt.clone())).unwrap_or_default();
    s.leave_form("prompt", &name, &body, then);
}

fn more_recording(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    let set = &s.settings;
    let ms = |value: u64| format!("{value} ms");
    let kept = match (set.always_on_microphone, set.lazy_stream_close) {
        (true, _) => "always",
        (false, true) => "brief",
        _ => "off",
    };
    let mut rows = vec![ui.choice_with(
        "Keep microphone active",
        "Talk then starts faster. macOS shows the microphone as in use.",
        kept,
        vec![pair("off", "Only while recording"), pair("brief", "For 30 seconds after"), pair("always", "Always")],
        |s, id| {
            let (always, brief) = (id == "always", id == "brief");
            let result = shortcut::change_lazy_stream_close_setting(s.app.clone(), brief);
            s.done(result);
            s.task(
                move |app| commands::audio::update_microphone_mode(app, always),
                |s, result| s.done(result),
            );
        },
    )];
    if cfg!(target_os = "macos") {
        rows.push(ui.toggle_with(
            "AirPods compatibility",
            "Moves AirPods to this Mac when an iPhone is playing audio.",
            set.airpods_mode,
            |s| {
                let on = !s.settings.airpods_mode;
                s.task(
                    move |app| commands::audio::change_airpods_mode_setting(app, on),
                    |s, result| s.done(result),
                );
            },
        ));
    }
    if stored(&set.shortcut_activation) == "hold_or_toggle" {
        rows.push(ui.slider(
            "Hold threshold",
            "A shorter press counts as a tap.",
            set.hold_threshold_ms as f32,
            100.0..=1000.0,
            50.0,
            ms(set.hold_threshold_ms),
            |s, value| {
                let result = shortcut::change_hold_threshold_ms_setting(s.app.clone(), value as u64);
                s.done(result);
            },
        ));
    }
    rows.push(ui.slider(
        "Release delay",
        "Catches the end of your last word.",
        set.extra_recording_buffer_ms as f32,
        0.0..=1500.0,
        50.0,
        ms(set.extra_recording_buffer_ms),
        |s, value| {
            let result = shortcut::change_extra_recording_buffer_setting(s.app.clone(), value as u64);
            s.done(result);
        },
    ));
    if s.channels > 1 {
        let mut options = vec![pair("average", "Average all channels")];
        options.extend((0..s.channels).map(|n| pair(n.to_string(), format!("Channel {}", n + 1))));
        let current = set
            .selected_channel
            .filter(|channel| *channel < s.channels)
            .map_or("average".to_string(), |channel| channel.to_string());
        rows.push(ui.choice_with("Input channel", "", &current, options, |s, id| {
            let channel = id.parse().ok();
            s.task(
                move |app| commands::audio::set_selected_channel(app, channel),
                |s, result| s.done(result),
            );
        }));
    }
    rows.push(ui.choice_with(
        "Closed-display microphone",
        "",
        set.clamshell_microphone.as_deref().unwrap_or("Default"),
        device_options(s.microphones.as_deref().unwrap_or_default()),
        |s, id| {
            let name = if id == "Default" { "default" } else { id }.to_string();
            let result = commands::audio::set_clamshell_microphone(s.app.clone(), name);
            s.done(result);
        },
    ));
    rows
}

fn more_recognition(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    let set = &s.settings;
    let mut rows = vec![
        ui.toggle("Skip silence", "", set.vad_enabled, shortcut::change_vad_enabled_setting),
        ui.toggle("Split long audio", "", set.long_form_chunking, shortcut::change_long_form_chunking_setting),
        ui.choice_with(
            "Silence detector",
            "",
            &stored(&set.vad_backend),
            vec![pair("silero", "Silero"), pair("earshot", "Earshot (experimental)")],
            |s, id| {
                if let Ok(backend) = serde_json::from_value(id.into()) {
                    s.task(
                        move |app| shortcut::change_vad_backend_setting(app, backend),
                        |s, result| s.done(result),
                    );
                }
            },
        ),
    ];
    if let Some(found) = &s.accelerators {
        // One menu: the processor, or a graphics chip by name.
        let mut options = vec![pair("auto", "Auto"), pair("cpu", "Processor (CPU)")];
        options.extend(
            found
                .gpu_devices
                .iter()
                .map(|gpu| pair(format!("gpu:{}", gpu.id), &gpu.name)),
        );
        let current = match (stored(&set.transcribe_accelerator).as_str(), &set.transcribe_gpu_device)
        {
            ("gpu", Some(id)) => format!("gpu:{id}"),
            ("gpu", None) => found
                .gpu_devices
                .first()
                .map_or("auto".to_string(), |gpu| format!("gpu:{}", gpu.id)),
            (other, _) => other.to_string(),
        };
        rows.push(ui.choice_with(
            "Processing device",
            "",
            &current,
            options,
            |s, id| {
                let (kind, device) = match id.split_once(':') {
                    Some((kind, device)) => (kind, Some(device.to_string())),
                    None => (id, None),
                };
                let Ok(kind) = serde_json::from_value(kind.into()) else {
                    return;
                };
                let mut result = shortcut::change_transcribe_gpu_device(s.app.clone(), device);
                if result.is_ok() {
                    result = shortcut::change_transcribe_accelerator_setting(s.app.clone(), kind);
                }
                s.done(result);
            },
        ));
    }
    let limited = set.language_detection == LanguageDetectionMode::Always;
    rows.push(ui.toggle_with(
        "Detect selected languages only",
        "Downloads a small language detector.",
        limited,
        move |s| {
            let mode = if limited { LanguageDetectionMode::WhenNeeded } else { LanguageDetectionMode::Always };
            let result = shortcut::change_language_detection_setting(s.app.clone(), mode);
            s.done(result);
            if !limited && !commands::models::is_language_detector_downloaded(s.app.state()) {
                s.task(
                    |app| async move {
                        let manager = app.state();
                        commands::models::download_language_detector(app.clone(), manager).await
                    },
                    |s, result| s.done(result),
                );
            }
        },
    ));
    rows.push(ui.slider(
        "Detection duration",
        "",
        set.language_detection_window_secs as f32,
        2.0..=30.0,
        1.0,
        format!("{} s", set.language_detection_window_secs),
        |s, value| {
            let result = shortcut::change_language_detection_window_setting(s.app.clone(), value as u32);
            s.done(result);
        },
    ));
    if tinyasr(set) {
        let boost = set.tinyasr.word_boost;
        rows.push(ui.slider(
            "Vocabulary recognition strength",
            "Lower it if your words appear when you didn't say them.",
            boost,
            0.0..=4.0,
            0.1,
            if boost == 0.0 { "Off".to_string() } else { format!("{boost:.1}") },
            |s, value| change_tinyasr(s, |set| set.word_boost = value),
        ));
    }
    rows.push(ui.slider(
        "Vocabulary matching sensitivity",
        "How readily a word is changed to one of yours.",
        set.word_correction_threshold as f32,
        0.0..=1.0,
        0.01,
        format!("{:.2}", set.word_correction_threshold),
        |s, value| {
            let result = shortcut::change_word_correction_threshold_setting(s.app.clone(), f64::from(value));
            s.done(result);
        },
    ));
    rows.push(ui.choice_with(
        "Release model after",
        "Frees memory. The next recording then starts slower.",
        &stored(&set.model_unload_timeout),
        vec![
            pair("never", "Never"),
            pair("immediately", "Immediately"),
            pair("min2", "2 minutes"),
            pair("min5", "5 minutes"),
            pair("min10", "10 minutes"),
            pair("min15", "15 minutes"),
            pair("hour1", "1 hour"),
        ],
        |s, id| {
            if let Ok(timeout) = serde_json::from_value(id.into()) {
                commands::transcription::set_model_unload_timeout(s.app.clone(), timeout);
                s.refresh();
            }
        },
    ));
    rows
}

fn insertion(ui: &mut Ui) -> Vec<El> {
    let set = &ui.s.settings;
    let mac = cfg!(target_os = "macos");
    let mut pasting = vec![("ctrl_v", if mac { "Paste (Cmd + V)" } else { "Paste (Ctrl + V)" })];
    if !mac {
        pasting.push(("direct", "Type it"));
        pasting.push(("ctrl_shift_v", "Paste (Ctrl + Shift + V)"));
        pasting.push(("shift_insert", "Paste (Shift + Insert)"));
    }
    if cfg!(target_os = "linux") {
        pasting.push(("external_script", "External script"));
    }
    pasting.push(("none", "Don't insert"));
    let ms = |value: u64| format!("{value} ms");
    let mut rows = vec![ui.choice("Insert text by", "", &set.paste_method, &pasting, shortcut::change_paste_method_setting)];
    if stored(&set.paste_method) == "external_script" {
        let script = set.external_script_path.clone().unwrap_or_default();
        rows.push(ui.words("Script", "", &script, "/path/to/script.sh", |_| None, |s, path| {
            let path = Some(path).filter(|path| !path.is_empty());
            let result = shortcut::change_external_script_path_setting(s.app.clone(), path);
            s.done(result);
        }));
    }
    rows.push(ui.slider(
        "Paste delay",
        "Raise it if nothing is pasted.",
        set.paste_delay_ms as f32,
        10.0..=1000.0,
        10.0,
        ms(set.paste_delay_ms),
        |s, value| {
            let result = shortcut::change_paste_delay_ms_setting(s.app.clone(), value as u64);
            s.done(result);
        },
    ));
    rows.push(ui.slider(
        "Clipboard restore delay",
        "Raise it if your old clipboard is pasted instead.",
        set.paste_delay_after_ms as f32,
        10.0..=1000.0,
        10.0,
        ms(set.paste_delay_after_ms),
        |s, value| {
            let result = shortcut::change_paste_delay_after_ms_setting(s.app.clone(), value as u64);
            s.done(result);
        },
    ));
    rows.push(ui.toggle(
        "Compatibility mode",
        "Restores your clipboard only once the app has read the text.",
        set.reliable_paste,
        shortcut::change_reliable_paste_setting,
    ));
    rows
}
