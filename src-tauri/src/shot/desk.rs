//! What happens on the editor's canvas: tools, gestures and keys. Nothing here draws.

use std::cell::Cell;
use std::time::{Duration, Instant};

use rune::{Key, KeyEvent, Mods, TextEdit};
use serde::{Deserialize, Serialize};

use super::doc::{square, straight, Doc, Hide, Kind, Mark, Point, Steps, Stroke, TextLook};
use super::measure::{self, ALL_SIDES};
use super::settings::Style;
use super::{Picture, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Select,
    Arrow,
    Text,
    Rectangle,
    Oval,
    Line,
    Free,
    Highlight,
    Blur,
    Spotlight,
    Counter,
    Magnifier,
    Ruler,
}

/// Every tool with its name and key.
pub const TOOLS: [(Tool, &str, &str); 13] = [
    (Tool::Select, "Select", "V"),
    (Tool::Arrow, "Arrow", "A"),
    (Tool::Text, "Text", "T"),
    (Tool::Rectangle, "Rectangle", "R"),
    (Tool::Oval, "Oval", "O"),
    (Tool::Line, "Line", "L"),
    (Tool::Free, "Freehand", "P"),
    (Tool::Highlight, "Highlighter", "H"),
    (Tool::Blur, "Blur", "B"),
    (Tool::Spotlight, "Spotlight", "S"),
    (Tool::Counter, "Number", "N"),
    (Tool::Magnifier, "Magnifier", "M"),
    (Tool::Ruler, "Ruler", "U"),
];

/// What the window has to do, because it needs more than the document.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Copy,
    Save,
    SaveAs,
    Pin,
    Open,
    OpenClipboard,
    Close,
    Paste,
    Duplicate,
    Delete,
    Front,
    Undo,
    Redo,
    ResetCrop,
    Merge,
    TurnLeft,
    TurnRight,
    Resize,
    Backdrop,
    Tool(Tool),
    AddCapture,
    ReadText,
    Gif,
    Snap,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    ZoomSelection,
    CopyColor,
    CopyInk,
    CopyAverage,
    Previous,
    Next,
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Ignored,
    Done,
    Run(Command),
}

/// Where the picture sits in the window: `zoom` is points per pixel, `at` is where the picture's
/// top left pixel is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub zoom: f64,
    pub at: Point,
}

const EDGE: f64 = 28.0;

impl Camera {
    pub fn to_view(self, p: Point) -> Point {
        [self.at[0] + p[0] * self.zoom, self.at[1] + p[1] * self.zoom]
    }

    pub fn to_picture(self, v: Point) -> Point {
        [(v[0] - self.at[0]) / self.zoom, (v[1] - self.at[1]) / self.zoom]
    }

    pub fn rect(self, r: Rect) -> Rect {
        let p = self.to_view([r.x, r.y]);
        Rect::new(p[0], p[1], r.w * self.zoom, r.h * self.zoom)
    }

    /// Centres a small picture, and keeps a large one from being moved out of sight.
    /// `head` is what the style bar covers at the top.
    fn settled(mut self, frame: Rect, room: Point, head: f64) -> Self {
        for (i, (from, long)) in [(frame.x, frame.w), (frame.y, frame.h)].into_iter().enumerate() {
            let shown = long * self.zoom;
            let head = if i == 1 { head } else { 0.0 };
            let start = self.at[i] + from * self.zoom;
            let start = if shown <= room[i] - head {
                (room[i] + head - shown) / 2.0
            } else {
                start.clamp(room[i] - shown - EDGE, head + EDGE)
            };
            // On whole half points, so pixels stay sharp.
            self.at[i] = (start * 2.0).round() / 2.0 - from * self.zoom;
        }
        self
    }

    fn fit(frame: Rect, room: Point, head: f64, most: f64) -> Self {
        let zoom = ((room[0] - EDGE * 2.0) / frame.w).min((room[1] - head - EDGE * 2.0) / frame.h);
        let zoom = zoom.min(most).max(0.001);
        Self { zoom, at: [0.0; 2] }.settled(frame, room, head)
    }
}

pub struct Typing {
    before: Doc,
    pub mark: Mark,
    pub edit: TextEdit,
}

enum Doing {
    Nothing,
    New { mark: Mark, start: Point, last: Point },
    Move { id: u64, before: Doc, original: Mark, from: Point },
    Pull { id: u64, index: usize, before: Doc, original: Mark },
    Area { start: Point, last: Point },
    AreaMove { from: Point, was: Rect },
    AreaPull { index: usize, was: Rect, moved: bool },
    Pan { from: Point, was: Point },
    ZoomBox { start: Point },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    pub upright: bool,
    pub at: f64,
}

pub struct Desk {
    pub doc: Doc,
    pub steps: Steps,
    pub tool: Tool,
    pub style: Style,
    pub picked: Option<u64>,
    pub area: Option<Rect>,
    pub typing: Option<Typing>,
    /// The pointer, in view points.
    pub at: Option<Point>,
    pub guides: Vec<Guide>,
    /// What the moving drawing is lined up with now.
    pub snapped: Vec<Guide>,
    pub tolerance: u8,
    /// New ruler lines say pixels instead of points.
    pub pixels: bool,
    /// The ruler measures only across (`Some(false)`) or down (`Some(true)`).
    pub only: Option<bool>,
    /// Shift is held: the ruler takes in borders and soft edges.
    pub outer: bool,
    pub head: f64,
    camera: Cell<Camera>,
    room: Cell<Point>,
    /// Still as it was opened, so a new window size may fit it again.
    fitted: Cell<bool>,
    doing: Doing,
    space: bool,
    pub zoom_key: bool,
    digits: Option<(u8, Instant)>,
}

impl Desk {
    pub fn new(doc: Doc, style: Style) -> Self {
        Self {
            doc,
            steps: Steps::new(),
            tool: Tool::Select,
            style,
            picked: None,
            area: None,
            typing: None,
            at: None,
            guides: Vec::new(),
            snapped: Vec::new(),
            tolerance: 12,
            pixels: false,
            only: None,
            outer: false,
            head: 0.0,
            camera: Cell::new(Camera { zoom: 1.0, at: [0.0; 2] }),
            room: Cell::new([0.0; 2]),
            fitted: Cell::new(true),
            doing: Doing::Nothing,
            space: false,
            zoom_key: false,
            digits: None,
        }
    }

    /// The camera for a canvas of this size.
    pub fn look(&self, room: Point) -> Camera {
        if self.room.replace(room) != room && self.fitted.get() {
            self.camera.set(Camera::fit(self.doc.shown(), room, self.head, 1.0 / self.doc.scale()));
        }
        self.camera.set(self.camera.get().settled(self.doc.shown(), room, self.head));
        self.camera.get()
    }

    pub fn camera(&self) -> Camera {
        self.camera.get()
    }

    fn see(&self, camera: Camera) {
        self.fitted.set(false);
        self.camera.set(camera.settled(self.doc.shown(), self.room.get(), self.head));
    }

    pub fn fit(&self) {
        self.camera.set(Camera::fit(self.doc.shown(), self.room.get(), self.head, 1.0 / self.doc.scale()));
        self.fitted.set(true);
    }

    /// Changes the zoom and keeps the point at `about` where it is.
    pub fn zoom(&self, by: f64, about: Option<Point>) {
        let about = about.unwrap_or(self.room.get().map(|v| v / 2.0));
        let camera = self.camera.get();
        let p = camera.to_picture(about);
        let one = 1.0 / self.doc.scale();
        let zoom = (camera.zoom * by).clamp(one * 0.02, one * 64.0);
        self.see(Camera { zoom, at: [0, 1].map(|i| about[i] - p[i] * zoom) });
    }

    pub fn actual(&self) {
        self.zoom(1.0 / self.doc.scale() / self.camera.get().zoom, None);
    }

    pub fn pan(&self, dx: f64, dy: f64) {
        let mut camera = self.camera.get();
        camera.at = [camera.at[0] + dx, camera.at[1] + dy];
        self.see(camera);
    }

    fn look_at(&self, r: Rect, most: f64) {
        self.see(Camera::fit(r, self.room.get(), self.head, most));
    }

    /// Up close at a corner of the selection.
    fn corner(&self, p: Point) {
        let zoom = 8.0 / self.doc.scale();
        let room = self.room.get();
        self.see(Camera { zoom, at: [0, 1].map(|i| room[i] / 2.0 - p[i] * zoom) });
    }

    /// The pointer, in picture pixels.
    pub fn pointer(&self) -> Option<Point> {
        self.at.map(|v| self.camera.get().to_picture(v))
    }

    pub fn pixel(&self) -> Option<[i64; 2]> {
        self.pointer().map(|p| p.map(|v| v.floor() as i64))
    }

    /// Everything to draw, with the drawing being made or typed on top.
    pub fn marks(&self) -> Vec<Mark> {
        let hidden = self.typing.as_ref().map(|t| t.mark.id);
        let mut marks: Vec<Mark> =
            self.doc.marks.iter().filter(|m| Some(m.id) != hidden).cloned().collect();
        match (&self.doing, &self.typing) {
            (Doing::New { mark, .. }, _) if !mark.is_nothing(self.doc.scale()) => marks.push(mark.clone()),
            (_, Some(t)) => marks.push(t.shown()),
            _ => {}
        }
        marks
    }

    pub fn is_busy(&self) -> bool {
        !matches!(self.doing, Doing::Nothing)
    }

    pub fn zoom_box(&self) -> Option<Rect> {
        match self.doing {
            Doing::ZoomBox { start } => Some(Rect::between(start, self.pointer()?)),
            _ => None,
        }
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.commit();
        self.tool = tool;
        self.picked = None;
        if tool != Tool::Select {
            self.area = None;
        }
        self.only = None;
    }

    /// Changes the document as one step that can be undone.
    pub fn edit<T>(&mut self, change: impl FnOnce(&mut Doc) -> T) -> T {
        let before = self.doc.clone();
        let out = change(&mut self.doc);
        if self.doc != before {
            self.steps.keep(before);
        }
        out
    }

    /// Changes how the picked drawing looks, or else the next one.
    pub fn restyle(&mut self, change: impl Fn(&mut Style)) {
        let mut style = self.style.clone();
        let tool = self.styled_tool();
        if let Some(mark) = self.picked.and_then(|id| self.doc.mark(id)) {
            read_style(mark, tool, &mut style);
        }
        change(&mut style);
        if let Some(typing) = &mut self.typing {
            apply_style(&mut typing.mark, tool, &style);
        } else if let Some(id) = self.picked {
            self.edit(|doc| {
                if let Some(mark) = doc.mark_mut(id) {
                    apply_style(mark, tool, &style);
                }
                doc.grow();
            });
        }
        self.style = style;
    }

    /// The tool whose looks the style bar shows.
    pub fn styled_tool(&self) -> Tool {
        let mark = self.typing.as_ref().map(|t| &t.mark);
        mark.or(self.picked.and_then(|id| self.doc.mark(id))).map_or(self.tool, tool_of)
    }

    /// The looks the style bar shows: the picked drawing's, or the next one's.
    pub fn shown_style(&self) -> Style {
        let mut style = self.style.clone();
        let mark = self.typing.as_ref().map(|t| &t.mark);
        if let Some(mark) = mark.or(self.picked.and_then(|id| self.doc.mark(id))) {
            read_style(mark, self.styled_tool(), &mut style);
        }
        style
    }

    fn new_mark(&self, kind: Kind) -> Mark {
        let id = self.doc.next_id();
        let mut mark = Mark {
            id,
            kind,
            color: self.style.color(self.tool),
            size: self.style.size(self.tool),
            stroke: self.style.stroke,
            seed: id,
        };
        apply_style(&mut mark, self.tool, &self.style);
        mark
    }

    /// Adds a drawing and picks it.
    pub fn put(&mut self, kind: Kind) {
        let mark = self.new_mark(kind);
        self.put_mark(mark);
    }

    pub fn put_mark(&mut self, mut mark: Mark) {
        mark.id = self.doc.next_id();
        let id = mark.id;
        if self.edit(|doc| doc.add(mark)) {
            self.picked = Some(id);
        }
    }

    /// Puts a picture on top, in the middle of what is seen.
    pub fn put_picture(&mut self, picture: Picture) {
        let by = self.doc.scale() / f64::from(picture.scale);
        let size = [f64::from(picture.width) * by, f64::from(picture.height) * by];
        let middle = self.camera.get().to_picture(self.room.get().map(|v| v / 2.0));
        let rect = Rect::new(
            (middle[0] - size[0] / 2.0).round(),
            (middle[1] - size[1] / 2.0).round(),
            size[0],
            size[1],
        );
        self.set_tool(Tool::Select);
        self.put(Kind::Overlay { rect, picture, clear: 10 });
    }

    fn near(&self) -> f64 {
        6.0 / self.camera.get().zoom
    }

    fn handle_at(&self, points: &[Point], p: Point) -> Option<usize> {
        let near = 9.0 / self.camera.get().zoom;
        // The last drawn is on top.
        (0..points.len()).rev().find(|i| super::doc::distance(points[*i], p) <= near)
    }

    pub fn press(&mut self, v: Point, mods: Mods, clicks: u32, second: bool) {
        self.at = Some(v);
        self.outer = mods.shift;
        let p = self.camera.get().to_picture(v);
        self.commit();
        self.digits = None;
        if second || self.space {
            self.doing = Doing::Pan { from: v, was: self.camera.get().at };
            return;
        }
        if self.zoom_key {
            self.doing = Doing::ZoomBox { start: p };
            return;
        }
        // The shape points of the picked drawing come first, whatever the tool.
        if let Some(mark) = self.picked.and_then(|id| self.doc.mark(id)).cloned() {
            if let Some(index) = self.handle_at(&mark.handles(), p) {
                let before = self.doc.clone();
                self.doing = Doing::Pull { id: mark.id, index, before, original: mark };
                return;
            }
            if self.tool != Tool::Select && mark.hit(p, self.near(), self.doc.scale()) {
                return self.start_move(mark, p, mods, clicks);
            }
        }
        let (style, mark) = (&self.style, |kind| self.new_mark(kind));
        let r = Rect::new(p[0], p[1], 0.0, 0.0);
        let mark = match self.tool {
            Tool::Select => return self.press_select(p, mods, clicks),
            Tool::Text => {
                let hit = self.doc.hit(p, self.near()).and_then(|id| self.doc.mark(id));
                if let Some(old) = hit.filter(|m| matches!(m.kind, Kind::Text { .. })).cloned() {
                    return self.type_in(old);
                }
                let half = style.size(Tool::Text) * self.doc.scale() * 0.6;
                let kind = Kind::Text { at: [p[0], p[1] - half], text: String::new(), look: style.look };
                let mark = mark(kind);
                return self.type_in(mark);
            }
            Tool::Counter => {
                let number = self.doc.next_number();
                self.put(Kind::Counter { at: p, number });
                if let Some(mark) = self.picked.and_then(|id| self.doc.mark(id)).cloned() {
                    self.start_move(mark, p, Mods::NONE, 1);
                }
                return;
            }
            Tool::Arrow => mark(Kind::Arrow { from: p, to: p, bend: None, head: style.head }),
            Tool::Line => mark(Kind::Line { from: p, to: p }),
            Tool::Ruler => mark(Kind::Ruler { from: whole(p), to: whole(p), pixels: self.pixels }),
            Tool::Rectangle => mark(Kind::Rectangle { rect: r, fill: style.fill }),
            Tool::Oval => mark(Kind::Oval { rect: r, fill: style.fill }),
            Tool::Free => mark(Kind::Free { points: vec![p] }),
            Tool::Highlight => mark(Kind::Highlight { points: vec![p] }),
            Tool::Blur => mark(Kind::Hide {
                rect: r,
                how: style.hide,
                strength: style.strength,
                words: Vec::new(),
            }),
            Tool::Spotlight => mark(Kind::Spotlight { rect: r, dark: style.dark }),
            Tool::Magnifier => mark(Kind::Magnifier { from: p, at: p, radius: 1.0, zoom: style.zoom }),
        };
        self.picked = None;
        self.doing = Doing::New { mark, start: p, last: p };
    }

    fn press_select(&mut self, p: Point, mods: Mods, clicks: u32) {
        if let Some(area) = self.area {
            if let Some(index) = self.handle_at(&super::doc::corners(area), p) {
                self.doing = Doing::AreaPull { index, was: area, moved: false };
                return;
            }
        }
        if mods.cmd {
            // The even-coloured thing under the pointer.
            let at = p.map(|v| v.floor() as i64);
            self.picked = None;
            self.area = measure::object(&self.doc.base, at, self.tolerance);
            return;
        }
        if let Some(mark) = self.doc.hit(p, self.near()).and_then(|id| self.doc.mark(id)).cloned() {
            self.area = None;
            return self.start_move(mark, p, mods, clicks);
        }
        self.picked = None;
        if let Some(area) = self.area.filter(|a| a.contains(p) && !mods.shift) {
            self.doing = Doing::AreaMove { from: p, was: area };
            return;
        }
        self.area = None;
        self.doing = Doing::Area { start: p, last: p };
    }

    fn start_move(&mut self, mut mark: Mark, p: Point, mods: Mods, clicks: u32) {
        if clicks >= 2 && matches!(mark.kind, Kind::Text { .. }) {
            return self.type_in(mark);
        }
        let before = self.doc.clone();
        if mods.alt {
            mark.id = self.doc.next_id();
            self.doc.marks.push(mark.clone());
        }
        self.picked = Some(mark.id);
        self.doing = Doing::Move { id: mark.id, before, original: mark, from: p };
    }

    fn type_in(&mut self, mark: Mark) {
        let Kind::Text { text, .. } = &mark.kind else { return };
        let mut edit = TextEdit::new(text.clone());
        edit.anchor = 0;
        edit.focus = text.len();
        edit.focused = true;
        self.picked = None;
        self.typing = Some(Typing { before: self.doc.clone(), mark, edit });
    }

    /// Ends typing and keeps the text. An empty text is removed.
    pub fn commit(&mut self) {
        let Some(typing) = self.typing.take() else { return };
        let mark = typing.shown();
        let id = mark.id;
        let empty = mark.is_nothing(self.doc.scale());
        match self.doc.marks.iter().position(|m| m.id == id) {
            Some(at) if empty => drop(self.doc.marks.remove(at)),
            Some(at) => self.doc.marks[at] = mark,
            None if empty => return,
            None => self.doc.marks.push(mark),
        }
        self.doc.grow();
        if !empty {
            self.picked = Some(id);
        }
        if self.doc != typing.before {
            self.steps.keep(typing.before);
        }
    }

    pub fn drag(&mut self, v: Point, mods: Mods) {
        let was = self.pointer();
        self.at = Some(v);
        let p = self.camera.get().to_picture(v);
        let step = was.map_or([0.0; 2], |w| [p[0] - w[0], p[1] - w[1]]);
        let near = self.near();
        match &mut self.doing {
            Doing::Nothing => {}
            Doing::Pan { from, was } => {
                let at = [was[0] + v[0] - from[0], was[1] + v[1] - from[1]];
                self.see(Camera { at, ..self.camera.get() });
            }
            Doing::New { mark, start, last } => {
                if self.space {
                    // Space moves what is being drawn.
                    *start = [start[0] + step[0], start[1] + step[1]];
                    *mark = mark.moved(step[0], step[1]);
                    *last = p;
                    return;
                }
                *last = p;
                let mut like = Vec::new();
                if self.style.snap {
                    like = sizes(&self.doc, mark);
                }
                draw_to(mark, *start, p, mods, &like, near);
            }
            Doing::Move { id, original, from, .. } => {
                let (id, original) = (*id, original.clone());
                let mut to = [p[0] - from[0], p[1] - from[1]];
                if mods.shift {
                    let flat = straight([0.0; 2], to);
                    to = flat;
                }
                self.snapped.clear();
                if self.style.snap && !mods.cmd && !mods.shift {
                    let (by, lines) = snap(&self.doc, &original.moved(to[0], to[1]), near);
                    to = [to[0] + by[0], to[1] + by[1]];
                    self.snapped = lines;
                }
                if let Some(mark) = self.doc.mark_mut(id) {
                    *mark = original.moved(to[0], to[1]);
                }
            }
            Doing::Pull { id, index, original, .. } => {
                let pulled = original.pulled(*index, p, mods.shift);
                if let Some(mark) = self.doc.marks.iter_mut().find(|m| m.id == *id) {
                    *mark = pulled;
                }
            }
            Doing::Area { start, last } => {
                if self.space {
                    *start = [start[0] + step[0], start[1] + step[1]];
                }
                *last = p;
                let to = if mods.shift { square(*start, p) } else { p };
                let area = pixels_between(*start, to).overlap(&self.doc.frame);
                self.area = match area {
                    Some(a) if mods.alt => {
                        measure::tighten(&self.doc.base, a, self.tolerance, ALL_SIDES).or(area)
                    }
                    _ => area,
                };
            }
            Doing::AreaMove { from, was } => {
                let f = self.doc.frame;
                let x = (was.x + p[0] - from[0]).round().clamp(f.x, (f.right() - was.w).max(f.x));
                let y = (was.y + p[1] - from[1]).round().clamp(f.y, (f.bottom() - was.h).max(f.y));
                self.area = Some(Rect::new(x, y, was.w, was.h));
            }
            Doing::AreaPull { index, was, moved } => {
                *moved = true;
                let r = super::doc::pull(*was, *index, whole(p), mods.shift).snapped();
                self.area = r.overlap(&self.doc.frame).or(self.area);
            }
            Doing::ZoomBox { .. } => {}
        }
    }

    pub fn release(&mut self, mods: Mods) {
        self.snapped.clear();
        match std::mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::New { mark, start, .. } => self.finish_new(mark, start),
            Doing::Move { before, .. } | Doing::Pull { before, .. } => {
                self.doc.grow();
                if self.doc != before {
                    self.steps.keep(before);
                }
            }
            // A click on an edge, without a drag, closes that edge on what is inside.
            Doing::AreaPull { index, was, moved: false } if index % 2 == 1 => {
                let mut sides = [false; 4];
                sides[[1, 2, 3, 0][index / 2]] = true;
                self.area = measure::tighten(&self.doc.base, was, self.tolerance, sides).or(Some(was));
            }
            Doing::Area { .. } if self.area.is_some_and(|a| a.w < 2.0 && a.h < 2.0) => self.area = None,
            Doing::ZoomBox { start } => {
                let Some(p) = self.pointer() else { return };
                let r = Rect::between(start, p);
                if r.w * self.camera.get().zoom < 8.0 || r.h * self.camera.get().zoom < 8.0 {
                    self.zoom(if mods.alt { 0.5 } else { 2.0 }, self.at);
                } else {
                    self.look_at(r, 64.0 / self.doc.scale());
                }
            }
            _ => {}
        }
    }

    fn finish_new(&mut self, mut mark: Mark, start: Point) {
        let scale = self.doc.scale();
        match &mut mark.kind {
            // A click with the magnifier shows what is under it, beside it.
            Kind::Magnifier { at, radius, .. } if *radius < 12.0 * scale => {
                *radius = 60.0 * scale;
                *at = [start[0] + 110.0 * scale, start[1] + 70.0 * scale];
            }
            // A click with the ruler keeps what it shows.
            Kind::Ruler { from, to, .. } if super::doc::distance(*from, *to) < 2.0 => {
                let lines = self.ruler();
                let before = self.doc.clone();
                for (a, b) in lines {
                    let line = self.new_mark(Kind::Ruler { from: a, to: b, pixels: self.pixels });
                    self.doc.add(line);
                }
                if self.doc != before {
                    self.steps.keep(before);
                }
                return;
            }
            _ => {}
        }
        self.put_mark(mark);
    }

    /// The lines the ruler shows at the pointer.
    pub fn ruler(&self) -> Vec<(Point, Point)> {
        let Some([x, y]) = self.pixel() else { return Vec::new() };
        let Some(r) = measure::edges(&self.doc.base, [x, y], self.tolerance, self.outer) else {
            return Vec::new();
        };
        let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
        let mut lines = Vec::new();
        if self.only != Some(true) {
            lines.push(([r.x, y], [r.right(), y]));
        }
        if self.only != Some(false) {
            lines.push(([x, r.y], [x, r.bottom()]));
        }
        lines
    }

    /// Stops what is going on, one thing at a time. `false` when nothing was.
    fn escape(&mut self) -> bool {
        match std::mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::Nothing => {}
            Doing::Move { before, .. } | Doing::Pull { before, .. } => {
                self.doc = before;
                self.snapped.clear();
                return true;
            }
            Doing::Area { .. } => {
                self.area = None;
                return true;
            }
            Doing::AreaMove { was, .. } | Doing::AreaPull { was, .. } => {
                self.area = Some(was);
                return true;
            }
            _ => return true,
        }
        if self.typing.is_some() {
            self.commit();
        } else if self.picked.is_some() {
            self.picked = None;
        } else if self.area.is_some() {
            self.area = None;
        } else if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
        } else {
            return false;
        }
        true
    }

    /// The window lost the pointer in the middle of a drag.
    pub fn cancel(&mut self) {
        if self.is_busy() {
            self.escape();
        }
    }

    pub fn undo(&mut self) {
        if self.typing.is_some() {
            return self.commit();
        }
        if self.steps.undo(&mut self.doc) {
            self.changed();
        }
    }

    pub fn redo(&mut self) {
        self.commit();
        if self.steps.redo(&mut self.doc) {
            self.changed();
        }
    }

    /// After the document became another one: drops what no longer exists.
    fn changed(&mut self) {
        self.picked = self.picked.filter(|id| self.doc.mark(*id).is_some());
        self.area = self.area.and_then(|a| a.overlap(&self.doc.frame));
        if self.fitted.get() {
            self.fit();
        }
    }

    pub fn crop(&mut self) {
        if let Some(area) = self.area.take() {
            self.edit(|doc| doc.crop(area));
            self.changed();
        }
    }

    /// Runs a change of the whole picture and shows it from the start.
    pub fn whole(&mut self, change: impl FnOnce(&mut Doc)) {
        self.commit();
        self.edit(change);
        self.area = None;
        self.changed();
    }

    fn cover(&mut self, how: Hide) {
        let Some(rect) = self.area else { return };
        let tool = std::mem::replace(&mut self.tool, Tool::Blur);
        let mut mark = self.new_mark(Kind::Hide { rect, how, strength: self.style.strength, words: Vec::new() });
        self.tool = tool;
        if let Kind::Hide { how: h, .. } = &mut mark.kind {
            *h = how;
        }
        self.edit(|doc| doc.add(mark));
        self.area = None;
    }

    pub fn delete(&mut self) {
        if let Some(id) = self.picked.take() {
            self.edit(|doc| doc.marks.retain(|m| m.id != id));
        } else {
            self.cover(Hide::Erase);
        }
    }

    pub fn duplicate(&mut self) {
        if let Some(mark) = self.picked.and_then(|id| self.doc.mark(id)) {
            let by = 14.0 * self.doc.scale();
            let copy = mark.moved(by, by);
            self.put_mark(copy);
        }
    }

    fn arrow(&mut self, dx: f64, dy: f64, mods: Mods) {
        let by = if mods.shift { 10.0 } else { 1.0 };
        let (dx, dy) = (dx * by, dy * by);
        if let Some(id) = self.picked {
            self.edit(|doc| {
                if let Some(mark) = doc.mark_mut(id) {
                    *mark = mark.moved(dx, dy);
                }
                doc.grow();
            });
        } else if let Some(a) = self.area {
            let r = if mods.cmd {
                Rect::new(a.x, a.y, (a.w + dx).max(1.0), (a.h + dy).max(1.0))
            } else {
                a.moved(dx, dy)
            };
            // Moving stops at the edge; the size stays.
            self.area = r.overlap(&self.doc.frame).filter(|o| mods.cmd || (o.w, o.h) == (a.w, a.h)).or(self.area);
        } else if self.tool == Tool::Ruler {
            let only = Some(dy != 0.0);
            self.only = if self.only == only { None } else { only };
        } else {
            self.pan(-dx * 40.0, -dy * 40.0);
        }
    }

    fn digit(&mut self, n: u8) -> Answer {
        let Some(id) = self.picked else { return Answer::Ignored };
        let earlier = self.digits.filter(|(_, when)| when.elapsed() < Duration::from_millis(1200));
        let known = self.edit(|doc| {
            match doc.mark_mut(id).map(|m| &mut m.kind) {
                Some(Kind::Counter { number, .. }) => {
                    // Two digits typed quickly make one number.
                    *number = earlier.map_or(n, |(first, _)| first * 10 + n);
                }
                Some(Kind::Spotlight { dark, .. }) => *dark = n.max(1),
                Some(Kind::Overlay { clear, .. }) => *clear = if n == 0 { 10 } else { n },
                Some(Kind::Hide { strength, .. }) => *strength = if n == 0 { 10 } else { n },
                _ => return false,
            }
            true
        });
        self.digits = if earlier.is_some() || n == 0 { None } else { Some((n, Instant::now())) };
        if known { Answer::Done } else { Answer::Ignored }
    }

    pub fn key(&mut self, event: &KeyEvent) -> Answer {
        use Answer::{Done, Ignored, Run};
        let mods = event.mods;
        // Keys the text field leaves, such as an arrow at its end, are not for the picture.
        if self.typing.is_some() && !matches!(event.key, Key::Escape | Key::Command(_)) {
            return Ignored;
        }
        match &event.key {
            Key::Escape => return if self.escape() { Done } else { Run(Command::Close) },
            Key::Tab => return Run(if mods.shift { Command::CopyInk } else { Command::CopyColor }),
            Key::Enter if mods.cmd => self.convert(),
            Key::Enter => {
                if self.area.is_none() {
                    return Ignored;
                }
                self.crop();
            }
            Key::Delete | Key::Backspace => self.delete(),
            Key::Left => self.arrow(-1.0, 0.0, mods),
            Key::Right => self.arrow(1.0, 0.0, mods),
            Key::Up => self.arrow(0.0, -1.0, mods),
            Key::Down => self.arrow(0.0, 1.0, mods),
            Key::Command(c) => return self.command(*c, mods),
            Key::Text(t) => return self.letter(t, mods),
            _ => return Ignored,
        }
        Done
    }

    fn command(&mut self, c: char, mods: Mods) -> Answer {
        Answer::Run(match (c, mods.shift) {
            ('c', _) => Command::Copy,
            ('s', false) => Command::Save,
            ('s', true) => Command::SaveAs,
            ('p', false) => Command::Pin,
            ('o', _) => Command::Open,
            ('v', false) => Command::Paste,
            ('v', true) => Command::OpenClipboard,
            ('w', _) => Command::Close,
            ('d', _) => Command::Duplicate,
            ('z', false) => Command::Undo,
            ('z', true) | ('y', _) => Command::Redo,
            ('r', true) => Command::Merge,
            ('=' | '+', _) => Command::ZoomIn,
            ('-' | '_', _) => Command::ZoomOut,
            ('0', _) => Command::Actual,
            ('1', _) => Command::Fit,
            ('2', _) => Command::ZoomSelection,
            ('[' | '{', _) => Command::Previous,
            (']' | '}', _) => Command::Next,
            ('a', _) => {
                self.set_tool(Tool::Select);
                self.area = Some(self.doc.frame);
                return Answer::Done;
            }
            ('r', false) => {
                if let Some(id) = self.picked {
                    self.edit(|doc| {
                        if let Some(m) = doc.mark_mut(id) {
                            m.seed = m.seed.wrapping_mul(31).wrapping_add(7) % 1_000_003;
                        }
                    });
                }
                return Answer::Done;
            }
            _ => return Answer::Ignored,
        })
    }

    fn letter(&mut self, t: &str, mods: Mods) -> Answer {
        if mods.alt {
            // Option + S and Option + D type these on the usual layouts.
            let upright = match t {
                "s" | "S" | "ß" | "Í" => true,
                "d" | "D" | "∂" | "Î" => false,
                _ => return Answer::Ignored,
            };
            let Some(p) = self.pointer() else { return Answer::Done };
            let at = p[usize::from(!upright)].round();
            // Again near a guide takes it away.
            let near = self.near();
            let count = self.guides.len();
            self.guides.retain(|g| g.upright != upright || (g.at - at).abs() > near);
            if self.guides.len() == count {
                self.guides.push(Guide { upright, at });
            }
            return Answer::Done;
        }
        if let Ok(n) = t.parse::<u8>() {
            return self.digit(n);
        }
        let t = t.to_lowercase();
        match t.as_str() {
            " " => {
                self.space = true;
                return Answer::Done;
            }
            "z" => {
                self.zoom_key = true;
                return Answer::Done;
            }
            "[" | "]" => {
                let by = if t == "[" { -1.0 } else { 1.0 };
                if self.picked.is_none() && self.area.is_some() {
                    self.pad(by * if mods.shift { 10.0 } else { 1.0 });
                } else {
                    let tool = self.styled_tool();
                    self.restyle(|s| {
                        let size = (s.size(tool) + by * if tool == Tool::Text { 2.0 } else { 1.0 }).clamp(1.0, 200.0);
                        s.sizes.insert(tool, size);
                    });
                }
                return Answer::Done;
            }
            "{" | "}" if self.area.is_some() => {
                self.pad(if t == "{" { -10.0 } else { 10.0 });
                return Answer::Done;
            }
            _ => {}
        }
        if let Some(area) = self.area {
            match t.as_str() {
                "a" => {
                    self.area = measure::tighten(&self.doc.base, area, self.tolerance, ALL_SIDES).or(Some(area));
                    return Answer::Done;
                }
                "b" => {
                    let how = if self.style.hide == Hide::Erase { Hide::Blur } else { self.style.hide };
                    self.cover(how);
                    return Answer::Done;
                }
                "c" => return Answer::Run(Command::CopyAverage),
                "t" => return Answer::Run(Command::ReadText),
                "q" => {
                    self.corner([area.x, area.y]);
                    return Answer::Done;
                }
                "w" => {
                    self.corner([area.right(), area.bottom()]);
                    return Answer::Done;
                }
                _ => {}
            }
        }
        match TOOLS.iter().find(|(_, _, key)| key.eq_ignore_ascii_case(&t)) {
            Some((tool, _, _)) => {
                self.set_tool(*tool);
                Answer::Done
            }
            None => Answer::Ignored,
        }
    }

    pub fn key_up(&mut self, event: &KeyEvent) {
        if let Key::Text(t) = &event.key {
            match t.to_lowercase().as_str() {
                " " => self.space = false,
                "z" => self.zoom_key = false,
                _ => {}
            }
        }
    }

    /// The window lost the keyboard, so no release will come for held keys.
    pub fn let_go(&mut self) {
        self.space = false;
        self.zoom_key = false;
        self.at = None;
    }

    pub fn is_panning(&self) -> bool {
        self.space || matches!(self.doing, Doing::Pan { .. })
    }

    /// Makes the selection larger or smaller on every side.
    pub fn pad(&mut self, by: f64) {
        if let Some(a) = self.area {
            if a.w + by * 2.0 >= 1.0 && a.h + by * 2.0 >= 1.0 {
                let r = Rect::new(a.x - by, a.y - by, a.w + by * 2.0, a.h + by * 2.0);
                self.area = r.overlap(&self.doc.frame);
            }
        }
    }

    pub fn zoom_selection(&self) {
        let picked = self.picked.and_then(|id| self.doc.mark(id)).map(|m| m.bounds(self.doc.scale()));
        if let Some(r) = self.area.or(picked) {
            self.look_at(r, 64.0 / self.doc.scale());
        }
    }

    /// Cmd + Return: a ruler becomes an arrow, anything else gets the next kind of line.
    fn convert(&mut self) {
        let Some(id) = self.picked else { return };
        let head = self.style.head;
        self.edit(|doc| {
            let Some(mark) = doc.mark_mut(id) else { return };
            if let Kind::Ruler { from, to, .. } = mark.kind {
                mark.kind = Kind::Arrow { from, to, bend: None, head };
            } else {
                mark.stroke = match mark.stroke {
                    Stroke::Plain => Stroke::Dashed,
                    Stroke::Dashed => Stroke::Hand,
                    Stroke::Hand => Stroke::Plain,
                };
            }
        });
    }
}

impl Typing {
    /// The text as typed so far.
    pub fn shown(&self) -> Mark {
        let mut mark = self.mark.clone();
        if let Kind::Text { text, .. } = &mut mark.kind {
            *text = self.edit.text_with_preedit().to_string();
        }
        mark
    }

    pub fn look(&self) -> TextLook {
        match self.mark.kind {
            Kind::Text { look, .. } => look,
            _ => TextLook::Plain,
        }
    }
}

fn whole(p: Point) -> Point {
    p.map(f64::round)
}

/// Every pixel from one point to the other, both included.
fn pixels_between(a: Point, b: Point) -> Rect {
    let r = Rect::between(a, b);
    let (x, y) = (r.x.floor(), r.y.floor());
    Rect::new(x, y, (r.right().ceil() - x).max(1.0), (r.bottom().ceil() - y).max(1.0))
}

pub fn tool_of(mark: &Mark) -> Tool {
    match mark.kind {
        Kind::Arrow { .. } => Tool::Arrow,
        Kind::Line { .. } => Tool::Line,
        Kind::Rectangle { .. } => Tool::Rectangle,
        Kind::Oval { .. } => Tool::Oval,
        Kind::Free { .. } => Tool::Free,
        Kind::Highlight { .. } => Tool::Highlight,
        Kind::Text { .. } => Tool::Text,
        Kind::Hide { .. } => Tool::Blur,
        Kind::Spotlight { .. } => Tool::Spotlight,
        Kind::Counter { .. } => Tool::Counter,
        Kind::Magnifier { .. } => Tool::Magnifier,
        Kind::Ruler { .. } => Tool::Ruler,
        Kind::Overlay { .. } => Tool::Select,
    }
}

fn read_style(mark: &Mark, tool: Tool, style: &mut Style) {
    style.set_color(tool, mark.color);
    style.stroke = mark.stroke;
    style.sizes.insert(tool, mark.size);
    match &mark.kind {
        Kind::Arrow { head, .. } => style.head = *head,
        Kind::Rectangle { fill, .. } | Kind::Oval { fill, .. } => style.fill = *fill,
        Kind::Text { look, .. } => style.look = *look,
        Kind::Hide { how, strength, .. } => (style.hide, style.strength) = (*how, *strength),
        Kind::Spotlight { dark, .. } => style.dark = *dark,
        Kind::Magnifier { zoom, .. } => style.zoom = *zoom,
        _ => {}
    }
}

fn apply_style(mark: &mut Mark, tool: Tool, style: &Style) {
    mark.color = style.color(tool);
    mark.stroke = style.stroke;
    mark.size = style.size(tool);
    match &mut mark.kind {
        Kind::Arrow { head, .. } => *head = style.head,
        Kind::Rectangle { fill, .. } | Kind::Oval { fill, .. } => *fill = style.fill,
        Kind::Text { look, .. } => *look = style.look,
        Kind::Hide { how, strength, .. } => (*how, *strength) = (style.hide, style.strength),
        Kind::Spotlight { dark, .. } => *dark = style.dark,
        Kind::Magnifier { zoom, .. } => *zoom = style.zoom,
        _ => {}
    }
}

/// Shapes the drawing being made for a pointer at `p`.
fn draw_to(mark: &mut Mark, start: Point, p: Point, mods: Mods, like: &[[f64; 2]], near: f64) {
    let line = if mods.shift { straight(start, p) } else { p };
    let mut corner = if mods.shift { square(start, p) } else { p };
    if !mods.shift {
        // The same width or height as another shape, when nearly so.
        for i in 0..2 {
            let long = (corner[i] - start[i]).abs();
            if let Some(same) = like.iter().map(|s| s[i]).find(|s| (s - long).abs() < near) {
                corner[i] = start[i] + same.copysign(corner[i] - start[i]);
            }
        }
    }
    let boxed = Rect::between(start, corner);
    match &mut mark.kind {
        Kind::Arrow { from, to, .. } => {
            // Cmd turns it round.
            (*from, *to) = if mods.cmd { (line, start) } else { (start, line) };
        }
        Kind::Line { from, to } => (*from, *to) = (start, line),
        Kind::Ruler { from, to, .. } => {
            // Measuring is nearly always straight across or down.
            let end = if mods.shift { p } else { nearly_flat(start, p) };
            (*from, *to) = (whole(start), whole(end));
        }
        Kind::Rectangle { rect, .. } | Kind::Oval { rect, .. } => *rect = boxed,
        Kind::Hide { rect, .. } | Kind::Spotlight { rect, .. } => *rect = pixels_between(start, corner),
        Kind::Free { points } | Kind::Highlight { points } => {
            if mods.shift {
                points.truncate(1);
                points.push(line);
            } else if points.last().is_none_or(|q| super::doc::distance(*q, p) >= near / 3.0) {
                points.push(p);
            }
        }
        Kind::Magnifier { at, radius, .. } => {
            *at = start;
            *radius = super::doc::distance(start, p).max(1.0);
        }
        _ => {}
    }
}

fn nearly_flat(a: Point, b: Point) -> Point {
    let (dx, dy) = ((b[0] - a[0]).abs(), (b[1] - a[1]).abs());
    if dy < dx * 0.15 {
        [b[0], a[1]]
    } else if dx < dy * 0.15 {
        [a[0], b[1]]
    } else {
        b
    }
}

/// The sizes of the other drawings of the same kind.
fn sizes(doc: &Doc, mark: &Mark) -> Vec<[f64; 2]> {
    let tool = tool_of(mark);
    let boxes = doc.marks.iter().filter(|m| tool_of(m) == tool && m.id != mark.id);
    boxes.map(|m| m.outline(doc.scale())).map(|r| [r.w, r.h]).collect()
}

/// How far to move `mark` so an edge or its middle meets another's, and the lines they meet on.
fn snap(doc: &Doc, mark: &Mark, near: f64) -> ([f64; 2], Vec<Guide>) {
    let scale = doc.scale();
    let own = mark.outline(scale);
    let mut others: Vec<Rect> = doc.marks.iter().filter(|m| m.id != mark.id).map(|m| m.outline(scale)).collect();
    others.push(doc.frame);
    let lines = |r: &Rect, i: usize| {
        let (from, long) = if i == 0 { (r.x, r.w) } else { (r.y, r.h) };
        [from, from + long / 2.0, from + long]
    };
    let (mut by, mut guides) = ([0.0; 2], Vec::new());
    for i in 0..2 {
        let mine = lines(&own, i);
        let best = others
            .iter()
            .flat_map(|r| lines(r, i))
            .flat_map(|to| mine.map(|from| (to - from, to)))
            .filter(|(d, _)| d.abs() < near)
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
        if let Some((d, at)) = best {
            by[i] = d;
            guides.push(Guide { upright: i == 0, at });
        }
    }
    (by, guides)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: Mods = Mods { cmd: true, ..Mods::NONE };
    const SHIFT: Mods = Mods { shift: true, ..Mods::NONE };
    const ALT: Mods = Mods { alt: true, ..Mods::NONE };

    /// A dark 20 × 10 box at 30, 20 on a white 200 × 100 page, one point to a pixel, at 0, 0.
    fn desk() -> Desk {
        let rgba = (0..200 * 100)
            .flat_map(|i| {
                let (x, y) = (i % 200, i / 200);
                if (30..50).contains(&x) && (20..30).contains(&y) { [20, 20, 20, 255] } else { [255; 4] }
            })
            .collect();
        let mut style = Style { snap: false, ..Style::default() };
        style.sizes.insert(Tool::Text, 10.0);
        let d = Desk::new(Doc::new(Picture::new(200, 100, 1.0, rgba).unwrap()), style);
        d.look([200.0, 100.0]);
        d.actual();
        assert_eq!(d.look([200.0, 100.0]), Camera { zoom: 1.0, at: [0.0; 2] });
        d
    }

    fn pull(d: &mut Desk, a: Point, b: Point, mods: Mods) {
        d.press(a, mods, 1, false);
        d.drag([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0], mods);
        d.drag(b, mods);
        d.release(mods);
    }

    fn press(d: &mut Desk, key: Key, mods: Mods) -> Answer {
        d.key(&KeyEvent { key, mods })
    }

    fn letter(d: &mut Desk, t: &str) -> Answer {
        press(d, Key::Text(t.into()), Mods::NONE)
    }

    #[test]
    fn a_drag_draws_and_undo_takes_it_away() {
        let mut d = desk();
        letter(&mut d, "a");
        pull(&mut d, [10.0, 10.0], [60.0, 40.0], Mods::NONE);
        assert!(matches!(d.doc.marks[0].kind, Kind::Arrow { from: [10.0, 10.0], to: [60.0, 40.0], .. }));
        assert_eq!(d.picked, Some(1));
        d.undo();
        assert!(d.doc.marks.is_empty() && d.picked.is_none());
        d.redo();
        assert_eq!(d.doc.marks.len(), 1);
        pull(&mut d, [100.0, 50.0], [100.5, 50.0], Mods::NONE);
        assert_eq!(d.doc.marks.len(), 1, "a click draws nothing");
        assert!(d.steps.undo(&mut d.doc) && !d.steps.can_undo(), "and is no step");
    }

    #[test]
    fn cmd_turns_an_arrow_round_and_shift_keeps_it_straight() {
        let mut d = desk();
        d.set_tool(Tool::Arrow);
        pull(&mut d, [10.0, 10.0], [60.0, 14.0], Mods { cmd: true, shift: true, ..Mods::NONE });
        let Kind::Arrow { from, to, .. } = d.doc.marks[0].kind else { panic!() };
        assert_eq!((from[1], to), (10.0, [10.0, 10.0]));
    }

    #[test]
    fn drawings_are_moved_copied_and_pulled() {
        let mut d = desk();
        d.set_tool(Tool::Rectangle);
        pull(&mut d, [60.0, 40.0], [100.0, 80.0], Mods::NONE);
        d.set_tool(Tool::Select);
        pull(&mut d, [60.0, 60.0], [70.0, 60.0], Mods::NONE);
        assert_eq!(d.doc.marks[0].outline(1.0), Rect::new(70.0, 40.0, 40.0, 40.0));
        pull(&mut d, [110.0, 80.0], [120.0, 90.0], Mods::NONE);
        assert_eq!(d.doc.marks[0].outline(1.0), Rect::new(70.0, 40.0, 50.0, 50.0));
        pull(&mut d, [70.0, 50.0], [80.0, 50.0], ALT);
        assert_eq!((d.doc.marks.len(), d.picked), (2, Some(2)));
        d.undo();
        assert_eq!((d.doc.marks.len(), d.picked), (1, None));
    }

    #[test]
    fn escape_goes_back_one_thing_at_a_time() {
        let mut d = desk();
        d.set_tool(Tool::Line);
        pull(&mut d, [10.0, 80.0], [60.0, 80.0], Mods::NONE);
        let before = d.doc.clone();
        d.press([30.0, 80.0], Mods::NONE, 1, false);
        d.drag([30.0, 50.0], Mods::NONE);
        assert_ne!(d.doc, before);
        assert_eq!(press(&mut d, Key::Escape, Mods::NONE), Answer::Done);
        assert_eq!(d.doc, before);
        press(&mut d, Key::Escape, Mods::NONE);
        assert_eq!((d.picked, d.tool), (None, Tool::Line));
        press(&mut d, Key::Escape, Mods::NONE);
        assert_eq!(d.tool, Tool::Select);
        assert_eq!(press(&mut d, Key::Escape, Mods::NONE), Answer::Run(Command::Close));
    }

    #[test]
    fn a_selection_tightens_grows_crops_and_comes_back() {
        let mut d = desk();
        pull(&mut d, [5.0, 5.0], [80.0, 60.0], Mods::NONE);
        letter(&mut d, "a");
        let box_ = Rect::new(30.0, 20.0, 20.0, 10.0);
        assert_eq!(d.area, Some(box_));
        letter(&mut d, "]");
        assert_eq!(d.area, Some(Rect::new(29.0, 19.0, 22.0, 12.0)));
        press(&mut d, Key::Right, SHIFT);
        press(&mut d, Key::Down, CMD);
        assert_eq!(d.area, Some(Rect::new(39.0, 19.0, 22.0, 13.0)));
        press(&mut d, Key::Enter, Mods::NONE);
        assert_eq!((d.doc.frame, d.area), (Rect::new(39.0, 19.0, 22.0, 13.0), None));
        d.whole(Doc::reset_crop);
        assert_eq!(d.doc.frame.w, 200.0);
        pull(&mut d, [5.0, 5.0], [80.0, 60.0], ALT);
        assert_eq!(d.area, Some(box_), "Option closes in while dragging");
    }

    #[test]
    fn a_click_on_one_edge_moves_only_that_edge() {
        let mut d = desk();
        pull(&mut d, [5.0, 5.0], [80.0, 60.0], Mods::NONE);
        d.press([5.0, 32.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        assert_eq!(d.area, Some(Rect::new(30.0, 5.0, 50.0, 55.0)));
        d.press([55.0, 60.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        assert_eq!(d.area, Some(Rect::new(30.0, 5.0, 50.0, 25.0)));
    }

    #[test]
    fn a_selection_never_leaves_the_picture() {
        let mut d = desk();
        pull(&mut d, [150.0, 50.0], [400.0, 300.0], Mods::NONE);
        assert_eq!(d.area, Some(Rect::new(150.0, 50.0, 50.0, 50.0)));
        press(&mut d, Key::Right, Mods::NONE);
        assert_eq!(d.area.unwrap().w, 50.0);
        pull(&mut d, [170.0, 70.0], [100.0, 0.0], Mods::NONE);
        assert_eq!(d.area, Some(Rect::new(80.0, 0.0, 50.0, 50.0)));
        press(&mut d, Key::Delete, Mods::NONE);
        assert!(matches!(d.doc.marks[0].kind, Kind::Hide { how: Hide::Erase, .. }));
    }

    #[test]
    fn cmd_click_selects_the_thing_under_the_pointer() {
        let mut d = desk();
        d.press([35.0, 25.0], CMD, 1, false);
        assert_eq!(d.area, Some(Rect::new(30.0, 20.0, 20.0, 10.0)));
    }

    #[test]
    fn typed_text_stays_and_empty_text_goes() {
        let mut d = desk();
        d.set_tool(Tool::Text);
        d.press([100.0, 50.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        d.commit();
        assert!(d.doc.marks.is_empty() && !d.steps.can_undo());
        d.press([100.0, 50.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        assert!(d.typing.as_ref().unwrap().edit.focused, "typing goes to the new text");
        press(&mut d, Key::Text("o".into()), Mods::NONE);
        assert!(d.tool == Tool::Text && d.typing.is_some(), "letters don't change the tool while typing");
        d.typing.as_mut().unwrap().edit.text = "नमस्ते\n👋".into();
        d.press([10.0, 90.0], Mods::NONE, 1, false);
        d.typing.take();
        assert_eq!(d.doc.marks.len(), 1);
        d.set_tool(Tool::Select);
        let r = d.doc.marks[0].outline(1.0);
        d.press([r.x + 4.0, r.y + 4.0], Mods::NONE, 2, false);
        assert_eq!(d.marks().len(), 1, "the old text is hidden while it is changed");
        d.typing.as_mut().unwrap().edit.text.clear();
        d.commit();
        assert!(d.doc.marks.is_empty());
        d.undo();
        assert_eq!(d.doc.marks.len(), 1);
    }

    #[test]
    fn counters_take_typed_numbers_and_follow_on() {
        let mut d = desk();
        d.set_tool(Tool::Counter);
        d.press([20.0, 60.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        letter(&mut d, "4");
        letter(&mut d, "2");
        d.press([150.0, 60.0], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        let numbers: Vec<u8> = d.doc.marks.iter().filter_map(|m| match m.kind {
            Kind::Counter { number, .. } => Some(number),
            _ => None,
        }).collect();
        assert_eq!(numbers, [42, 43]);
        letter(&mut d, "7");
        assert!(matches!(d.doc.marks[1].kind, Kind::Counter { number: 7, .. }), "a new pick starts a new number");
    }

    #[test]
    fn space_moves_what_is_being_drawn_and_pans_otherwise() {
        let mut d = desk();
        d.set_tool(Tool::Rectangle);
        d.press([60.0, 40.0], Mods::NONE, 1, false);
        d.drag([80.0, 60.0], Mods::NONE);
        letter(&mut d, " ");
        d.drag([90.0, 65.0], Mods::NONE);
        d.key_up(&KeyEvent { key: Key::Text(" ".into()), mods: Mods::NONE });
        d.release(Mods::NONE);
        assert_eq!(d.doc.marks[0].outline(1.0), Rect::new(70.0, 45.0, 20.0, 20.0));
        d.zoom(4.0, None);
        let was = d.camera().at;
        letter(&mut d, " ");
        pull(&mut d, [60.0, 40.0], [50.0, 30.0], Mods::NONE);
        assert_eq!(d.camera().at, [was[0] - 10.0, was[1] - 10.0]);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let d = desk();
        d.zoom(8.0, Some([100.0, 50.0]));
        let p = d.camera().to_picture([100.0, 50.0]);
        assert!((p[0] - 100.0).abs() < 0.1 && (p[1] - 50.0).abs() < 0.1);
        d.zoom(1e9, None);
        assert_eq!(d.camera().zoom, 64.0);
        d.pan(1e9, -1e9);
        let seen = d.camera().rect(d.doc.frame);
        assert!(seen.x <= EDGE && seen.bottom() >= 100.0 - EDGE - 1.0);
        d.zoom(1e-9, None);
        let seen = d.camera().rect(d.doc.frame);
        assert!((seen.x + seen.w / 2.0 - 100.0).abs() < 1.0, "small pictures are centred");
    }

    #[test]
    fn a_large_picture_opens_whole_and_follows_the_window_until_zoomed() {
        let d = Desk::new(super::super::doc::tests::doc(4000, 1000), Style::default());
        assert_eq!(d.look([456.0, 456.0]).zoom, 0.1);
        assert_eq!(d.look([856.0, 456.0]).zoom, 0.2);
        d.zoom(2.0, None);
        assert_eq!(d.look([456.0, 456.0]).zoom, 0.4);
    }

    #[test]
    fn the_ruler_measures_and_a_click_keeps_it() {
        let mut d = desk();
        d.set_tool(Tool::Ruler);
        d.at = Some([35.5, 25.5]);
        assert_eq!(d.ruler()[0], ([30.0, 25.5], [50.0, 25.5]));
        press(&mut d, Key::Left, Mods::NONE);
        assert_eq!(d.ruler().len(), 1);
        d.press([35.5, 25.5], Mods::NONE, 1, false);
        d.release(Mods::NONE);
        assert_eq!(d.doc.marks.len(), 1);
        d.picked = Some(1);
        press(&mut d, Key::Enter, CMD);
        assert!(matches!(d.doc.marks[0].kind, Kind::Arrow { .. }));
    }

    #[test]
    fn moving_lines_up_with_others() {
        let mut d = desk();
        d.style.snap = true;
        d.set_tool(Tool::Rectangle);
        pull(&mut d, [60.0, 10.0], [90.0, 30.0], Mods::NONE);
        pull(&mut d, [120.0, 60.0], [152.0, 78.0], Mods::NONE);
        assert_eq!(d.doc.marks[1].outline(1.0), Rect::new(120.0, 60.0, 30.0, 20.0), "same size");
        d.set_tool(Tool::Select);
        d.press([120.0, 70.0], Mods::NONE, 1, false);
        d.drag([120.0, 23.0], Mods::NONE);
        assert_eq!(d.doc.marks[1].outline(1.0).y, 10.0);
        assert_eq!(d.snapped.iter().filter(|g| !g.upright).count(), 1);
        d.release(Mods::NONE);
        assert!(d.snapped.is_empty());
    }

    #[test]
    fn looks_change_the_picked_drawing_and_the_next_one() {
        let mut d = desk();
        d.set_tool(Tool::Line);
        pull(&mut d, [10.0, 80.0], [60.0, 80.0], Mods::NONE);
        d.restyle(|s| s.color = [1, 2, 3, 255]);
        letter(&mut d, "]");
        assert_eq!((d.doc.marks[0].color, d.doc.marks[0].size), ([1, 2, 3, 255], 5.0));
        d.set_tool(Tool::Oval);
        assert_eq!((d.style.size(Tool::Oval), d.style.color), (4.0, [1, 2, 3, 255]));
        d.undo();
        d.undo();
        assert_eq!(d.doc.marks[0].size, 4.0);
    }

    #[test]
    fn the_highlighter_keeps_its_own_colour() {
        let mut d = desk();
        let red = d.style.color;
        d.set_tool(Tool::Highlight);
        d.restyle(|s| s.set_color(Tool::Highlight, [1, 2, 3, 255]));
        pull(&mut d, [10.0, 80.0], [60.0, 80.0], Mods::NONE);
        assert_eq!((d.doc.marks[0].color, d.style.color), ([1, 2, 3, 255], red));
    }

    #[test]
    fn the_style_bar_never_covers_a_picture_that_fits() {
        let mut d = desk();
        d.head = 60.0;
        assert!(d.look([300.0, 300.0]).rect(d.doc.frame).y >= 60.0);
        d.zoom(8.0, None);
        d.pan(0.0, 1e9);
        assert_eq!(d.camera().rect(d.doc.frame).y, 60.0 + EDGE);
    }

    #[test]
    fn guides_are_set_and_taken_away() {
        let mut d = desk();
        d.at = Some([40.2, 25.0]);
        press(&mut d, Key::Text("ß".into()), ALT);
        press(&mut d, Key::Text("∂".into()), ALT);
        assert_eq!(d.guides, [Guide { upright: true, at: 40.0 }, Guide { upright: false, at: 25.0 }]);
        press(&mut d, Key::Text("ß".into()), ALT);
        assert_eq!(d.guides.len(), 1);
    }

    #[test]
    fn z_zooms_into_a_box_and_a_click_doubles() {
        let mut d = desk();
        letter(&mut d, "z");
        pull(&mut d, [0.0, 0.0], [36.0, 11.0], Mods::NONE);
        assert_eq!(d.camera().zoom, 4.0);
        d.press([50.0, 50.0], Mods::NONE, 1, false);
        d.release(ALT);
        assert_eq!(d.camera().zoom, 2.0);
    }
}
