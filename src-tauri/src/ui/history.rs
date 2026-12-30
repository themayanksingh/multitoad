//! What was said before: read it, copy it, hear it, or transcribe it again.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rune::{col, el, row, text, El, FileDialogOptions};
use rune_kit::ButtonVariant;

use super::theme;
use super::window::{stored, Confirm, Ui, Window};
use crate::commands::history as engine;
use crate::managers::history::{HistoryEntry, HistoryManager, HistoryUpdatePayload};
use crate::managers::transcription_jobs::TranscriptionJobStatus;

const PAGE: usize = 50;
/// What the file picker offers. Dropped files of any type are still tried.
const MEDIA: &[&str] = &[
    "mp3", "m4a", "aac", "wav", "flac", "ogg", "oga", "opus", "aif", "aiff", "mp4", "m4v", "mov",
    "webm",
];

/// The recording being played. Dropping it stops the sound.
pub struct Playing {
    id: i64,
    stop: Arc<AtomicBool>,
}

impl Drop for Playing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn fetch(s: &Window, cursor: Option<i64>) {
    s.task(
        move |app| async move {
            engine::get_history_entries(app.clone(), app.state(), cursor, Some(PAGE)).await
        },
        move |s, result| match result {
            Ok(found) => {
                s.history_more = found.has_more;
                let entries = s.history.get_or_insert_default();
                if cursor.is_none() {
                    entries.clear();
                }
                // An entry may have arrived as an update in the meantime.
                for entry in found.entries {
                    if !entries.iter().any(|known| known.id == entry.id) {
                        entries.push(entry);
                    }
                }
            }
            Err(error) => {
                s.history.get_or_insert_default();
                s.message = Some(error);
            }
        },
    );
}

pub fn load(s: &mut Window) {
    fetch(s, None);
    #[cfg(target_os = "macos")]
    kept::load(s);
}

pub fn on_update(s: &mut Window, update: HistoryUpdatePayload) {
    let Some(entries) = &mut s.history else {
        return;
    };
    match update {
        HistoryUpdatePayload::Added { entry } => {
            entries.retain(|known| known.id != entry.id);
            entries.insert(0, entry);
        }
        HistoryUpdatePayload::Updated { entry } => {
            if let Some(known) = entries.iter_mut().find(|known| known.id == entry.id) {
                *known = entry;
            }
        }
        HistoryUpdatePayload::Deleted { id } => {
            entries.retain(|known| known.id != id);
            s.jobs.remove(&id);
            if s.playing.as_ref().is_some_and(|playing| playing.id == id) {
                s.playing = None;
            }
        }
        HistoryUpdatePayload::Toggled { id } => {
            if let Some(known) = entries.iter_mut().find(|known| known.id == id) {
                known.saved = !known.saved;
            }
        }
    }
}

fn play(s: &mut Window, id: i64, file: &str) {
    let was = s.playing.take().map(|playing| playing.id);
    if was == Some(id) {
        return;
    }
    let path = s.app.state::<Arc<HistoryManager>>().get_audio_file_path(file);
    let stop = Arc::new(AtomicBool::new(false));
    s.playing = Some(Playing {
        id,
        stop: stop.clone(),
    });
    let playing = stop.clone();
    s.task(
        |app| async move {
            crate::host::async_runtime::spawn_blocking(move || {
                crate::audio_feedback::play_recording(&app, &path, &playing)
            })
            .await
            .map_err(|e| e.to_string())
            .and_then(|result| result)
        },
        move |s, result| {
            // Another recording may be playing by now.
            if s.playing.as_ref().is_some_and(|p| Arc::ptr_eq(&p.stop, &stop)) {
                s.playing = None;
            }
            if let Err(error) = result {
                s.message = Some(format!("Couldn't play the recording: {error}"));
            }
        },
    );
}

/// Adds audio or video files to History, one at a time.
pub fn transcribe_files(s: &mut Window, paths: &[PathBuf]) {
    if paths.is_empty() || s.reading_file {
        return;
    }
    s.reading_file = true;
    let paths = paths.to_vec();
    s.task(
        |app| async move {
            let mut unread = Vec::new();
            for path in paths {
                let name = Path::new(&path)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let path = path.to_string_lossy().into_owned();
                if let Err(error) = engine::transcribe_file(app.state(), path).await {
                    log::warn!("Could not read a dropped file: {error}");
                    unread.push(name);
                }
            }
            unread
        },
        |s, unread| {
            s.reading_file = false;
            if !unread.is_empty() {
                s.message = Some(format!("Couldn't read audio from {}.", unread.join(", ")));
            }
        },
    );
}

fn when(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%-d %b %Y, %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

fn final_text(entry: &HistoryEntry) -> &str {
    entry
        .post_processed_text
        .as_deref()
        .filter(|text| !text.is_empty())
        .unwrap_or(&entry.transcription_text)
}

fn entry(ui: &Ui, entry: &HistoryEntry) -> El {
    let c = &ui.k.c;
    let id = entry.id;
    let words = final_text(entry).trim();
    let job = ui.s.jobs.get(&id);
    let busy = matches!(
        job,
        Some(TranscriptionJobStatus::Queued | TranscriptionJobStatus::Running { .. })
    );
    let status = match job {
        Some(TranscriptionJobStatus::Queued) => Some("Waiting to transcribe".to_string()),
        Some(TranscriptionJobStatus::Running { percent }) => {
            Some(format!("Transcribing, {percent}%"))
        }
        Some(TranscriptionJobStatus::Failed { error }) => {
            Some(format!("Couldn't transcribe it. Press the arrow to try again. {error}"))
        }
        _ => None,
    };
    let playing = ui.s.playing.as_ref().is_some_and(|playing| playing.id == id);
    let file = entry.file_name.clone();
    let mut buttons = row().gap(2.0).center_y().child(ui.icon_button(
        if playing { &theme::STOP } else { &theme::PLAY },
        if playing { "Stop" } else { "Play recording" },
        move |s, _| play(s, id, &file),
    ));
    if !words.is_empty() {
        let copied = words.to_string();
        buttons = buttons.child(ui.icon_button(&theme::COPY, "Copy", move |_, tx| {
            tx.copy(copied.clone());
        }));
    }
    let star = ui.icon_button(
        if entry.saved { &theme::STARRED } else { &theme::STAR },
        if entry.saved { "Stop keeping" } else { "Always keep" },
        move |s, _| {
            s.task(
                |app| async move {
                    engine::toggle_history_entry_saved(app.clone(), app.state(), id).await
                },
                |s, result| s.done(result),
            );
        },
    );
    let again = if busy {
        ui.icon_button(&theme::CLOSE, "Cancel transcription", move |s, _| {
            engine::cancel_history_entry_transcription(s.app.state(), id);
        })
    } else {
        ui.icon_button(&theme::RETRY, "Transcribe again", move |s, _| {
            engine::retry_history_entry_transcription(s.app.state(), id);
        })
    };
    let delete = ui.icon_button(&theme::TRASH, "Delete", move |s, _| {
        s.confirm = Some(Confirm {
            title: "Delete this entry?".to_string(),
            body: "Its text and recording are deleted. You can't undo this.".to_string(),
            action: "Delete",
            run: std::rc::Rc::new(move |s| {
                s.task(
                    |app| async move {
                        engine::delete_history_entry(app.clone(), app.state(), app.state(), id)
                            .await
                    },
                    |s, result| s.done(result),
                );
            }),
        });
    });
    let mut label = when(entry.timestamp);
    if let Some(source) = &entry.source_name {
        label = format!("{source} · {label}");
    }
    let body = if words.is_empty() {
        text(if busy { "" } else { "No text. Press the arrow to transcribe it." })
            .color(c.text_faint)
    } else {
        text(words.to_string()).color(c.text_base).selectable(true)
    };
    col()
        .key(format!("entry-{id}"))
        .w_full()
        .px(14.0)
        .py(10.0)
        .gap(4.0)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    text(label)
                        .font(ui.k.ty.small)
                        .color(c.text_muted)
                        .truncate()
                        .grow(1.0)
                        .shrink(),
                )
                .child(buttons.child(star).child(again).child(delete)),
        )
        .children((!words.is_empty() || !busy).then(|| body.font(ui.k.ty.body).wrap().w_full()))
        .children(status.map(|status| ui.note(status)))
}

/// How long things stay, and where they are.
fn storage(ui: &mut Ui) -> Vec<El> {
    use crate::settings::RecordingRetentionPeriod::PreserveLimit;
    let set = &ui.s.settings;
    let limit = set.history_limit;
    let kept = match set.recording_retention_period {
        PreserveLimit => limit.to_string(),
        ref period => stored(period),
    };
    let mut counts = vec![0, 5, 50, 500];
    if !counts.contains(&limit) {
        counts.push(limit);
        counts.sort();
    }
    let options = counts
        .iter()
        .map(|count| (count.to_string(), if *count == 0 { "Don't keep".into() } else { format!("Last {count}") }))
        .chain([("days3", "3 days"), ("weeks2", "2 weeks"), ("months3", "3 months"), ("never", "Until I delete it")]
            .map(|(id, label)| (id.to_string(), label.to_string())))
        .collect();
    vec![
        ui.choice_with(
            "Keep dictation history",
            "Text and recordings stay on this Mac. Entries with a star are always kept.",
            &kept,
            options,
            |s, id| {
                let id = id.to_string();
                if id == "never" || s.history.as_ref().is_some_and(|entries| entries.is_empty()) {
                    return keep_for(s, id);
                }
                s.confirm = Some(Confirm {
                    title: "Change how long history is kept?".into(),
                    body: "Entries past the new limit are deleted now. Entries with a star stay. You can't undo this.".into(),
                    action: "Change",
                    run: std::rc::Rc::new(move |s| keep_for(s, id.clone())),
                });
            },
        ),
        row().w_full().px(6.0).py(6.0).child(ui.button_as("Delete All Dictation…", ButtonVariant::Ghost, |s, _| {
            s.confirm = Some(Confirm {
                title: "Delete all dictation?".into(),
                body: "Text, recordings and transcribed files without a star are deleted from this Mac. You can't undo this.".into(),
                action: "Delete",
                run: std::rc::Rc::new(|s| {
                    s.playing = None;
                    let running = s.jobs.keys().copied().collect();
                    s.task(
                        move |app| async move { engine::delete_all_history(app.state(), app.state(), running).await },
                        |s, result| {
                            s.done(result);
                            load(s);
                        },
                    );
                }),
            });
        })),
        ui.row(
            "Your data",
            "Settings, history, recordings and speech models.",
            ui.button("Open Data Folder", |s, _| {
                let result = crate::commands::open_app_data_dir(s.app.clone());
                s.done(result);
            }),
        ),
    ]
}

/// `kept` is a number of entries, or how the settings write a time.
fn keep_for(s: &mut Window, kept: String) {
    s.task(
        move |app| async move {
            // The limit first, so the old one never deletes on the way to a higher one.
            let period = match kept.parse() {
                Ok(limit) => {
                    engine::update_history_limit(app.clone(), app.state(), limit).await?;
                    "preserve_limit".to_string()
                }
                Err(_) => kept,
            };
            engine::update_recording_retention_period(app.clone(), app.state(), period).await
        },
        |s, result| s.done(result),
    );
}

/// Draws only the rows in view; a long history has thousands of words.
fn list(ui: &Ui, count: usize, high: f32, key: fn(&Window, usize) -> String, build: fn(&Ui, usize) -> El) -> El {
    let (k, dark) = (ui.k, ui.dark);
    let c = &k.c;
    let rows = col().w_full().virtual_rows::<Window>(
        count,
        high,
        move |s, i| key(s, i).into(),
        move |s, i| {
            let ui = Ui { s, k, dark, layer: Vec::new() };
            let line = if i == 0 { 0.0 } else { 1.0 };
            el().w_full().border_sides([line, 0.0, 0.0, 0.0], k.c.border_muted).child(build(&ui, i))
        },
    );
    el().w_full().radius(10.0).fill(c.layer_01).border(1.0, c.border_muted).child(rows)
}

pub fn view(ui: &mut Ui) -> El {
    let page = col().w_full().gap(16.0).child(ui.header("History", "", None));
    #[cfg(target_os = "macos")]
    {
        let tabs = rune_kit::SegmentedControl::new(&["Dictation", "Screenshots"], Some(usize::from(ui.s.shots.open)))
            .as_tabs()
            .fit()
            .label("What to show")
            .on_pick(|s: &mut Window, picked, _| {
                s.shots.open = picked == 1;
                kept::load(s);
            })
            .build(ui.k);
        let page = page.child(row().w_full().child(tabs));
        if ui.s.shots.open {
            return page.child(kept::view(ui));
        }
        page.child(dictation(ui))
    }
    #[cfg(not(target_os = "macos"))]
    page.child(dictation(ui))
}

fn dictation(ui: &mut Ui) -> El {
    let s = ui.s;
    let add = ui.button(
        if s.reading_file { "Reading file…" } else { "Transcribe a File…" },
        |_, tx| {
            let options = FileDialogOptions {
                title: "Choose audio or video".to_string(),
                ..Default::default()
            }
            .filter("Audio and video", MEDIA);
            tx.open_file(options, |s: &mut Window, result, _| {
                match result {
                    Ok(Some(path)) => transcribe_files(s, &[path]),
                    Ok(None) => {}
                    Err(error) => s.message = Some(error.to_string()),
                }
            });
        },
    );
    let folder = ui.button_as("Open Recordings", ButtonVariant::Ghost, |s, _| {
        let result = crate::commands::open_recordings_folder(s.app.clone());
        s.done(result);
    });
    let mut page = col()
        .w_full()
        .gap(16.0)
        .on_drop_files(|s: &mut Window, paths: &[PathBuf], _| transcribe_files(s, paths))
        .child(row().w_full().gap(8.0).center_y().child(add).child(folder))
        .child(ui.disclosure("history-storage", "Storage", storage));
    page = match &s.history {
        None => page.child(ui.note("Loading history…")),
        Some(entries) if entries.is_empty() => page.child(ui.note(
            "What you say shows up here. You can also drop an audio or video file on this page.",
        )),
        Some(entries) => page.child(list(
            ui,
            entries.len(),
            96.0,
            |s, i| s.history.as_ref().and_then(|all| all.get(i)).map_or(String::new(), |found| found.id.to_string()),
            |ui, i| ui.s.history.as_ref().and_then(|all| all.get(i)).map_or(el(), |found| entry(ui, found)),
        )),
    };
    if s.history_more {
        page = page.child(ui.button("Show More", |s, _| {
            let last = s.history.as_ref().and_then(|entries| entries.last());
            fetch(s, last.map(|entry| entry.id));
        }));
    }
    page
}

#[cfg(target_os = "macos")]
pub use kept::Kept;

/// The screenshots that are kept.
#[cfg(target_os = "macos")]
mod kept {
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use rune::{col, el, row, text, El, Pixels};

    use super::super::window::{Page, Ui, Window};
    use crate::shot::{self, history};

    const SMALL: (f32, f32) = (104.0, 64.0);

    /// A file, and when it last changed: drawing on a kept picture changes it.
    type File = (PathBuf, SystemTime);

    #[derive(Default)]
    pub struct Kept {
        /// Whether History shows these.
        pub open: bool,
        /// Newest first. `None` until the folder was read.
        files: Option<Vec<File>>,
        /// `None` for a file that can't be read.
        seen: HashMap<File, Option<Small>>,
        reading: bool,
    }

    pub struct Small {
        pixels: Pixels,
        size: (f32, f32),
        name: String,
        about: String,
    }

    fn look(file: &std::path::Path) -> anyhow::Result<Small> {
        let entry = history::read(file)?;
        let picture = shot::flat(&entry.doc)?;
        let (pixels, size) = shot::shrink(&picture, SMALL)?;
        let one = picture.scale;
        Ok(Small {
            pixels,
            size,
            name: if entry.about.app.is_empty() { "Screenshot".into() } else { entry.about.app },
            about: format!(
                "{} · {:.0} × {:.0}",
                entry.taken.format("%-d %b %Y, %H:%M"),
                picture.width as f32 / one,
                picture.height as f32 / one
            ),
        })
    }

    async fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        crate::host::async_runtime::spawn_blocking(work).await.ok()
    }

    pub fn load(s: &mut Window) {
        if !s.shots.open {
            return;
        }
        s.task(
            |app| aside(move || history::folder(&app).map(|folder| history::newest(&folder)).unwrap_or_default()),
            |s, files| {
                let files = files.unwrap_or_default();
                s.shots.seen.retain(|file, _| files.contains(file));
                s.shots.files = Some(files);
                next(s);
            },
        );
    }

    /// Reads the small pictures one at a time, for as long as they are looked at.
    fn next(s: &mut Window) {
        let kept = &s.shots;
        if kept.reading || !kept.open || s.page != Page::History {
            return;
        }
        let Some(file) = kept.files.iter().flatten().find(|file| !kept.seen.contains_key(*file)).cloned() else { return };
        s.shots.reading = true;
        let path = file.0.clone();
        s.task(
            |_| aside(move || look(&path).inspect_err(|e| log::warn!("A kept screenshot can't be read: {e:#}")).ok()),
            move |s, small| {
                s.shots.reading = false;
                s.shots.seen.insert(file, small.flatten());
                next(s);
            },
        );
    }

    pub fn view(ui: &Ui) -> El {
        match &ui.s.shots.files {
            None => ui.note("Loading screenshots…"),
            Some(files) if files.is_empty() => ui.note(if ui.s.settings.shot.history {
                "Your last 50 screenshots show up here."
            } else {
                "Screenshot history is off. Turn it on in Screenshots."
            }),
            Some(files) => super::list(ui, files.len(), 86.0, key, line),
        }
    }

    fn key(s: &Window, i: usize) -> String {
        let file = s.shots.files.as_ref().and_then(|files| files.get(i));
        file.map_or(String::new(), |(path, _)| path.to_string_lossy().into_owned())
    }

    fn line(ui: &Ui, i: usize) -> El {
        let Some(file) = ui.s.shots.files.as_ref().and_then(|files| files.get(i)) else { return el() };
        let c = &ui.k.c;
        let small = ui.s.shots.seen.get(file);
        let (name, about) = match small {
            Some(Some(small)) => (small.name.as_str(), small.about.as_str()),
            Some(None) => ("Screenshot", "This one is damaged and can't be opened."),
            None => ("Screenshot", "Loading…"),
        };
        let picture = small.and_then(|small| small.as_ref()).map(|small| {
            el().size(small.size.0, small.size.1).radius(4.0).clip_rounded(4.0).pixels(&small.pixels)
        });
        let words = col()
            .grow(1.0)
            .shrink()
            .gap(2.0)
            .child(text(name.to_string()).font(ui.k.ty.ui).color(c.text_base).truncate())
            .child(ui.note(about));
        let path = file.0.clone();
        let open = matches!(small, Some(Some(_))).then(|| {
            ui.button("Open", move |s, _| {
                let path = path.clone();
                s.task(
                    |_| aside(move || history::read(&path).ok()),
                    |s, entry| match entry.flatten() {
                        Some(entry) => shot::open_kept(&s.app, entry),
                        None => s.message = Some("This screenshot can't be opened. Its file is damaged or gone.".into()),
                    },
                );
            })
        });
        row()
            .w_full()
            .px(14.0)
            .py(10.0)
            .gap(14.0)
            .center_y()
            .child(el().size(SMALL.0, SMALL.1).center().radius(4.0).fill(c.layer_02).children(picture))
            .child(words)
            .children(open)
    }
}
