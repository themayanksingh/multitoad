//! The speech models: get one, use it, or delete it.

use rune::{col, el, icon, row, text, El};
use rune_kit::{Button, ButtonVariant, ControlSize, Progress};

use super::theme;
use super::window::{Confirm, Ui, Window};
use crate::commands::models as engine;
use crate::languages::language_name;
use crate::managers::model::{canonical_language_code, ModelInfo};

pub fn use_model(s: &mut Window, id: String) {
    s.model_loading = true;
    s.task(
        |app| async move {
            // Loading takes seconds, so it stays off the async threads.
            crate::host::async_runtime::spawn_blocking(move || {
                engine::switch_active_model(&app, &id)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|result| result)
        },
        |s, result| {
            s.model_loading = false;
            s.done(result);
        },
    );
}

/// Downloads a model and starts using it.
pub fn download(s: &mut Window, id: String) {
    if let Some(model) = s.models.iter_mut().find(|model| model.id == id) {
        model.is_downloading = true;
    }
    let wanted = id.clone();
    s.task(
        |app| async move { engine::download_model(app.clone(), app.state(), wanted).await },
        move |s, result| {
            s.downloads.remove(&id);
            s.load_models();
            // Cancelling also ends here, without a file.
            let app = s.app.clone();
            let ready = app
                .state::<std::sync::Arc<crate::managers::model::ModelManager>>()
                .get_model_info(&id)
                .is_some_and(|model| model.is_downloaded);
            s.done(result);
            if ready {
                use_model(s, id);
            }
        },
    );
}

fn hears(model: &ModelInfo, spoken: &[String]) -> usize {
    spoken
        .iter()
        .filter(|code| {
            model
                .supported_languages
                .iter()
                .any(|known| canonical_language_code(known) == canonical_language_code(code))
        })
        .count()
}

/// The models to suggest: those that hear most of `spoken` first, and among
/// them TinyASR, then the recommended ones, then the smaller ones.
pub fn suggested<'a>(models: &'a [ModelInfo], spoken: &[String]) -> Vec<&'a ModelInfo> {
    let mut fitting = models
        .iter()
        .filter(|model| !model.is_custom && (model.is_offered() || model.is_downloaded) && hears(model, spoken) > 0)
        .collect::<Vec<_>>();
    fitting.sort_by_key(|model| {
        (
            std::cmp::Reverse(hears(model, spoken)),
            !model.id.starts_with("tinyasr-"),
            !model.is_recommended,
            crate::catalog::rank_of(&model.id),
            model.size_mb,
        )
    });
    fitting
}

fn size(mb: u64) -> String {
    if mb >= 1000 {
        format!("{:.1} GB", mb as f64 / 1000.0)
    } else {
        format!("{mb} MB")
    }
}

fn languages(model: &ModelInfo) -> String {
    match model.supported_languages.as_slice() {
        [] => String::new(),
        few if few.len() <= 4 => few
            .iter()
            .map(|code| language_name(code))
            .collect::<Vec<_>>()
            .join(", "),
        many => format!("{} languages", many.len()),
    }
}

fn license(model: &ModelInfo) -> Option<String> {
    model.license().map(|license| format!("{license} licence"))
}

/// Opens the page where the model and its terms are.
fn source(ui: &Ui, model: &ModelInfo) -> Option<El> {
    let page = model.page()?;
    Some(ui.button_as("Source", ButtonVariant::Ghost, move |s, _| {
        s.done(crate::host::open(&page).map_err(|e| e.to_string()));
    }))
}

fn meter(ui: &Ui, label: &str, score: f32) -> Option<El> {
    (score > 0.0).then(|| {
        let c = &ui.k.c;
        row()
            .gap(6.0)
            .center_y()
            .child(text(label).font(ui.k.ty.small).color(c.text_faint))
            .child(
                row()
                    .size(44.0, 4.0)
                    .radius(2.0)
                    .fill(c.layer_04)
                    .child(el().size(44.0 * score.min(1.0), 4.0).radius(2.0).fill(c.bg_accent)),
            )
    })
}

/// One model, with what can be done with it now.
pub fn model_row(ui: &Ui, model: &ModelInfo) -> El {
    let c = &ui.k.c;
    let id = model.id.clone();
    let current = ui.s.settings.selected_model == model.id;
    let progress = ui.s.downloads.get(&model.id);
    let downloading = progress.is_some() || model.is_downloading;
    let controls = if downloading {
        row().child(ui.button("Cancel", move |s, _| {
            let id = id.clone();
            s.task(
                |app| async move { engine::cancel_download(app.state(), id).await },
                |s, result| s.done(result),
            );
        }))
    } else if !model.is_downloaded {
        let label = if model.partial_size > 0 { "Resume" } else { "Download" };
        row()
            .gap(4.0)
            .center_y()
            .children(source(ui, model))
            .child(ui.button(label, move |s, _| download(s, id.clone())))
    } else {
        let used = if current {
            row()
                .gap(5.0)
                .center_y()
                .child(icon(&theme::CHECK, 14.0).color(c.text_muted))
                .child(text("In use").font(ui.k.ty.ui).color(c.text_muted))
        } else {
            let id = id.clone();
            ui.button("Use", move |s, _| use_model(s, id.clone()))
        };
        let (name, mb) = (model.name.clone(), model.size_mb);
        row().gap(4.0).center_y().child(used).child(ui.icon_button(
            &theme::TRASH,
            &format!("Delete {}", model.name),
            move |s, _| {
                let id = id.clone();
                s.confirm = Some(Confirm {
                    title: format!("Delete {name}?"),
                    body: if current {
                        "Multitoad can't transcribe until you choose another model.".to_string()
                    } else {
                        format!("This frees {}. You can download it again.", size(mb))
                    },
                    action: "Delete",
                    run: std::rc::Rc::new(move |s| {
                        let id = id.clone();
                        s.task(
                            |app| async move {
                                engine::delete_model(app.clone(), app.state(), app.state(), id)
                                    .await
                            },
                            |s, result| {
                                s.done(result);
                                s.load_models();
                            },
                        );
                    }),
                });
            },
        ))
    };
    let mut facts = vec![size(model.size_mb)];
    let spoken = languages(model);
    if !spoken.is_empty() {
        facts.push(spoken);
    }
    if model.supports_streaming {
        facts.push("Live words".to_string());
    }
    facts.extend(license(model));
    let mut about = col()
        .grow(1.0)
        .shrink()
        .gap(3.0)
        .child(
            text(model.name.clone())
                .font(ui.k.ty.ui_medium)
                .color(c.text_base)
                .truncate(),
        )
        .child(ui.note(facts.join(" · ")));
    let meters = [
        meter(ui, "Accuracy", model.accuracy_score),
        meter(ui, "Speed", model.speed_score),
    ];
    if meters.iter().any(Option::is_some) {
        about = about.child(row().gap(14.0).children(meters.into_iter().flatten()));
    }
    if let Some(progress) = progress {
        let speed = progress
            .bytes_per_sec
            .map(|bytes| format!(" · {:.1} MB/s", bytes / 1_000_000.0))
            .unwrap_or_default();
        about = about
            .child(
                Progress::new(Some(progress.percentage as f32 / 100.0))
                    .label(format!("Downloading {}", model.name))
                    .build(ui.k),
            )
            .child(ui.note(format!("{:.0}%{speed}", progress.percentage)));
    } else if !model.is_downloaded && !downloading && model.partial_size > 0 {
        about = about.child(ui.note("Download interrupted."));
    } else if downloading {
        about = about.child(ui.note("Starting download…"));
    }
    row()
        .key(format!("model-{}", model.id))
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(16.0)
        .center_y()
        .child(about)
        .child(controls)
}

/// The one model to start with, and the others only when asked for.
pub fn first_choice(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    if s.models.is_empty() {
        return vec![loading(ui)];
    }
    let spoken = &s.settings.spoken_languages;
    if spoken.is_empty() {
        let button = Button::new("Download and continue")
            .variant(ButtonVariant::Contrast)
            .control_size(ControlSize::Regular)
            .disabled(true)
            .build(ui.k);
        return vec![ui.row("Speech model", "Choose at least one language.", button)];
    }
    let mut fitting = suggested(&s.models, spoken);
    // A download that began stays in view.
    fitting.sort_by_key(|model| (!s.downloads.contains_key(&model.id) && !model.is_downloading, !model.is_downloaded));
    let Some(best) = fitting.first() else {
        return vec![ui.row("No speech model knows these languages", "Choose another language.", el())];
    };
    let busy = best.is_downloading || s.downloads.contains_key(&best.id);
    let first = if best.is_downloaded || busy || best.partial_size > 0 {
        model_row(ui, best)
    } else {
        let id = best.id.clone();
        let facts = [Some(best.name.clone()), Some(size(best.size_mb)), Some(languages(best)), license(best)];
        ui.row(
            "Speech model for your languages",
            &facts.into_iter().flatten().collect::<Vec<_>>().join(" · "),
            row().gap(4.0).center_y().children(source(ui, best)).child(
                ui.button_as("Download and continue", ButtonVariant::Contrast, move |s, _| download(s, id.clone())),
            ),
        )
    };
    let mut rows = vec![first];
    let others: Vec<El> = fitting.iter().skip(1).take(5).map(|model| model_row(ui, model)).collect();
    if !others.is_empty() && !busy {
        let open = s.all_models;
        let label = if open { "Hide other models" } else { "Choose another model…" };
        rows.push(row().px(8.0).py(6.0).child(ui.button_as(label, ButtonVariant::Ghost, |s, _| s.all_models = !s.all_models)));
        if open {
            rows.extend(others);
        }
    }
    rows
}

fn loading(ui: &Ui) -> El {
    if ui.s.models_failed {
        ui.row("Couldn't load speech models", "", ui.button("Try Again", |s, _| s.load_models()))
    } else {
        ui.row("Loading speech models…", "", el())
    }
}

/// Every model: the ones here, the ones that fit the person's languages, and on request the rest.
pub fn manage(ui: &mut Ui) -> Vec<El> {
    let s = ui.s;
    if s.models.is_empty() {
        return vec![loading(ui)];
    }
    let (mut here, away): (Vec<_>, Vec<_>) =
        s.models.iter().partition(|model| model.is_downloaded || model.is_downloading);
    here.sort_by_key(|model| (model.id != s.settings.selected_model, model.name.clone()));
    let mut rows = here.into_iter().map(|model| model_row(ui, model)).collect::<Vec<_>>();
    let away = away.into_iter().filter(|model| model.is_offered()).cloned().collect::<Vec<_>>();
    let fitting = suggested(&away, &s.settings.spoken_languages);
    let shown = if s.all_models { fitting.len() } else { 3 };
    rows.extend(fitting.iter().take(shown).map(|model| model_row(ui, model)));
    if s.all_models {
        let rest = away.iter().filter(|model| !fitting.iter().any(|fit| fit.id == model.id));
        rows.extend(rest.map(|model| model_row(ui, model)));
    }
    let label = if s.all_models { "Show fewer" } else { "Show all models" };
    let last = row()
        .px(8.0)
        .py(6.0)
        .gap(8.0)
        .child(ui.button_as(label, ButtonVariant::Ghost, |s, _| s.all_models = !s.all_models))
        .child(ui.button_as("Rescan folder", ButtonVariant::Ghost, |s, _| {
            s.task(
                |app| async move { engine::rescan_local_models(app.state()).await },
                |s, result| {
                    s.done(result);
                    s.load_models();
                },
            );
        }));
    rows.push(last);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, languages: &[&str], recommended: bool) -> ModelInfo {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "description": "", "filename": "", "source": "Local",
            "size_mb": 10, "is_downloaded": false, "is_downloading": false, "partial_size": 0,
            "accuracy_score": 0.0, "speed_score": 0.0, "supports_translation": false,
            "is_recommended": recommended, "supported_languages": languages,
            "supports_language_selection": true, "is_custom": false,
            "supports_streaming": true, "supports_language_detection": true,
        }))
        .unwrap()
    }

    #[test]
    fn a_model_that_hears_every_language_comes_first() {
        let big = "handy-computer/whisper-medium-gguf/whisper-medium-Q8_0.gguf";
        // Terms of its own, so it is only shown to someone who already has it.
        let unclear = "handy-computer/parakeet-unified-en-0.6b-gguf/parakeet-unified-en-0.6b-Q8_0.gguf";
        assert!(crate::catalog::license_of(big).is_some() && crate::catalog::license_of(unclear).is_some());
        let models = [
            model(unclear, &["en", "hi", "de"], true),
            model("tinyasr-de", &["de"], false),
            model(big, &["en", "hi", "de"], true),
            model("tinyasr-en", &["en-US"], false),
            model("tinyasr-hi", &["hi"], false),
        ];
        let ids = |spoken: &[&str]| {
            let spoken = spoken.iter().map(|code| code.to_string()).collect::<Vec<_>>();
            suggested(&models, &spoken)
                .iter()
                .map(|model| model.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&["en", "hi"])[0], big);
        assert_eq!(ids(&["en"]), ["tinyasr-en", big]);
        assert!(ids(&["ja"]).is_empty());
    }
}
