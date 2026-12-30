//! The editor window: what it holds and what its commands do.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Mutex;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use objc2_app_kit::NSPasteboard;
use rune::{App, AppSpec, Chrome, FileDialogOptions, KeyEvent, Pixels, TextEdit, Tx, WindowSpec};

use super::desk::{Answer, Command, Desk, Tool};
use super::doc::{Backdrop, Doc, Hide, Kind, Mark};
use super::file::About;
use super::settings::ShotSettings;
use super::history::Entry;
use super::{capture, draw, history, read, editor_view, file, lock, measure, Picture, Rect, Shot};
use crate::host::AppHandle;

/// Above and below the canvas.
pub const TOP: f32 = 48.0;
pub const BOTTOM: f32 = 30.0;
/// The style bar floats over this much of the canvas.
const HEAD: f64 = 40.0;

pub struct Editor {
    pub app: AppHandle,
    me: Option<rune::AppHandle<Editor>>,
    pub desk: Desk,
    pub about: About,
    pub taken: DateTime<Local>,
    pub set: ShotSettings,
    pub note: Option<(String, u64)>,
    notes: u64,
    /// Came with the picture, and stays until the person closes it.
    pub warning: Option<String>,
    pub panel: Option<Panel>,
    pub fields: HashMap<&'static str, TextEdit>,
    pub layers: RefCell<Layers>,
    /// Where a right-button drag began, to tell a click from a drag.
    pub second: Option<[f64; 2]>,
    /// The words found under each "text only" blur, and the area they were looked for in.
    words: HashMap<u64, (Rect, Vec<Rect>)>,
    /// As it is in history.
    kept: Doc,
    /// Bumped for each look at another kept screenshot, so an older answer is dropped.
    looking: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    Size,
    Backdrop,
    Color,
}

/// The pixels on screen, kept until what they show changes.
#[derive(Default)]
pub struct Layers {
    base: Option<(Picture, Vec<(Rect, Pixels)>)>,
    marks: HashMap<u64, Layer>,
    dark: Option<(Vec<Mark>, Rect, f64, Pixels)>,
    back: Option<(Backdrop, Rect, Pixels)>,
}

struct Layer {
    mark: Mark,
    frame: Rect,
    /// For drawings that show what is under them.
    below: Option<(Picture, Vec<Mark>)>,
    shown: Option<(Rect, Pixels)>,
}

pub fn pixels(p: &Picture) -> Pixels {
    Pixels::from_shared(p.width, p.height, p.rgba.clone())
}

/// The largest side a graphics card surely takes.
const TILE: f64 = 4096.0;

impl Layers {
    pub fn base(&mut self, p: &Picture) -> &[(Rect, Pixels)] {
        if self.base.as_ref().is_none_or(|(old, _)| old != p) {
            let mut tiles = Vec::new();
            let all = p.bounds();
            if all.w <= TILE && all.h <= TILE {
                tiles.push((all, pixels(p)));
            } else {
                for y in 0..(all.h / TILE).ceil() as u32 {
                    for x in 0..(all.w / TILE).ceil() as u32 {
                        let tile = Rect::new(f64::from(x) * TILE, f64::from(y) * TILE, TILE, TILE);
                        if let Some((r, part)) = tile.overlap(&all).and_then(|r| Some((r, p.crop(r).ok()?))) {
                            tiles.push((r, pixels(&part)));
                        }
                    }
                }
            }
            self.base = Some((p.clone(), tiles));
        }
        self.base.as_ref().map_or(&[], |(_, tiles)| tiles)
    }

    /// The pixels of every drawing in `doc`, from the bottom up.
    pub fn marks(&mut self, doc: &Doc) -> Vec<(Rect, Pixels)> {
        self.marks.retain(|id, _| doc.mark(*id).is_some());
        let mut out = Vec::new();
        for (i, mark) in doc.marks.iter().enumerate() {
            let deep = matches!(mark.kind, Kind::Hide { .. } | Kind::Highlight { .. } | Kind::Magnifier { .. });
            let fresh = self.marks.get(&mark.id).is_some_and(|l| {
                l.mark == *mark
                    && l.frame == doc.frame
                    && l.below.as_ref().is_none_or(|(p, m)| *p == doc.base && m[..] == doc.marks[..i])
            });
            if !fresh {
                let painted = draw::paint(mark, doc, &|r| draw::flatten(doc, i, r));
                let shown = painted.unwrap_or_else(|e| {
                    log::error!("A drawing could not be shown: {e:#}");
                    None
                });
                let layer = Layer {
                    mark: mark.clone(),
                    frame: doc.frame,
                    below: deep.then(|| (doc.base.clone(), doc.marks[..i].to_vec())),
                    shown: shown.map(|p| (p.at, pixels(&p.picture))),
                };
                self.marks.insert(mark.id, layer);
            }
            out.extend(self.marks.get(&mark.id).and_then(|l| l.shown.clone()));
        }
        out
    }

    /// The dark layer of the spotlights, as sharp as the screen needs.
    pub fn dark(&mut self, doc: &Doc, by: f64) -> Option<Pixels> {
        let lit: Vec<Mark> =
            doc.marks.iter().filter(|m| matches!(m.kind, Kind::Spotlight { .. })).cloned().collect();
        if lit.is_empty() {
            self.dark = None;
            return None;
        }
        let by = by.min(1.0);
        let old = self.dark.as_ref();
        if old.is_none_or(|(m, frame, b, _)| *m != lit || *frame != doc.frame || *b != by) {
            let picture = draw::spotlights(doc, by).ok()??;
            self.dark = Some((lit, doc.frame, by, pixels(&picture)));
        }
        self.dark.as_ref().map(|d| d.3.clone())
    }

    pub fn back(&mut self, doc: &Doc) -> Option<Pixels> {
        let back = doc.backdrop.as_ref()?;
        let old = self.back.as_ref();
        if old.is_none_or(|(b, frame, _)| b != back || *frame != doc.frame) {
            let (picture, _) = draw::backdrop(doc, back).ok()?;
            self.back = Some((back.clone(), doc.frame, pixels(&picture)));
        }
        self.back.as_ref().map(|b| b.2.clone())
    }
}

static OPEN: AtomicUsize = AtomicUsize::new(0);

pub fn any_open() -> bool {
    OPEN.load(Ordering::SeqCst) > 0
}

/// A copied drawing, and which change of the clipboard it goes with.
static COPIED: Mutex<Option<Mark>> = Mutex::new(None);
static COPIED_AT: AtomicI64 = AtomicI64::new(-1);

pub fn open(app: &AppHandle, main: &crate::ui::Handle, shot: Shot) {
    let doc = Doc::new(shot.picture);
    open_entry(app, main, Entry { doc, about: shot.about, taken: shot.taken }, shot.note);
}

/// Opens a picture with the drawings it already has.
pub fn open_entry(app: &AppHandle, main: &crate::ui::Handle, entry: Entry, warning: Option<String>) {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let key = format!("shot-{}", COUNT.fetch_add(1, Ordering::SeqCst));
    let Entry { doc, about, taken } = entry;
    let (app, window) = (app.clone(), main.clone());
    main.update(move |_, _| {
        let title = if about.app.is_empty() { "Screenshot".into() } else { about.app.clone() };
        let spec = AppSpec {
            min_size: Some((720.0, 380.0)),
            on_key: Some(on_key),
            ..AppSpec::without_init(title, room_for(&doc), editor_view::view)
        };
        let mut state = Editor::new(app.clone(), doc, about, taken);
        state.warning = warning;
        let ui = App::new_with(spec, move || state)
            .chrome(Chrome {
                full_size_content: true,
                traffic_lights: Some((16.0, 16.0)),
                drag_regions: true,
            })
            // Before a field in an open sheet, which takes the first Esc for itself.
            .on_key_capture(|s, event, _| {
                let close = event.key == rune::Key::Escape && s.panel.is_some();
                if close {
                    s.panel = None;
                }
                close
            })
            .on_key_up_capture(|s, event, _| {
                s.desk.key_up(event);
                false
            })
            .on_focus(|s, focused, _| {
                if focused {
                    s.set = crate::settings::get_settings(&s.app).shot;
                    s.desk.pixels = s.set.pixels;
                } else {
                    s.desk.let_go();
                    s.keep();
                }
            })
            .on_close(|s, _| s.closed());
        let me = ui.handle();
        OPEN.fetch_add(1, Ordering::SeqCst);
        let handle = rune::open_window(WindowSpec::from_app(key, ui));
        handle.focus();
        crate::ui::come_forward(&window);
        me.clone().update(move |s, _| s.me = Some(me));
    });
}

/// A window that shows the picture at full size, or most of the screen for a large one.
fn room_for(doc: &Doc) -> (f32, f32) {
    let at = capture::pointer();
    let displays = capture::displays();
    let screen = displays.iter().find(|(_, r)| r.contains(at)).or(displays.first());
    let (w, h) = screen.map_or((1200.0, 800.0), |(_, r)| (r.w * 0.86, r.h * 0.82));
    let scale = doc.scale();
    let wide = (doc.frame.w / scale + 80.0).clamp(820.0, w.max(820.0));
    let high = (doc.frame.h / scale + 80.0 + HEAD + f64::from(TOP + BOTTOM)).clamp(460.0, h.max(460.0));
    (wide as f32, high as f32)
}

fn on_key(s: &mut Editor, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.panel.is_some() {
        // A field has the keys; the ones it leaves are not for the picture.
        if tx.focused().is_some() {
            return false;
        }
    }
    let answer = s.desk.key(event);
    s.remember_style();
    s.find_words();
    match answer {
        Answer::Ignored => false,
        Answer::Done => true,
        Answer::Run(command) => {
            s.run(command, tx);
            true
        }
    }
}

impl Editor {
    pub fn new(app: AppHandle, doc: Doc, about: About, taken: DateTime<Local>) -> Self {
        let set = crate::settings::get_settings(&app).shot;
        let kept = doc.clone();
        let mut desk = Desk::new(doc, set.style.clone());
        desk.head = HEAD;
        desk.pixels = set.pixels;
        Self {
            app,
            me: None,
            desk,
            about,
            taken,
            set,
            note: None,
            notes: 0,
            warning: None,
            panel: None,
            fields: HashMap::new(),
            layers: RefCell::default(),
            second: None,
            words: HashMap::new(),
            kept,
            looking: 0,
        }
    }

    fn closed(&mut self) {
        self.desk.commit();
        self.keep();
        OPEN.fetch_sub(1, Ordering::SeqCst);
        let main = &self.app.state::<super::Shots>().window;
        if !main.is_visible() {
            crate::ui::leave_dock(&self.app, main);
        }
    }

    /// Puts the drawings in history when they changed.
    fn keep(&mut self) {
        if self.set.history && self.desk.doc != self.kept {
            self.kept = self.desk.doc.clone();
            super::keep(&self.app, self.kept.clone(), self.about.clone(), self.taken);
        }
    }

    fn beside(&mut self, back: bool) {
        self.desk.commit();
        self.keep();
        let Some(me) = self.me.clone() else { return };
        self.looking += 1;
        let (app, taken, turn) = (self.app.clone(), self.taken, self.looking);
        std::thread::spawn(move || {
            let found = history::folder(&app).and_then(|f| history::beside(&f, taken, back));
            me.update(move |s, _| {
                // A later press, or a drawing made in the meantime, wins.
                if s.looking != turn || s.taken != taken || s.desk.doc != s.kept {
                    return;
                }
                match found {
                    Ok(Some(entry)) => s.turn_to(entry),
                    Ok(None) => s.say(if back { "This is the oldest one." } else { "This is the newest one." }),
                    Err(e) => {
                        log::error!("A kept screenshot could not be read: {e:#}");
                        s.say("The kept screenshot there is damaged and can't be opened.");
                    }
                }
            });
        });
    }

    fn turn_to(&mut self, entry: Entry) {
        let style = self.desk.style.clone();
        self.kept = entry.doc.clone();
        self.desk = Desk::new(entry.doc, style);
        self.desk.head = HEAD;
        self.desk.pixels = self.set.pixels;
        self.about = entry.about;
        self.taken = entry.taken;
        self.words.clear();
        self.panel = None;
        self.warning = None;
    }

    /// Looks for the text under every "text only" blur that is new, moved or resized.
    pub fn find_words(&mut self) {
        if self.desk.is_busy() {
            return;
        }
        let Some(me) = self.me.clone() else { return };
        for mark in &mut self.desk.doc.marks {
            let Kind::Hide { rect, how: Hide::Text, words, .. } = &mut mark.kind else { continue };
            let id = mark.id;
            if let Some((at, found)) = self.words.get(&id) {
                if at == rect {
                    if words != found {
                        *words = found.clone();
                    }
                    continue;
                }
            }
            words.clear();
            let area = *rect;
            self.words.insert(id, (area, Vec::new()));
            let base = self.desk.doc.base.clone();
            let me = me.clone();
            std::thread::spawn(move || {
                let part = area.snapped().overlap(&base.bounds());
                let found = part.map(|part| base.crop(part).and_then(|p| read::read(&p)).map(|f| (part, f.lines)));
                me.update(move |s, _| {
                    if s.words.get(&id).is_none_or(|w| w.0 != area) {
                        return;
                    }
                    match found {
                        Some(Ok((part, lines))) if !lines.is_empty() => {
                            // A little room, for the tails of letters.
                            let words = lines.iter().map(|l| {
                                let r = l.at.moved(part.x, part.y);
                                let more = r.h * 0.15;
                                Rect::new(r.x - more, r.y - more, r.w + more * 2.0, r.h + more * 2.0)
                            });
                            s.words.insert(id, (area, words.collect()));
                            s.find_words();
                        }
                        Some(Err(e)) => s.told(Err(e)),
                        _ => s.say("No text found there, so all of it is hidden."),
                    }
                });
            });
        }
    }

    /// Keeps the looks for the next drawing, in every editor and after a restart.
    pub fn remember_style(&mut self) {
        if self.desk.style != self.set.style {
            self.set.style = self.desk.style.clone();
            let style = self.set.style.clone();
            self.change(move |set| set.style = style);
        }
    }

    pub fn change(&mut self, change: impl FnOnce(&mut ShotSettings)) {
        let mut all = crate::settings::get_settings(&self.app);
        change(&mut all.shot);
        self.set = all.shot.clone();
        self.desk.pixels = self.set.pixels;
        crate::settings::write_settings(&self.app, all);
    }

    pub fn say(&mut self, words: impl Into<String>) {
        self.notes += 1;
        let turn = self.notes;
        self.note = Some((words.into(), turn));
        let Some(me) = self.me.clone() else { return };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            me.update(move |s, _| {
                if s.note.as_ref().is_some_and(|(_, t)| *t == turn) {
                    s.note = None;
                }
            });
        });
    }

    /// Shows how something went.
    fn told(&mut self, result: Result<String>) {
        match result {
            Ok(words) => self.say(words),
            Err(e) => {
                log::error!("Screenshot editor: {e:#}");
                self.say(e.to_string());
            }
        }
    }

    /// The finished picture, or the selected part of it.
    fn finished(&self) -> (Doc, Option<Rect>) {
        (self.desk.doc.clone(), self.desk.area)
    }

    fn picture((mut doc, area): (Doc, Option<Rect>)) -> Result<Picture> {
        if let Some(area) = area {
            doc.crop(area);
            doc.backdrop = None;
        }
        draw::export(&doc)
    }

    pub fn shot(&self) -> Result<Shot> {
        Ok(Shot {
            picture: Self::picture(self.finished())?,
            about: self.about.clone(),
            taken: self.taken,
            note: None,
        })
    }

    /// Makes the finished picture and gives it to `work`, away from the window's thread.
    fn with_picture(&mut self, work: impl FnOnce(&Shot) -> Result<String> + Send + 'static) {
        self.desk.commit();
        let (parts, about, taken) = (self.finished(), self.about.clone(), self.taken);
        let me = self.me.clone();
        std::thread::spawn(move || {
            let result = Self::picture(parts)
                .and_then(|picture| work(&Shot { picture, about, taken, note: None }));
            if let Some(me) = me {
                me.update(move |s, _| s.told(result));
            }
        });
    }

    pub fn run(&mut self, command: Command, tx: &mut Tx) {
        match command {
            Command::Copy => self.copy(),
            Command::Save => {
                let set = self.set.clone();
                self.with_picture(move |shot| {
                    let path = super::write(&set, shot)?;
                    Ok(format!("Saved as {}", path.file_name().unwrap_or_default().to_string_lossy()))
                });
            }
            Command::SaveAs => self.save_as(tx),
            Command::Pin => {
                self.desk.commit();
                match self.shot() {
                    Ok(shot) => super::pin(&self.app, &shot),
                    Err(e) => self.told(Err(e)),
                }
            }
            Command::Open => self.open_file(tx),
            Command::OpenClipboard => {
                match from_clipboard() {
                    Some(picture) => self.open_new(picture),
                    None => self.say("There is no picture on the clipboard."),
                }
            }
            Command::Paste => self.paste(tx),
            Command::Close => tx.close_window(),
            Command::Duplicate => self.desk.duplicate(),
            Command::Delete => self.desk.delete(),
            Command::Front => {
                if let Some(id) = self.desk.picked {
                    self.desk.edit(|doc| doc.to_front(id));
                }
            }
            Command::Undo => self.desk.undo(),
            Command::Redo => self.desk.redo(),
            Command::ResetCrop => self.desk.whole(Doc::reset_crop),
            Command::TurnLeft => self.desk.whole(|doc| doc.turn(false)),
            Command::TurnRight => self.desk.whole(|doc| doc.turn(true)),
            Command::Merge => {
                let mut result = Ok(());
                self.desk.whole(|doc| result = doc.merge());
                self.told(result.map(|()| "The drawings are part of the picture now".into()));
            }
            Command::Resize => {
                let one = self.unit();
                let frame = self.desk.doc.frame;
                self.fields.insert("width", TextEdit::new(editor_view::short(frame.w / one)));
                self.fields.insert("height", TextEdit::new(editor_view::short(frame.h / one)));
                self.panel = Some(Panel::Size);
            }
            Command::Backdrop => {
                self.desk.commit();
                if self.desk.doc.backdrop.is_none() {
                    self.desk.whole(|doc| doc.backdrop = Some(editor_view::BACKDROPS[0].clone()));
                }
                self.panel = if self.panel == Some(Panel::Backdrop) { None } else { Some(Panel::Backdrop) };
            }
            Command::Tool(tool) => self.desk.set_tool(tool),
            Command::Snap => {
                self.desk.style.snap = !self.desk.style.snap;
                self.remember_style();
            }
            Command::ZoomIn => self.desk.zoom(1.5, None),
            Command::ZoomOut => self.desk.zoom(1.0 / 1.5, None),
            Command::Fit => self.desk.fit(),
            Command::Actual => self.desk.actual(),
            Command::ZoomSelection => self.desk.zoom_selection(),
            Command::CopyColor => {
                let color = self.desk.pixel().and_then(|[x, y]| self.desk.doc.base.pixel(x, y));
                self.copy_color(color);
            }
            Command::CopyInk => {
                let reach = 12.0 * self.desk.doc.scale();
                let color = self.desk.pixel().and_then(|at| measure::ink_near(&self.desk.doc.base, at, reach));
                self.copy_color(color);
            }
            Command::CopyAverage => {
                let color = self.desk.area.and_then(|a| measure::average(&self.desk.doc.base, a));
                self.copy_color(color);
            }
            Command::AddCapture => {
                self.desk.commit();
                if let Some(me) = self.me.clone() {
                    super::add_capture(&self.app, me);
                }
            }
            Command::ReadText => {
                self.say("Reading…");
                let join = self.set.join_lines;
                self.with_picture(move |shot| {
                    let words = read::text(&read::read(&shot.picture)?, join);
                    if words.is_empty() {
                        return Ok("No text found".into());
                    }
                    file::copy_text(&words)?;
                    Ok(format!("Copied {} words", words.split_whitespace().count()))
                });
            }
            Command::Gif => self.gif(),
            Command::Previous => self.beside(true),
            Command::Next => self.beside(false),
        }
    }

    /// How many pixels one shown unit is: points, or pixels when chosen.
    pub fn unit(&self) -> f64 {
        if self.set.pixels { 1.0 } else { self.desk.doc.scale() }
    }

    fn copy_color(&mut self, color: Option<[u8; 4]>) {
        let Some(color) = color else {
            return self.say("There is no colour here.");
        };
        let words = measure::written(color, self.set.color_format);
        let result = file::copy_text(&words).map(|()| format!("Copied {words}"));
        self.told(result);
    }

    fn copy(&mut self) {
        // The drawing goes along, so pasting in an editor gives a drawing and not a picture.
        let mark = self.desk.picked.and_then(|id| self.desk.doc.mark(id)).cloned();
        self.with_picture(move |shot| {
            file::copy(&shot.picture)?;
            *lock(&COPIED) = mark;
            COPIED_AT.store(NSPasteboard::generalPasteboard().changeCount() as i64, Ordering::SeqCst);
            Ok("Copied".into())
        });
    }

    /// Saves a GIF that goes back and forth between the picture and the one on top.
    fn gif(&mut self) {
        let id = self.desk.picked;
        let mut with = self.desk.doc.clone();
        let Some(Kind::Overlay { clear, .. }) = id.and_then(|id| with.mark_mut(id)).map(|m| &mut m.kind) else {
            return self.say("Click the picture on top first.");
        };
        *clear = 10;
        let mut without = with.clone();
        without.marks.retain(|m| Some(m.id) != id);
        let (set, about, taken, me) = (self.set.clone(), self.about.clone(), self.taken, self.me.clone());
        self.say("Making the GIF…");
        std::thread::spawn(move || {
            let result = (|| {
                let bytes = super::picture::gif(&[draw::export(&without)?, draw::export(&with)?], 1.0)?;
                let path = file::save(&set.folder(), &file::name(&set.name, taken, &about), "gif", &bytes)?;
                Ok(format!("Saved as {}", path.file_name().unwrap_or_default().to_string_lossy()))
            })();
            if let Some(me) = me {
                me.update(move |s, _| s.told(result));
            }
        });
    }

    fn paste(&mut self, tx: &mut Tx) {
        let count = NSPasteboard::generalPasteboard().changeCount() as i64;
        if let Some(mark) = lock(&COPIED).clone().filter(|_| COPIED_AT.load(Ordering::SeqCst) == count) {
            let by = 14.0 * self.desk.doc.scale();
            return self.desk.put_mark(mark.moved(by, by));
        }
        if let Some(picture) = from_clipboard() {
            return self.desk.put_picture(picture);
        }
        tx.read_clipboard(|s: &mut Editor, content, _| {
            let text = content.text().trim().to_string();
            if text.is_empty() {
                return s.say("There is nothing to paste.");
            }
            let middle = s.desk.camera().to_picture([80.0, 80.0]);
            let look = s.desk.style.look;
            s.desk.set_tool(Tool::Text);
            s.desk.put(Kind::Text { at: middle, text, look });
            s.desk.tool = Tool::Select;
        });
    }

    pub fn drop_files(&mut self, files: &[std::path::PathBuf]) {
        for path in files {
            match read(path) {
                Ok(picture) => self.desk.put_picture(picture),
                Err(e) => self.told(Err(e)),
            }
        }
    }

    fn open_new(&self, picture: Picture) {
        super::open_editor(&self.app, Shot::new(picture, About::default()));
    }

    fn open_file(&mut self, tx: &mut Tx) {
        let kinds = ["png", "jpg", "jpeg", "heic", "gif", "tiff", "webp", "bmp"];
        let options = FileDialogOptions::new().filter("Pictures", &kinds);
        tx.open_file(options, |s: &mut Editor, answer, _| match answer {
            Ok(Some(path)) => match read(&path) {
                Ok(picture) => s.open_new(picture),
                Err(e) => s.told(Err(e)),
            },
            Ok(None) => {}
            Err(e) => s.say(format!("{e:?}")),
        });
    }

    fn save_as(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            directory: Some(self.set.folder()),
            file_name: Some(format!("{}.png", file::name(&self.set.name, self.taken, &self.about))),
            ..FileDialogOptions::new().filter("PNG", &["png"]).filter("JPEG", &["jpg", "jpeg"])
        };
        tx.save_file(options, |s: &mut Editor, answer, _| match answer {
            Ok(Some(path)) => s.with_picture(move |shot| {
                let ending = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
                let jpeg = ending == "jpg" || ending == "jpeg";
                let bytes = if jpeg { shot.picture.jpeg()? } else { shot.picture.png()? };
                std::fs::write(&path, bytes).with_context(|| format!("Can't save {}.", path.display()))?;
                Ok("Saved".into())
            }),
            Ok(None) => {}
            Err(e) => s.say(format!("{e:?}")),
        });
    }

    /// Sets the size typed in the Size panel. One empty field follows the other.
    pub fn resize(&mut self) {
        let read = |key| self.fields.get(key).and_then(|e| e.text.trim().parse::<f64>().ok());
        let frame = self.desk.doc.frame;
        let one = self.unit();
        let (w, h) = match (read("width"), read("height")) {
            (Some(w), Some(h)) => (w * one, h * one),
            (Some(w), None) => (w * one, w * one * frame.h / frame.w),
            (None, Some(h)) => (h * one * frame.w / frame.h, h * one),
            _ => return self.say("Type a width or a height."),
        };
        if !(w >= 1.0 && h >= 1.0 && w * h <= super::picture::MAX_PIXELS as f64) {
            return self.say("That size is too small or too large.");
        }
        let mut result = Ok(());
        self.desk.whole(|doc| result = doc.resize(w, h));
        self.panel = None;
        if let Err(e) = result {
            self.told(Err(e));
        }
    }
}

pub fn read(path: &Path) -> Result<Picture> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = std::fs::read(path).with_context(|| format!("{name} could not be read."))?;
    Picture::decode(&bytes).with_context(|| format!("{name} is not a picture Multitoad can open."))
}

fn from_clipboard() -> Option<Picture> {
    let board = NSPasteboard::generalPasteboard();
    // SAFETY: constants AppKit always exports.
    let kinds = unsafe { [objc2_app_kit::NSPasteboardTypePNG, objc2_app_kit::NSPasteboardTypeTIFF] };
    kinds.iter().find_map(|kind| Picture::decode(&board.dataForType(kind)?.to_vec()).ok())
}
