//! Screenshots: take one, mark it up, and copy, save or pin it.

mod capture;
mod desk;
mod doc;
mod draw;
mod editor;
mod editor_view;
mod file;
pub mod history;
mod measure;
mod picker;
mod picture;
mod pin;
mod read;
mod scroll;
#[cfg(debug_assertions)]
pub mod preview;
pub mod settings;
mod thumb;
mod window_shot;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result};
use block2::RcBlock;
use chrono::{DateTime, Local};
use log::error;
use objc2_app_kit::{NSEvent, NSEventMask, NSWorkspace};

use crate::host::AppHandle;
use capture::{Screen, WindowInfo};
pub use file::About;
use picker::Choice;
use scroll::Way;
use settings::{Opens, ShotSettings, WindowBackground};
use window_shot::Back;

pub use capture::hide_from_pictures;
pub use picture::{Picture, Rect};

/// A capture and what is known about it.
#[derive(Clone)]
pub struct Shot {
    pub picture: Picture,
    pub about: About,
    pub taken: DateTime<Local>,
    /// What the person must know about it, shown wherever the picture is.
    pub note: Option<String>,
}

impl Shot {
    fn new(picture: Picture, about: About) -> Self {
        Self { picture, about, taken: Local::now(), note: None }
    }
}

/// What to capture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Area,
    Window,
    ActiveWindow,
    Screen,
    Repeat,
    Delayed,
    /// Copies what it says.
    Text,
    Scrolling(Way),
}

impl What {
    /// From the id of a shortcut or a menu item.
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "screenshot" => Self::Area,
            "screenshot_window" => Self::Window,
            "screenshot_active_window" => Self::ActiveWindow,
            "screenshot_screen" => Self::Screen,
            "screenshot_repeat" => Self::Repeat,
            "screenshot_delayed" => Self::Delayed,
            "screenshot_text" => Self::Text,
            "screenshot_scroll" => Self::Scrolling(Way::Down),
            "screenshot_scroll_up" => Self::Scrolling(Way::Up),
            "screenshot_scroll_hand" => Self::Scrolling(Way::ByHand),
            _ => return None,
        })
    }
}

/// Every shortcut: id, name, what it does.
pub const SHORTCUTS: [(&str, &str, &str); 10] = [
    ("screenshot", "Screenshot", "Freezes the screen, then you drag over an area. Space picks a window."),
    ("screenshot_window", "Select Window", ""),
    ("screenshot_active_window", "Active Window", ""),
    ("screenshot_screen", "Entire Screen", ""),
    ("screenshot_scroll", "Scrolling Capture", "Scrolls down and makes one tall picture."),
    ("screenshot_scroll_up", "Scroll Up", "The same, going up, for chats."),
    ("screenshot_scroll_hand", "Manual Scrolling", "You scroll, and Multitoad joins the parts."),
    ("screenshot_text", "Copy Text from Screen", "Also reads QR codes."),
    ("screenshot_repeat", "Repeat Last Area", ""),
    ("screenshot_delayed", "Capture After 3 Seconds", "Gives you time to open a menu first."),
];

/// The same list by kind, for the settings and the menu bar.
pub fn shortcut_groups() -> [(&'static str, &'static [(&'static str, &'static str, &'static str)]); 3] {
    [("Capture", &SHORTCUTS[..4]), ("Scrolling", &SHORTCUTS[4..7]), ("Other", &SHORTCUTS[7..])]
}

struct Shots {
    window: crate::ui::Handle,
    /// The last area, on screen `.0`, in points from its top left.
    last: Mutex<Option<(u32, Rect)>>,
}

/// Sets up the corner overlay. Call once, on the main thread, before the app runs.
pub fn connect(app: &AppHandle, window: crate::ui::Handle, thumb: rune::OverlayHandle<thumb::Thumb>) {
    app.manage(Shots { window, last: Mutex::new(None) });
    thumb::connect(thumb);
    let app = app.clone();
    let clicked = RcBlock::new(move |_| thumb::clicked_outside(&app));
    let any = NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown;
    // The monitor lives as long as the app.
    std::mem::forget(NSEvent::addGlobalMonitorForEventsMatchingMask_handler(any, &clicked));
}

pub use thumb::spec as overlay;

static BUSY: AtomicBool = AtomicBool::new(false);

struct Busy;

impl Busy {
    fn start() -> Option<Self> {
        (!BUSY.swap(true, Ordering::SeqCst)).then_some(Self)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// Takes a screenshot. Pressing the shortcut again while picking stops it.
pub fn take(app: &AppHandle, what: What) {
    // Read both: each stops its own work.
    if picker::cancel() | scroll::stop() {
        return;
    }
    let Some(busy) = Busy::start() else { return };
    let app = app.clone();
    std::thread::spawn(move || {
        let _busy = busy;
        if let Err(e) = capture(&app, what) {
            failed(&e);
        }
    });
}

fn failed(e: &anyhow::Error) {
    error!("Screenshot failed: {e:#}");
    show_waiting_editor();
    let message = e.to_string();
    let settings = message == capture::NOT_ALLOWED;
    if settings {
        // Puts Multitoad in the list in System Settings; the Mac asks only the first time.
        objc2_core_graphics::CGRequestScreenCaptureAccess();
    }
    thumb::say(message, settings);
}

/// Opens the place in System Settings where Screen Recording is allowed.
fn ask_permission() {
    let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(page).spawn() {
        error!("Could not open System Settings: {e}");
    }
}

fn capture(app: &AppHandle, what: What) -> Result<()> {
    let set = crate::settings::get_settings(app).shot;
    thumb::hide();
    match what {
        What::Screen => {
            let [x, y] = capture::pointer();
            let screens = capture::screens(false)?;
            let screen = screens
                .iter()
                .find(|s| s.frame.contains([x, y]))
                .or(screens.first())
                .context("No screen is on.")?;
            taken(app, screen.picture.clone(), about_front(), None);
        }
        What::ActiveWindow => {
            let front = front_window().context("No window is open.")?;
            window(app, &front, &set)?;
        }
        What::Repeat => {
            let last = *lock(&app.state::<Shots>().last);
            let (id, area) = last.context("Take an area first, then you can repeat it.")?;
            taken(app, capture::part(id, area)?, about_front(), None);
        }
        What::Delayed => {
            for left in (1..=3).rev() {
                thumb::say(format!("Screenshot in {left}"), false);
                std::thread::sleep(Duration::from_secs(1));
            }
            thumb::hide();
            pick(app, &set, what)?;
        }
        What::Area | What::Window | What::Text | What::Scrolling(_) => pick(app, &set, what)?,
    }
    Ok(())
}

/// Freezes the screens and lets the person choose; returns while they do.
fn pick(app: &AppHandle, set: &ShotSettings, what: What) -> Result<()> {
    let about = about_front();
    let windows = capture::windows();
    let screens = capture::screens(false)?;
    let done = app.clone();
    let lens = set.lens;
    picker::open(&app.state::<Shots>().window, screens, windows, lens, what == What::Window, move |choice, screens| {
        // Off the main thread: joining and writing a large picture takes a moment.
        std::thread::spawn(move || {
            if let Err(e) = chosen(&done, choice, &screens, about, what) {
                failed(&e);
            }
        });
    });
    Ok(())
}

fn chosen(app: &AppHandle, choice: Choice, screens: &[Screen], about: About, what: What) -> Result<()> {
    // A window picked for its text or to scroll is an area like any other.
    let choice = match (choice, what) {
        (Choice::Window(w), What::Text | What::Scrolling(_)) => Choice::Area(w.frame),
        (choice, _) => choice,
    };
    match choice {
        Choice::Cancelled => show_waiting_editor(),
        Choice::Window(picked) => {
            let set = crate::settings::get_settings(app).shot;
            window(app, &picked, &set)?;
        }
        Choice::Area(area) => {
            // Repeating works on one screen, so remember the one with most of the area.
            let size = |s: &&Screen| s.frame.overlap(&area).map_or(0.0, |r| r.w * r.h);
            let most = screens.iter().max_by(|a, b| size(a).total_cmp(&size(b)));
            let part = most.map(|s| (s, s.frame.overlap(&area).unwrap_or(area)));
            match what {
                What::Text => return copy_words(app, &capture::join(screens, area)?),
                What::Scrolling(way) => {
                    let (screen, part) = part.context("No screen is on.")?;
                    return scrolling(app, screen, part, way, about);
                }
                _ => {}
            }
            if let Some((s, part)) = part {
                *lock(&app.state::<Shots>().last) = Some((s.id, part.moved(-s.frame.x, -s.frame.y)));
            }
            taken(app, capture::join(screens, area)?, about, None);
        }
    }
    Ok(())
}

fn copy_words(app: &AppHandle, picture: &Picture) -> Result<()> {
    // The Mac prepares its reader the first time, which can take a minute.
    thumb::stay("Reading…");
    let join = crate::settings::get_settings(app).shot.join_lines;
    let words = read::text(&read::read(picture)?, join);
    if words.is_empty() {
        thumb::say("No text found there", false);
        return Ok(());
    }
    file::copy_text(&words)?;
    let mut start: String = words.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(48).collect();
    if start.len() < words.len() {
        start.push('…');
    }
    thumb::say(format!("Copied “{start}”"), false);
    Ok(())
}

fn scrolling(app: &AppHandle, screen: &Screen, area: Rect, way: Way, about: About) -> Result<()> {
    if way != Way::ByHand && !objc2_core_graphics::CGPreflightPostEventAccess() {
        anyhow::bail!("Allow Multitoad in System Settings > Accessibility, so it can scroll for you.");
    }
    let set = crate::settings::get_settings(app).shot;
    thumb::stay(if way == Way::ByHand { scroll::BY_HAND } else { "Scrolling. Esc stops and keeps the picture." });
    let local = area.moved(-screen.frame.x, -screen.frame.y);
    let result = scroll::take(screen.id, area, local, way, set.scroll_max as usize, set.scroll_speed);
    thumb::hide();
    let (picture, note) = result?;
    taken(app, picture, about, note);
    Ok(())
}

/// The editor that asked for one more picture. It is hidden while the person picks.
static WAITING: Mutex<Option<rune::AppHandle<editor::Editor>>> = Mutex::new(None);

fn add_capture(app: &AppHandle, editor: rune::AppHandle<editor::Editor>) {
    editor.hide();
    *lock(&WAITING) = Some(editor);
    let app = app.clone();
    std::thread::spawn(move || {
        // Until the window is gone from the screen.
        std::thread::sleep(Duration::from_millis(300));
        if BUSY.load(Ordering::SeqCst) {
            return show_waiting_editor();
        }
        take(&app, What::Area);
    });
}

fn show_waiting_editor() {
    if let Some(editor) = lock(&WAITING).take() {
        editor.open();
        editor.focus();
    }
}

fn window(app: &AppHandle, w: &WindowInfo, set: &ShotSettings) -> Result<()> {
    let own = capture::window(w.id)?;
    let back = match set.window_background {
        WindowBackground::Trimmed => None,
        WindowBackground::Transparent => Some(Back::Nothing),
        WindowBackground::Solid => Some(Back::Color(
            window_shot::parse_color(&set.window_color).unwrap_or([255; 4]),
        )),
        WindowBackground::Wallpaper => Some(match wallpaper(w.frame) {
            Ok(picture) => Back::Picture(picture),
            // A moving wallpaper may not be readable; the window still is.
            Err(e) => {
                log::warn!("No wallpaper behind the window: {e:#}");
                Back::Nothing
            }
        }),
    };
    let picture = match back {
        Some(back) => window_shot::on_background(&own, back)?,
        None => own,
    };
    let about = About { app: w.app.clone(), title: w.title.clone() };
    taken(app, picture, about, None);
    Ok(())
}

fn wallpaper(frame: Rect) -> Result<Picture> {
    let middle = [frame.x + frame.w / 2.0, frame.y + frame.h / 2.0];
    let displays = capture::displays();
    let (id, screen) = displays
        .iter()
        .find(|(_, s)| s.contains(middle))
        .or(displays.first())
        .context("No screen is on.")?;
    let part = window_shot::behind(frame, *screen);
    capture::wallpaper(*id, part.moved(-screen.x, -screen.y))
}

/// The front window of the app in use, passing over its small helper windows.
fn front_window() -> Option<WindowInfo> {
    let app = NSWorkspace::sharedWorkspace().frontmostApplication()?;
    let pid = app.processIdentifier();
    capture::windows()
        .into_iter()
        .find(|w| w.pid == pid && w.layer == 0 && w.frame.w >= 60.0 && w.frame.h >= 60.0)
}

fn about_front() -> About {
    front_window()
        .map(|w| About { app: w.app, title: w.title })
        .unwrap_or_default()
}

/// Shows, copies and saves a new picture, as the person chose. It is on screen first, and a
/// failure never loses it: with nowhere else to go, it opens in the editor.
fn taken(app: &AppHandle, picture: Picture, about: About, note: Option<String>) {
    let waiting = lock(&WAITING).take();
    if let Some(editor) = waiting {
        editor.update(move |s, _| {
            s.desk.put_picture(picture);
            s.warning = note;
        });
        editor.open();
        editor.focus();
        crate::ui::come_forward(&app.state::<Shots>().window);
        return;
    }
    let set = crate::settings::get_settings(app).shot;
    let shot = Shot { note, ..Shot::new(picture, about) };
    let small = set.show && set.area_opens == Opens::Thumbnail && thumb::show(app, shot.clone());
    if set.show && !small {
        open_editor(app, shot.clone());
    }
    let problem = |what: &str, e: anyhow::Error| {
        error!("{what} {e:#}");
        what.to_string()
    };
    let copied = set.copy.then(|| file::copy(&shot.picture).map_err(|e| problem(NOT_COPIED, e)));
    let saved = set.save.then(|| write(&set, &shot).map_err(|e| problem(NOT_SAVED, e)));
    if set.history {
        keep(app, doc::Doc::new(shot.picture.clone()), shot.about.clone(), shot.taken);
    }
    match outcome(set.show, copied.map(|r| r.map(drop)), saved.map(|r| r.map(drop))) {
        Outcome::Fine => {}
        Outcome::Say(words) => {
            // A partial picture matters more than where it went.
            let words = shot.note.unwrap_or(words.into());
            thumb::say(words, false);
        }
        Outcome::Warn(problem) => thumb::warn(problem),
        Outcome::Edit(problem) => open_editor(app, Shot { note: Some(problem), ..shot }),
    }
}

const NOT_COPIED: &str = "Couldn't copy the screenshot.";
const NOT_SAVED: &str = "Couldn't save the screenshot.";

#[derive(Debug, PartialEq)]
enum Outcome {
    Fine,
    Say(&'static str),
    /// The picture is safe, but part of what was asked didn't work.
    Warn(String),
    /// The picture is nowhere, so the editor must hold it.
    Edit(String),
}

/// What to tell the person after a capture. `None` means it wasn't asked for.
fn outcome(shown: bool, copied: Option<Result<(), String>>, saved: Option<Result<(), String>>) -> Outcome {
    let done = |r: &Option<Result<(), String>>| matches!(r, Some(Ok(())));
    let (has_copy, has_file) = (done(&copied), done(&saved));
    let problems: Vec<String> = [copied, saved].into_iter().flatten().filter_map(Result::err).collect();
    let problem = problems.join(" ");
    match (shown || has_copy || has_file, problem.is_empty()) {
        (false, true) => Outcome::Edit("Choose where your screenshots go in Settings > Screenshots.".into()),
        (false, false) => Outcome::Edit(format!("{problem} It's still here in the editor.")),
        (true, false) => Outcome::Warn(problem),
        (true, true) if shown => Outcome::Fine,
        (true, true) if has_file => Outcome::Say("Screenshot saved"),
        (true, true) => Outcome::Say("Screenshot copied"),
    }
}

/// Deletes what an earlier run left: half-written history and files made for dragging.
pub fn tidy(app: &AppHandle) {
    if let Ok(folder) = history::folder(app) {
        history::remove_parts(&folder);
    }
    thumb::remove_dragged(std::time::Duration::ZERO);
}

/// Puts a screenshot in history, in the background.
fn keep(app: &AppHandle, doc: doc::Doc, mut about: About, taken: DateTime<Local>) {
    // A window's title can say what someone was reading, so it stays only for names that use it.
    if !crate::settings::get_settings(app).shot.name.contains("%t") {
        about.title.clear();
    }
    let folder = history::folder(app);
    std::thread::spawn(move || {
        let entry = history::Entry { doc, about, taken };
        if let Err(e) = folder.and_then(|folder| history::save(&folder, &entry)) {
            error!("History: {e:#}");
        }
    });
}

fn write(set: &ShotSettings, shot: &Shot) -> Result<std::path::PathBuf> {
    let (bytes, ending) = file::encode(&shot.picture, set.format, set.plain_size)?;
    let name = file::name(&set.name, shot.taken, &shot.about);
    file::save(&set.folder(), &name, ending, &bytes)
}

/// Copies in the background. When it fails, the editor opens with the picture and the reason.
fn copy(app: &AppHandle, shot: &Shot) {
    let (app, shot) = (app.clone(), shot.clone());
    std::thread::spawn(move || match file::copy(&shot.picture) {
        Ok(()) => thumb::say("Copied", false),
        Err(e) => {
            error!("{NOT_COPIED} {e:#}");
            let note = Some(format!("{NOT_COPIED} You can still save it here."));
            open_editor(&app, Shot { note, ..shot });
        }
    });
}

fn save(app: &AppHandle, shot: &Shot) {
    let (app, shot) = (app.clone(), shot.clone());
    std::thread::spawn(move || match write(&crate::settings::get_settings(&app).shot, &shot) {
        Ok(path) => {
            let folder = path.parent().and_then(|p| p.file_name()).unwrap_or_default();
            thumb::say(format!("Saved in {}", folder.to_string_lossy()), false);
        }
        Err(e) => {
            error!("{NOT_SAVED} {e:#}");
            let note = Some(format!("{NOT_SAVED} {e}"));
            open_editor(&app, Shot { note, ..shot });
        }
    });
}

fn pin(app: &AppHandle, shot: &Shot) {
    pin::open(app, &app.state::<Shots>().window, shot.clone());
}

fn open_editor(app: &AppHandle, shot: Shot) {
    editor::open(app, &app.state::<Shots>().window, shot);
}

/// Opens a kept screenshot with its drawings.
pub fn open_kept(app: &AppHandle, entry: history::Entry) {
    editor::open_entry(app, &app.state::<Shots>().window, entry, None);
}

/// Opens a picture file in the editor.
pub fn edit_file(app: &AppHandle, path: &std::path::Path) -> Result<()> {
    let picture = editor::read(path)?;
    open_editor(app, Shot::new(picture, About::default()));
    Ok(())
}

/// Whether VoiceOver reads the screen.
fn voice_over() -> bool {
    NSWorkspace::sharedWorkspace().isVoiceOverEnabled()
}

pub use editor::any_open as editor_is_open;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub use file::{name as file_name, DEFAULT_NAME};
pub use thumb::shrink;

/// The picture with its drawings, as it would be saved.
pub fn flat(doc: &doc::Doc) -> Result<Picture> {
    draw::export(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screenshot_always_ends_up_somewhere() {
        let bad = |why: &str| Some(Err(why.to_string()));
        assert_eq!(outcome(true, Some(Ok(())), None), Outcome::Fine);
        assert_eq!(outcome(false, Some(Ok(())), None), Outcome::Say("Screenshot copied"));
        assert_eq!(outcome(false, bad("No copy."), Some(Ok(()))), Outcome::Warn("No copy.".into()));
        assert_eq!(outcome(true, bad("No copy."), bad("No file.")), Outcome::Warn("No copy. No file.".into()));
        assert!(matches!(outcome(false, bad("No copy."), None), Outcome::Edit(_)));
        assert!(matches!(outcome(false, None, None), Outcome::Edit(_)));
    }
}
