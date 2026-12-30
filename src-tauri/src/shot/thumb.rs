//! The small picture in the corner after a capture, and short messages.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use rune::{
    col, el, icon, row, text, Align, Color, Cursor, Cx, DisplayTarget, DragItem, DragOutcome, El,
    Icon, OverlayHandle, OverlayInput, OverlayLevel, OverlayOptions, OverlaySpec, Pixels,
    ScreenEdge, TextStyle,
};

use super::settings::Hides;
use super::Shot;
use crate::host::AppHandle;
use crate::ui::theme;

const ROOM: (f32, f32) = (300.0, 300.0);
const BIGGEST: (f32, f32) = (240.0, 160.0);
const FADE: Duration = Duration::from_millis(160);
/// #1c1c1f; these fields are linear light.
const INK: Color = Color { r: 0.0116, g: 0.0116, b: 0.0137, a: 0.97 };
const EDGE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.22 };

pub struct Thumb {
    read_aloud: bool,
    app: AppHandle,
    shown: Option<Card>,
    message: Option<Message>,
    over: bool,
    dragging: bool,
}

struct Card {
    shot: Shot,
    small: Pixels,
    size: (f32, f32),
}

struct Message {
    text: String,
    /// Opens the Screen Recording settings.
    settings: bool,
}

static HANDLE: OnceLock<OverlayHandle<Thumb>> = OnceLock::new();
/// Bumped for each thing shown, so the timer of an earlier one can't hide it.
static TURN: AtomicU64 = AtomicU64::new(0);

/// Makes the hidden corner overlay. Call once, before the app runs.
pub fn spec(app: AppHandle) -> (OverlaySpec<Thumb>, Thumb) {
    let spec = OverlaySpec::new("shot", ROOM, view)
        .edge(ScreenEdge::Bottom)
        .align(Align::End)
        .margin(16.0)
        .inset(16.0)
        .options(OverlayOptions {
            display: DisplayTarget::UnderPointer,
            level: OverlayLevel::AboveStatus,
            input: OverlayInput::Regions,
            ..OverlayOptions::default()
        });
    let thumb = Thumb {
        app,
        shown: None,
        message: None,
        read_aloud: false,
        over: false,
        dragging: false,
    };
    (spec, thumb)
}

pub fn connect(handle: OverlayHandle<Thumb>) {
    let id = handle.clone();
    super::capture::hide_from_pictures(move || id.window_number());
    let _ = HANDLE.set(handle);
}

/// Whether it could show the picture. One with a note stays until the person closes it.
pub fn show(app: &AppHandle, shot: Shot) -> bool {
    let Some(handle) = HANDLE.get() else { return false };
    let Ok((small, size)) = shrink(&shot.picture, BIGGEST) else { return false };
    // Someone listening to the screen needs more than six seconds, and buttons that don't hide.
    let read_aloud = super::voice_over();
    let stays = shot.note.is_some() || read_aloud;
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    handle.set_display(DisplayTarget::UnderPointer);
    handle.update(move |s, _| {
        s.shown = Some(Card { shot, small, size });
        s.message = None;
        s.read_aloud = read_aloud;
    });
    handle.fade_in(FADE);
    if !stays && crate::settings::get_settings(app).shot.thumbnail_hides == Hides::Soon {
        hide_after(Duration::from_secs(6), turn);
    }
    true
}

/// Puts a problem on the picture in the corner and keeps it there, or says it when there is none.
pub fn warn(problem: String) {
    let Some(handle) = HANDLE.get() else { return };
    handle.update(move |s, _| match &mut s.shown {
        Some(card) => {
            TURN.fetch_add(1, Ordering::SeqCst);
            card.shot.note = Some(match card.shot.note.take() {
                Some(note) => format!("{note} {problem}"),
                None => problem,
            });
        }
        None => say(problem, false),
    });
}

/// Shows a short message. `settings` adds a button to the Screen Recording settings.
pub fn say(message: impl Into<String>, settings: bool) {
    let message = Message { text: message.into(), settings };
    let long = settings || message.text.len() > 60;
    if let Some(turn) = put(message) {
        hide_after(Duration::from_secs(if long { 8 } else { 2 }), turn);
    }
}

/// Shows a message until the next one, or until [`hide`].
pub fn stay(message: impl Into<String>) {
    put(Message { text: message.into(), settings: false });
}

fn put(message: Message) -> Option<u64> {
    let handle = HANDLE.get()?;
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    handle.set_display(DisplayTarget::UnderPointer);
    handle.update(move |s, _| {
        s.shown = None;
        s.message = Some(message);
    });
    handle.fade_in(FADE);
    Some(turn)
}

pub fn hide() {
    let turn = TURN.fetch_add(1, Ordering::SeqCst) + 1;
    let Some(handle) = HANDLE.get() else { return };
    handle.fade_out(FADE);
    // Frees the picture once it is no longer seen, unless something newer is shown by then.
    std::thread::spawn(move || {
        std::thread::sleep(FADE * 2);
        handle.update(move |s, _| {
            if TURN.load(Ordering::SeqCst) == turn {
                (s.shown, s.message, s.over) = (None, None, false);
            }
        });
    });
}

fn hide_after(wait: Duration, turn: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(wait);
        if TURN.load(Ordering::SeqCst) != turn {
            return;
        }
        let Some(handle) = HANDLE.get() else { return };
        handle.update(move |s, _| {
            // Never take it away from under the pointer.
            if s.over || s.dragging {
                hide_after(Duration::from_secs(2), turn);
            } else {
                hide();
            }
        });
    });
}

/// A click in another app, when the person chose that this hides the thumbnail.
pub fn clicked_outside(app: &AppHandle) {
    if crate::settings::get_settings(app).shot.thumbnail_hides == Hides::Never {
        return;
    }
    if let Some(handle) = HANDLE.get() {
        handle.update(|s, _| {
            let plain = s.shown.as_ref().is_some_and(|card| card.shot.note.is_none());
            if plain && !s.over && !s.dragging {
                hide();
            }
        });
    }
}

/// At most this many points, sharp enough for a 2x screen.
pub fn shrink(p: &super::Picture, most: (f32, f32)) -> anyhow::Result<(Pixels, (f32, f32))> {
    let (w, h) = (p.width as f32 / p.scale, p.height as f32 / p.scale);
    let by = (most.0 / w).min(most.1 / h).min(1.0);
    let size = ((w * by).max(1.0), (h * by).max(1.0));
    let to = |v: f32| ((v * 2.0).round() as u32).max(1);
    let small = p.resized(to(size.0), to(size.1), 2.0)?;
    Ok((Pixels::from_shared(small.width, small.height, small.rgba), size))
}

pub fn view(s: &Thumb, _: &mut Cx<Thumb>) -> El {
    let content = match (&s.message, &s.shown) {
        (Some(message), _) => words(message),
        (_, Some(card)) => picture(s, card),
        _ => el(),
    };
    col().size(ROOM.0, ROOM.1).justify_end().items_end().child(content)
}

fn words(message: &Message) -> El {
    let mut line = row()
        .items_center()
        .gap(10.0)
        .px(14.0)
        .py(10.0)
        .radius(10.0)
        .fill(INK)
        .border(1.0, EDGE)
        .role("status")
        .child(
            text(message.text.clone())
                .font(TextStyle::new(13.0, 500.0))
                .color(Color::WHITE)
                .wrap()
                .shrink(),
        );
    if message.settings {
        line = line.hit().child(
            el().role("button")
                .label("Open Settings")
                .px(10.0)
                .py(5.0)
                .radius(6.0)
                .fill(EDGE)
                .hover(Color { a: 0.32, ..EDGE })
                .cursor(Cursor::Pointer)
                .on_press(|_: &mut Thumb| {
                    super::ask_permission();
                    hide();
                })
                .child(
                    text("Open Settings")
                        .font(TextStyle::new(12.0, 600.0))
                        .color(Color::WHITE)
                        .single_line(),
                ),
        );
    }
    line.max_w(ROOM.0)
}

fn picture(s: &Thumb, card: &Card) -> El {
    let (w, h) = card.size;
    // Small pictures still need room for the buttons.
    let (bw, bh) = (w.max(176.0), h.max(64.0));
    let mut frame = el()
        .key("thumbnail")
        .role("button")
        .label("Open in Editor")
        .size(bw, bh)
        .center()
        .radius(10.0)
        .clip_rounded(10.0)
        .fill(INK)
        .border(1.0, EDGE)
        .hit()
        .cursor(Cursor::Pointer)
        .opacity(if s.dragging { 0.4 } else { 1.0 })
        .child(el().size(w, h).pixels(&card.small))
        .on_hover_change(|s: &mut Thumb, over, _| s.over = over)
        .on_press(|s: &mut Thumb| {
            if let Some(card) = s.shown.take() {
                hide();
                super::open_editor(&s.app, card.shot);
            }
        })
        .drag_out(|s: &Thumb| {
            let path = drag_file(&s.app, &s.shown.as_ref()?.shot)?;
            Some(DragItem::new().file(path))
        })
        .on_drag_start(|s: &mut Thumb, _| s.dragging = true)
        .on_drag_end(|s: &mut Thumb, outcome, _| {
            s.dragging = false;
            if outcome != DragOutcome::Cancelled {
                hide();
            }
        });
    if (s.over || s.read_aloud) && !s.dragging {
        let tools = row()
            .gap(6.0)
            .padding(6.0)
            .radius(9.0)
            .fill(INK)
            .child(tool(&theme::COPY, "Copy Screenshot", |s, shot| super::copy(&s.app, shot)))
            .child(tool(&theme::SAVE, "Save Screenshot", |s, shot| super::save(&s.app, shot)))
            .child(tool(&theme::PIN, "Pin Screenshot", |s, shot| super::pin(&s.app, shot)))
            .child(tool(&theme::CLOSE, "Dismiss Screenshot", |_, _| {}));
        frame = frame.child(col().absolute(0.0, 0.0).size(bw, bh).center().child(tools));
    }
    let Some(note) = &card.shot.note else { return frame };
    let note = Message { text: note.clone(), settings: false };
    col().gap(8.0).items_end().child(words(&note)).child(frame)
}

fn tool(shape: &'static Icon, name: &'static str, act: fn(&Thumb, &Shot)) -> El {
    el().key(name)
        .role("button")
        .label(name)
        .help(name)
        .size(30.0, 30.0)
        .center()
        .radius(6.0)
        .hover(EDGE)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut Thumb| {
            hide();
            if let Some(card) = s.shown.take() {
                act(s, &card.shot);
            }
        })
        .child(icon(shape, 16.0).color(Color::WHITE))
}

fn dragged() -> PathBuf {
    std::env::temp_dir().join("multitoad-drag")
}

/// Deletes the files made for dragging that are at least this old.
pub fn remove_dragged(age: std::time::Duration) {
    for entry in std::fs::read_dir(dragged()).into_iter().flatten().flatten() {
        let made = entry.metadata().and_then(|about| about.modified());
        if made.is_ok_and(|made| made.elapsed().unwrap_or_default() >= age) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The file another app gets. It has the name saving would give it.
pub fn drag_file(app: &AppHandle, shot: &Shot) -> Option<PathBuf> {
    let set = crate::settings::get_settings(app).shot;
    // An app that is still reading the last one gets time to finish.
    remove_dragged(std::time::Duration::from_secs(600));
    let folder = dragged();
    let (bytes, ending) = super::file::encode(&shot.picture, set.format, set.plain_size).ok()?;
    let name = super::file::name(&set.name, shot.taken, &shot.about);
    super::file::save(&folder, &name, ending, &bytes)
        .inspect_err(|e| log::error!("No file to drag: {e:#}"))
        .ok()
}


#[cfg(debug_assertions)]
pub const SCENES: &[(&str, fn(&mut Thumb))] = &[
    ("thumb", |s| made_up(s, 1.0)),
    ("thumb-over", |s| {
        made_up(s, 1.0);
        s.over = true;
    }),
    ("thumb-tiny", |s| {
        made_up(s, 0.02);
        s.over = true;
    }),
    ("thumb-note", |s| {
        made_up(s, 1.0);
        s.shown.as_mut().unwrap().shot.note = Some(super::scroll::CHANGED.into());
    }),
    ("said", |s| s.message = Some(Message { text: "Copied".into(), settings: false })),
    ("said-allow", |s| {
        let text = super::capture::NOT_ALLOWED.into();
        s.message = Some(Message { text, settings: true });
    }),
];

#[cfg(debug_assertions)]
fn made_up(s: &mut Thumb, part: f64) {
    let picture = super::preview::picture();
    let picture = picture.crop(picture.bounds().scaled(part)).unwrap();
    let shot = Shot::new(picture, Default::default());
    let (small, size) = shrink(&shot.picture, BIGGEST).unwrap();
    s.shown = Some(Card { shot, small, size });
}
