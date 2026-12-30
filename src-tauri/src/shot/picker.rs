//! Choosing an area or a window on the frozen screens.

use std::sync::{Arc, Mutex, MutexGuard};

use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGAssociateMouseAndMouseCursorPosition, CGEventFlags, CGEventSource, CGEventSourceStateID,
    CGWarpMouseCursorPosition,
};
use rune::{
    canvas, col, el, text, Color, Cursor, Cx, DisplayTarget, Drag, El, ImageFilter, Key, KeyEvent,
    KeyPolicy, LineCap, NativeDisplayId, OverlayHandle, OverlayInput, OverlayLevel, OverlayOptions,
    OverlayPlacement, OverlaySpec, Phase, Pixels, Shape,
};

use super::capture::{self, Screen, WindowInfo};
use super::Rect;

/// How much of the pointer's movement counts while Cmd is held.
const SLOW: f64 = 0.15;
const DIM: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.38 };
const LINE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 0.9 };
const SHADE: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.55 };
const TINT: Color = Color { r: 0.25, g: 0.55, b: 1.0, a: 0.32 };

#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// Points, from the main screen's top left.
    Area(Rect),
    Window(WindowInfo),
    Cancelled,
}

/// The keys held down right now.
#[derive(Clone, Copy, Default)]
struct Held {
    slow: bool,
    square: bool,
    space: bool,
    zoom: bool,
}

impl Held {
    fn now() -> Self {
        let state = CGEventSourceStateID::HIDSystemState;
        let flags = CGEventSource::flags_state(state);
        Self {
            slow: flags.contains(CGEventFlags::MaskCommand),
            square: flags.contains(CGEventFlags::MaskShift),
            space: CGEventSource::key_state(state, 49),
            zoom: CGEventSource::key_state(state, 6),
        }
    }
}

/// What is being picked. No screen code in here, so it can be tested.
struct Picker {
    screens: Vec<Screen>,
    windows: Vec<WindowInfo>,
    /// Where the picking happens; the real pointer (`raw`) runs ahead of it while Cmd slows it.
    at: [f64; 2],
    raw: [f64; 2],
    start: Option<[f64; 2]>,
    slow: bool,
    square: bool,
    zoom: bool,
    lens: bool,
    by_window: bool,
}

impl Picker {
    fn new(screens: Vec<Screen>, windows: Vec<WindowInfo>, at: [f64; 2], lens: bool, by_window: bool) -> Self {
        Self {
            screens,
            windows,
            at,
            raw: at,
            start: None,
            slow: false,
            square: false,
            zoom: false,
            lens,
            by_window,
        }
    }

    fn screen_at(&self, p: [f64; 2]) -> Option<&Screen> {
        self.screens.iter().find(|s| s.frame.contains(p))
    }

    /// The nearest point on a screen, on a pixel edge of that screen.
    fn settle(&self, p: [f64; 2]) -> [f64; 2] {
        let near = |f: &Rect| {
            [
                p[0].clamp(f.x, f.right()),
                p[1].clamp(f.y, f.bottom()),
            ]
        };
        let far = |q: [f64; 2]| (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2);
        self.screens
            .iter()
            .map(|s| near(&s.frame))
            .min_by(|a, b| far(*a).total_cmp(&far(*b)))
            .unwrap_or(p)
    }

    /// Follows the pointer. Gives the place to put the real pointer when Cmd is let go.
    fn moved(&mut self, raw: [f64; 2], held: Held) -> Option<[f64; 2]> {
        let step = if held.slow { SLOW } else { 1.0 };
        let was = self.at;
        self.at = self.settle([
            self.at[0] + (raw[0] - self.raw[0]) * step,
            self.at[1] + (raw[1] - self.raw[1]) * step,
        ]);
        self.raw = raw;
        self.square = held.square;
        self.zoom = held.zoom;
        if held.space {
            self.shift_start(was);
        }
        let caught_up = std::mem::replace(&mut self.slow, held.slow) && !held.slow;
        caught_up.then(|| self.jump())
    }

    /// Moves the whole selection with the pointer.
    fn shift_start(&mut self, was: [f64; 2]) {
        if let Some(start) = &mut self.start {
            start[0] += self.at[0] - was[0];
            start[1] += self.at[1] - was[1];
        }
    }

    fn jump(&mut self) -> [f64; 2] {
        self.raw = self.at;
        self.at
    }

    /// Moves by whole pixels of the screen the pointer is on.
    fn nudge(&mut self, dx: f64, dy: f64, held: Held) -> [f64; 2] {
        let scale = self.screen_at(self.at).map_or(1.0, |s| f64::from(s.picture.scale));
        let was = self.at;
        let to = |v: f64, d: f64| ((v * scale).round() + d) / scale;
        self.at = self.settle([to(was[0], dx), to(was[1], dy)]);
        if held.space {
            self.shift_start(was);
        }
        self.jump()
    }

    /// The area so far, on pixel edges. `None` until it is at least one pixel each way.
    fn area(&self) -> Option<Rect> {
        let start = self.start?;
        let scale = self
            .screens
            .iter()
            .filter(|s| s.frame.overlap(&Rect::between(start, self.at)).is_some())
            .map(|s| f64::from(s.picture.scale))
            .fold(1.0, f64::max);
        let round = |p: [f64; 2]| p.map(|v| (v * scale).round() / scale);
        let (a, mut b) = (round(start), round(self.at));
        if self.square {
            let side = (b[0] - a[0]).abs().max((b[1] - a[1]).abs());
            for i in 0..2 {
                b[i] = a[i] + if b[i] < a[i] { -side } else { side };
            }
        }
        let area = Rect::between(a, b);
        (area.w > 0.0 && area.h > 0.0).then_some(area)
    }

    fn window(&self) -> Option<&WindowInfo> {
        self.by_window.then(|| capture::window_at(&self.windows, self.at))?
    }

    fn press(&mut self) {
        if !self.by_window {
            self.start = Some(self.at);
        }
    }

    /// The choice made by letting go. A click without a drag chooses nothing.
    fn release(&mut self) -> Option<Choice> {
        if self.by_window {
            return self.window().cloned().map(Choice::Window);
        }
        let area = self.area();
        self.start = None;
        area.map(Choice::Area)
    }

    fn key(&mut self, event: &KeyEvent, held: Held) -> Answer {
        let far = if event.mods.shift { 10.0 } else { 1.0 };
        let letter = match &event.key {
            Key::Text(t) => t.to_lowercase(),
            Key::Command(c) => c.to_string(),
            _ => String::new(),
        };
        let (dx, dy) = match (&event.key, letter.as_str()) {
            (Key::Left, _) | (_, "a") => (-far, 0.0),
            (Key::Right, _) | (_, "d") => (far, 0.0),
            (Key::Up, _) | (_, "w") => (0.0, -far),
            (Key::Down, _) | (_, "s") => (0.0, far),
            (Key::Escape, _) => return Answer::Done(Choice::Cancelled),
            // The keyboard's own way to start and end an area.
            (Key::Enter, _) if self.start.is_some() || self.by_window => {
                return self.release().map_or(Answer::Redraw, Answer::Done);
            }
            (Key::Enter, _) => {
                self.press();
                return Answer::Redraw;
            }
            (_, " ") => {
                if self.start.is_none() {
                    self.by_window = !self.by_window;
                }
                return Answer::Redraw;
            }
            (_, "l") => {
                self.lens = !self.lens;
                return Answer::Redraw;
            }
            (_, "z") => {
                self.zoom = true;
                return Answer::Redraw;
            }
            _ => return Answer::Ignored,
        };
        Answer::Warp(self.nudge(dx, dy, held))
    }
}

enum Answer {
    Ignored,
    Redraw,
    Warp([f64; 2]),
    Done(Choice),
}

type OnChoice = Box<dyn FnOnce(Choice, Vec<Screen>) + Send>;

/// One picking, shared by the overlay on every screen.
struct Session {
    picker: Mutex<Picker>,
    pixels: Vec<Pixels>,
    panes: Mutex<Vec<OverlayHandle<Pane>>>,
    done: Mutex<Option<OnChoice>>,
}

impl Session {
    fn picker(&self) -> MutexGuard<'_, Picker> {
        self.picker.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn redraw(&self) {
        for pane in self.panes.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            pane.update_urgent(|_, _| {});
        }
    }

    fn follow(&self) {
        let to = self.picker().moved(capture::pointer(), Held::now());
        if let Some(to) = to {
            warp(to);
        }
        self.redraw();
    }

    fn finish(&self, choice: Choice) {
        let Some(done) = self.done.lock().unwrap_or_else(|e| e.into_inner()).take() else {
            return;
        };
        for pane in self.panes.lock().unwrap_or_else(|e| e.into_inner()).drain(..) {
            pane.close();
        }
        // It holds a picture of every whole screen.
        *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        done(choice, std::mem::take(&mut self.picker().screens));
    }
}

fn warp(to: [f64; 2]) {
    let _ = CGWarpMouseCursorPosition(CGPoint::new(to[0], to[1]));
    // Without this the Mac ignores the mouse for a quarter of a second after a jump.
    let _ = CGAssociateMouseAndMouseCursorPosition(true);
}

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

/// Ends a picking that is on screen. Returns whether there was one.
pub fn cancel() -> bool {
    let session = CURRENT.lock().unwrap_or_else(|e| e.into_inner()).take();
    let open = session.as_ref().is_some_and(|s| {
        s.done.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    });
    if let Some(session) = session {
        session.finish(Choice::Cancelled);
    }
    open
}

/// Covers every screen with its frozen picture and calls `done` once with what was picked.
pub fn open(
    window: &crate::ui::Handle,
    screens: Vec<Screen>,
    windows: Vec<WindowInfo>,
    lens: bool,
    by_window: bool,
    done: impl FnOnce(Choice, Vec<Screen>) + Send + 'static,
) {
    cancel();
    let at = capture::pointer();
    let shown: Vec<(u32, Rect)> = screens.iter().map(|s| (s.id, s.frame)).collect();
    let session = Arc::new(Session {
        pixels: screens
            .iter()
            .map(|s| {
                let p = &s.picture;
                Pixels::from_shared(p.width, p.height, p.rgba.clone())
            })
            .collect(),
        picker: Mutex::new(Picker::new(screens, windows, at, lens, by_window)),
        panes: Mutex::new(Vec::new()),
        done: Mutex::new(Some(Box::new(done))),
    });
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(session.clone());
    for (index, (id, frame)) in shown.into_iter().enumerate() {
        let shared = session.clone();
        let pane = window.overlay(move || {
            let spec = OverlaySpec::new("picker", (frame.w as f32, frame.h as f32), view)
                .interactive(true)
                .options(OverlayOptions {
                    placement: Some(OverlayPlacement::FullScreen),
                    display: DisplayTarget::Native(NativeDisplayId::MacOS(id)),
                    level: OverlayLevel::AboveOverlays,
                    keys: KeyPolicy::OnDemand,
                    input: OverlayInput::All,
                    ..OverlayOptions::default()
                });
            (spec, Pane { session: shared, index })
        });
        // Above the menu bar, the Dock and open menus.
        pane.set_macos_level(1000);
        pane.show();
        if frame.contains(at) {
            pane.request_keys();
        }
        session.panes.lock().unwrap_or_else(|e| e.into_inner()).push(pane);
    }
}

pub struct Pane {
    session: Arc<Session>,
    index: usize,
}

pub fn view(s: &Pane, _: &mut Cx<Pane>) -> El {
    let picker = s.session.picker();
    let Some(screen) = picker.screens.get(s.index) else {
        return el();
    };
    draw(&picker, screen, &s.session.pixels[s.index])
        .on_pointer_move_local(|s: &mut Pane, _, _| s.session.follow())
        .on_drag(|s: &mut Pane, drag: &mut Drag, _| {
            if drag.escaped() {
                return s.session.finish(Choice::Cancelled);
            }
            s.session.follow();
            match drag.phase {
                Phase::Down => s.session.picker().press(),
                Phase::Move => {}
                // The window lost the pointer; keep the picker open and start over.
                Phase::Up if drag.cancelled() => s.session.picker().start = None,
                Phase::Up => {
                    let choice = s.session.picker().release();
                    if let Some(choice) = choice {
                        return s.session.finish(choice);
                    }
                }
            }
            s.session.redraw();
        })
        .on_secondary_press(|s: &mut Pane, _, _| s.session.finish(Choice::Cancelled))
        .on_key(|s: &mut Pane, event, _| {
            let answer = s.session.picker().key(event, Held::now());
            match answer {
                Answer::Ignored => return false,
                Answer::Redraw => {}
                Answer::Warp(to) => warp(to),
                Answer::Done(choice) => {
                    s.session.finish(choice);
                    return true;
                }
            }
            s.session.redraw();
            true
        })
        .on_key_up(|s: &mut Pane, _, _| {
            s.session.picker().zoom = Held::now().zoom;
            s.session.redraw();
            false
        })
}

fn draw(picker: &Picker, screen: &Screen, pixels: &Pixels) -> El {
    let frame = screen.frame;
    let local = |r: Rect| r.moved(-frame.x, -frame.y);
    let (w, h) = (frame.w as f32, frame.h as f32);
    let mut root = el()
        .key("picker")
        .label("Choose an area")
        .size(w, h)
        .focusable(true)
        .cursor(Cursor::Hidden)
        .child(el().size(w, h).pixels(pixels).absolute(0.0, 0.0));

    let full = Rect::new(0.0, 0.0, frame.w, frame.h);
    let picked = picker.area().map(local);
    if let Some(area) = picked {
        root = root.child(canvas(around(full, area)).size(w, h).absolute(0.0, 0.0));
    } else if let Some(window) = picker.window() {
        if let Some(part) = local(window.frame).overlap(&full) {
            root = root.child(canvas(Shape::new().rect(floats(part), TINT)).size(w, h).absolute(0.0, 0.0));
        }
    }

    // The pointer and its guides are only on the screen it is on.
    let here = picker.screen_at(picker.at).or(picker.screens.first());
    if here.is_none_or(|s| s.id != screen.id) {
        return root;
    }
    let at = [(picker.at[0] - frame.x) as f32, (picker.at[1] - frame.y) as f32];
    if !picker.by_window {
        root = root.child(canvas(guides(at, w, h)).size(w, h).absolute(0.0, 0.0));
    }
    root = root.child(canvas(cross(at)).size(w, h).absolute(0.0, 0.0));

    let mut beside = col().gap(6.0);
    let mut size = (96.0f32, 24.0f32);
    if picker.lens || picker.zoom {
        let (glass, wide) = magnified(screen, picker.at, picker.zoom);
        beside = beside.child(glass);
        size = (wide, wide + 30.0);
    }
    let label = match (picker.area(), picker.window()) {
        (Some(area), _) => Some(format!("{} × {}", short(area.w), short(area.h))),
        (_, Some(window)) => Some(if window.title.is_empty() {
            window.app.clone()
        } else {
            format!("{} · {}", window.app, window.title)
        }),
        _ => None,
    };
    if let Some(label) = label {
        size.0 = size.0.max(label.chars().count().min(48) as f32 * 7.5 + 16.0);
        let label = text(label).font(rune::TextStyle::new(12.0, 500.0)).color(Color::WHITE).max_w(360.0).truncate();
        beside = beside.child(
            rune::row().child(el().px(7.0).py(3.0).radius(5.0).fill(SHADE).child(label)),
        );
    }
    if picker.area().is_none() {
        let hint = format!("Space  {}    Esc  Cancel", if picker.by_window { "Area" } else { "Window" });
        size = (size.0.max(170.0), size.1 + 26.0);
        let hint = text(hint).font(rune::TextStyle::new(11.0, 500.0)).color(Color::WHITE).single_line();
        beside = beside.child(rune::row().child(el().px(7.0).py(3.0).radius(5.0).fill(SHADE).child(hint)));
    }
    // Below and right of the pointer, or on the other side near an edge.
    let place = |at: f32, size: f32, end: f32| {
        if at + 16.0 + size <= end { at + 16.0 } else { (at - 16.0 - size).max(0.0) }
    };
    root.child(beside.absolute(place(at[0], size.0, w), place(at[1], size.1, h)))
}

fn floats(r: Rect) -> [f32; 4] {
    [r.x as f32, r.y as f32, r.w as f32, r.h as f32]
}

/// Points without a needless ".0"; half points happen on sharp screens.
fn short(v: f64) -> String {
    let rounded = (v * 10.0).round() / 10.0;
    format!("{rounded}")
}

/// Everything except `hole`, dimmed, with a thin line round the hole.
fn around(full: Rect, hole: Rect) -> Shape {
    let Some(h) = hole.overlap(&full) else {
        return Shape::new().rect(floats(full), DIM);
    };
    let line = floats(Rect::new(h.x - 1.0, h.y - 1.0, h.w + 2.0, h.h + 2.0));
    let [x, y, w, t] = line;
    [
        Rect::new(0.0, 0.0, full.w, h.y),
        Rect::new(0.0, h.bottom(), full.w, full.h - h.bottom()),
        Rect::new(0.0, h.y, h.x, h.h),
        Rect::new(h.right(), h.y, full.w - h.right(), h.h),
    ]
    .iter()
    .filter(|r| r.w > 0.0 && r.h > 0.0)
    .fold(Shape::new(), |shape, r| shape.rect(floats(*r), DIM))
    .rect([x, y, w, 1.0], LINE)
    .rect([x, y + t - 1.0, w, 1.0], LINE)
    .rect([x, y, 1.0, t], LINE)
    .rect([x + w - 1.0, y, 1.0, t], LINE)
}

/// Dotted lines through the pointer, across the whole screen.
fn guides(at: [f32; 2], w: f32, h: f32) -> Shape {
    let mut shape = Shape::new();
    let mut dots = |along: f32, dot: &dyn Fn(f32) -> [f32; 4]| {
        let mut from = 0.0;
        let mut light = true;
        while from < along {
            let color = if light { LINE } else { SHADE };
            shape = std::mem::take(&mut shape).rect(dot(from), color);
            light = !light;
            from += 4.0;
        }
    };
    dots(w, &|x| [x, at[1] - 0.25, 4.0, 0.5]);
    dots(h, &|y| [at[0] - 0.25, y, 0.5, 4.0]);
    shape
}

fn cross([x, y]: [f32; 2]) -> Shape {
    let arms = [
        ([x - 9.0, y], [x - 2.0, y]),
        ([x + 2.0, y], [x + 9.0, y]),
        ([x, y - 9.0], [x, y - 2.0]),
        ([x, y + 2.0], [x, y + 9.0]),
    ];
    [(3.0, SHADE), (1.2, Color::WHITE)]
        .into_iter()
        .fold(Shape::new(), |shape, (width, color)| {
            arms.iter().fold(shape, |shape, (a, b)| {
                shape.line(*a, *b, width, LineCap::Round, color)
            })
        })
}

/// The pixels round the pointer, large: a square lens with a grid, or a wide round one.
fn magnified(screen: &Screen, at: [f64; 2], wide: bool) -> (El, f32) {
    let (count, side) = if wide { (31i64, 310.0f32) } else { (17, 136.0) };
    let cell = side / count as f32;
    let scale = f64::from(screen.picture.scale);
    let x = ((at[0] - screen.frame.x) * scale).floor() as i64 - count / 2;
    let y = ((at[1] - screen.frame.y) * scale).floor() as i64 - count / 2;
    let mut rgba = Vec::with_capacity((count * count * 4) as usize);
    for row in 0..count {
        for column in 0..count {
            rgba.extend(screen.picture.pixel(x + column, y + row).unwrap_or([24, 24, 26, 255]));
        }
    }
    let pixels = Pixels::from_rgba(count as u32, count as u32, rgba);
    let line = Color { a: 0.16, ..Color::BLACK };
    let mut grid = Shape::new();
    if !wide {
        for i in 1..count {
            let at = i as f32 * cell;
            grid = grid.rect([at, 0.0, 0.5, side], line).rect([0.0, at, side, 0.5], line);
        }
    }
    let middle = (count / 2) as f32 * cell;
    for (grow, color) in [(1.0f32, SHADE), (0.0, Color::WHITE)] {
        let (from, long) = (middle - grow, cell + grow * 2.0);
        grid = grid
            .rect([from, from, long, 1.0], color)
            .rect([from, from + long - 1.0, long, 1.0], color)
            .rect([from, from, 1.0, long], color)
            .rect([from + long - 1.0, from, 1.0, long], color);
    }
    let round = if wide { side / 2.0 } else { 8.0 };
    let glass = el()
        .size(side, side)
        .radius(round)
        .clip_rounded(round)
        .border(1.0, LINE)
        .child(
            el().size(side, side)
                .pixels(&pixels)
                .image_filter(ImageFilter::Nearest)
                .absolute(0.0, 0.0),
        )
        .child(canvas(grid).size(side, side).absolute(0.0, 0.0));
    (glass, side)
}

/// A pane over a made-up desk, for the preview.
#[cfg(debug_assertions)]
pub fn sample(screen: Screen, window: WindowInfo) -> Pane {
    let p = &screen.picture;
    let pixels = vec![Pixels::from_shared(p.width, p.height, p.rgba.clone())];
    let session = Session {
        pixels,
        picker: Mutex::new(Picker::new(vec![screen], vec![window], [420.0, 300.0], false, false)),
        panes: Mutex::default(),
        done: Mutex::default(),
    };
    Pane { session: Arc::new(session), index: 0 }
}

#[cfg(debug_assertions)]
pub const SCENES: &[(&str, fn(&mut Pane))] = &[
    ("pick", |_| {}),
    ("pick-area", |s| s.session.picker().start = Some([120.0, 90.5])),
    ("pick-lens", |s| {
        let mut p = s.session.picker();
        p.start = Some([120.0, 90.5]);
        p.lens = true;
    }),
    ("pick-zoom", |s| {
        let mut p = s.session.picker();
        p.zoom = true;
        p.at = [780.0, 520.0];
    }),
    ("pick-window", |s| s.session.picker().by_window = true),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::Picture;

    fn screen(id: u32, frame: Rect, scale: f32) -> Screen {
        let (w, h) = ((frame.w * f64::from(scale)) as u32, (frame.h * f64::from(scale)) as u32);
        let picture = Picture::new(w, h, scale, vec![9; (w * h * 4) as usize]).unwrap();
        Screen { id, frame, picture }
    }

    fn picker() -> Picker {
        let screens = vec![
            screen(1, Rect::new(0.0, 0.0, 100.0, 80.0), 2.0),
            screen(2, Rect::new(-50.0, 0.0, 50.0, 40.0), 1.0),
        ];
        let window = WindowInfo {
            id: 7,
            pid: 1,
            frame: Rect::new(10.0, 10.0, 20.0, 20.0),
            app: "App".into(),
            title: String::new(),
            layer: 0,
        };
        Picker::new(screens, vec![window], [10.0, 10.0], false, false)
    }

    fn key(key: Key) -> KeyEvent {
        KeyEvent { key, mods: rune::Mods::NONE }
    }

    #[test]
    fn a_finished_pick_frees_the_pictures_of_the_screens() {
        let session = Arc::new(Session {
            picker: Mutex::new(picker()),
            pixels: Vec::new(),
            panes: Mutex::new(Vec::new()),
            done: Mutex::new(Some(Box::new(|_, screens| assert_eq!(screens.len(), 2)))),
        });
        *CURRENT.lock().unwrap() = Some(session.clone());
        session.finish(Choice::Cancelled);
        assert!(CURRENT.lock().unwrap().is_none());
        assert_eq!(Arc::strong_count(&session), 1);
        assert!(session.picker().screens.is_empty());
    }

    #[test]
    fn a_drag_in_any_direction_gives_the_area() {
        let mut p = picker();
        p.press();
        p.moved([4.0, 2.0], Held::default());
        assert_eq!(p.release(), Some(Choice::Area(Rect::new(4.0, 2.0, 6.0, 8.0))));
    }

    #[test]
    fn a_click_picks_nothing_and_one_pixel_is_enough() {
        let mut p = picker();
        p.press();
        assert_eq!(p.release(), None);
        p.press();
        p.nudge(1.0, 1.0, Held::default());
        assert_eq!(p.release(), Some(Choice::Area(Rect::new(10.0, 10.0, 0.5, 0.5))));
    }

    #[test]
    fn a_drag_may_cross_screens_but_not_leave_them() {
        let mut p = picker();
        p.press();
        p.moved([-20.0, 30.0], Held::default());
        assert_eq!(p.area(), Some(Rect::new(-20.0, 10.0, 30.0, 20.0)));
        p.moved([-900.0, 900.0], Held::default());
        assert_eq!(p.at, [-50.0, 40.0]);
    }

    #[test]
    fn cmd_slows_and_letting_go_moves_the_real_pointer() {
        let mut p = picker();
        let slow = Held { slow: true, ..Held::default() };
        assert_eq!(p.moved([30.0, 10.0], slow), None);
        assert_eq!(p.at, [13.0, 10.0]);
        assert_eq!(p.moved([30.0, 10.0], Held::default()), Some([13.0, 10.0]));
        assert_eq!(p.moved([14.0, 10.0], Held::default()), None);
        assert_eq!(p.at, [14.0, 10.0]);
    }

    #[test]
    fn shift_is_square_and_space_moves_the_area() {
        let mut p = picker();
        p.press();
        p.moved([30.0, 15.0], Held { square: true, ..Held::default() });
        assert_eq!(p.area(), Some(Rect::new(10.0, 10.0, 20.0, 20.0)));
        p.moved([30.0, 15.0], Held::default());
        p.moved([35.0, 20.0], Held { space: true, ..Held::default() });
        assert_eq!(p.area(), Some(Rect::new(15.0, 15.0, 20.0, 5.0)));
    }

    #[test]
    fn space_switches_to_windows_and_back() {
        let mut p = picker();
        p.key(&key(Key::Text(" ".into())), Held::default());
        assert!(matches!(p.release(), Some(Choice::Window(w)) if w.id == 7));
        p.moved([90.0, 70.0], Held::default());
        assert_eq!(p.release(), None);
        p.key(&key(Key::Text(" ".into())), Held::default());
        assert!(!p.by_window);
    }

    #[test]
    fn the_keyboard_alone_can_pick_and_cancel() {
        let mut p = picker();
        p.key(&key(Key::Enter), Held::default());
        p.key(&key(Key::Right), Held::default());
        p.key(&key(Key::Text("s".into())), Held::default());
        let Answer::Done(Choice::Area(area)) = p.key(&key(Key::Enter), Held::default()) else {
            panic!("nothing picked");
        };
        assert_eq!(area, Rect::new(10.0, 10.0, 0.5, 0.5));
        assert!(matches!(
            p.key(&key(Key::Escape), Held::default()),
            Answer::Done(Choice::Cancelled)
        ));
    }
}
