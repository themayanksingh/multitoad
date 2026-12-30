//! What is being edited: a picture and the drawings on it, all in picture pixels.

use serde::{Deserialize, Serialize};

use super::{Picture, Rect};

pub type Point = [f64; 2];
pub type Rgba = [u8; 4];

/// How far a drawing may push the edge of the picture out, in points.
const GROWTH: f64 = 6000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Head {
    #[default]
    Filled,
    Open,
    Double,
    /// Thin at the start and wide at the head.
    Tapered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    #[default]
    None,
    Solid,
    /// See-through, with a line.
    Tint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stroke {
    #[default]
    Plain,
    Dashed,
    /// Uneven, as if drawn by hand.
    Hand,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextLook {
    #[default]
    Plain,
    Outlined,
    Boxed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hide {
    #[default]
    Blur,
    Pixels,
    /// Paints over with the colour around it.
    Erase,
    /// Blurs only the words, not what is between them.
    Text,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Arrow { from: Point, to: Point, bend: Option<Point>, head: Head },
    Line { from: Point, to: Point },
    Rectangle { rect: Rect, fill: Fill },
    Oval { rect: Rect, fill: Fill },
    Free { points: Vec<Point> },
    Highlight { points: Vec<Point> },
    Text { at: Point, text: String, look: TextLook },
    /// `strength` is 1 to 10; `words` are the parts [`Hide::Text`] covers.
    Hide { rect: Rect, how: Hide, strength: u8, words: Vec<Rect> },
    /// `dark` is 1 to 9.
    Spotlight { rect: Rect, dark: u8 },
    Counter { at: Point, number: u8 },
    /// Shows `from` (a circle's middle) larger at `at`.
    Magnifier { from: Point, at: Point, radius: f64, zoom: f64 },
    /// `pixels` is the unit it says its length in.
    Ruler {
        from: Point,
        to: Point,
        #[serde(default)]
        pixels: bool,
    },
    /// `clear` is 1 to 10; 10 is solid.
    Overlay { rect: Rect, picture: Picture, clear: u8 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub id: u64,
    pub kind: Kind,
    pub color: Rgba,
    /// Line width or text size, in points.
    pub size: f64,
    pub stroke: Stroke,
    /// Which of the many uneven lines a hand-drawn one is.
    pub seed: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Backdrop {
    pub colors: [Rgba; 2],
    /// Points.
    pub padding: f64,
    pub corners: f64,
    pub shadow: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doc {
    pub base: Picture,
    /// The part shown and exported. It may reach outside `base`; that part is empty.
    pub frame: Rect,
    pub marks: Vec<Mark>,
    pub backdrop: Option<Backdrop>,
}

fn plus(p: Point, dx: f64, dy: f64) -> Point {
    [p[0] + dx, p[1] + dy]
}

pub fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let long = dx * dx + dy * dy;
    let t = if long == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / long).clamp(0.0, 1.0)
    };
    distance(p, [a[0] + dx * t, a[1] + dy * t])
}

fn to_path(p: Point, points: &[Point]) -> f64 {
    match points {
        [one] => distance(p, *one),
        _ => points
            .windows(2)
            .map(|w| to_segment(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

fn around(points: &[Point]) -> Rect {
    points
        .iter()
        .map(|p| Rect::new(p[0], p[1], 0.0, 0.0))
        .reduce(|a, b| a.union(&b))
        .unwrap_or_default()
}

fn grown(r: Rect, by: f64) -> Rect {
    Rect::new(r.x - by, r.y - by, r.w + by * 2.0, r.h + by * 2.0)
}

/// A curve from `from` to `to` that passes through `bend`, as short straight pieces.
pub fn curve(from: Point, bend: Option<Point>, to: Point) -> Vec<Point> {
    let Some(bend) = bend else {
        return vec![from, to];
    };
    // The control point that puts the middle of the curve on `bend`.
    let c = [0, 1].map(|i| 2.0 * bend[i] - (from[i] + to[i]) / 2.0);
    (0..=32)
        .map(|i| {
            let t = f64::from(i) / 32.0;
            let u = 1.0 - t;
            [0, 1].map(|i| u * u * from[i] + 2.0 * u * t * c[i] + t * t * to[i])
        })
        .collect()
}

/// `to` moved onto the nearest line at 0, 45 or 90 degrees from `from`.
pub fn straight(from: Point, to: Point) -> Point {
    let long = distance(from, to);
    let step = std::f64::consts::FRAC_PI_4;
    let angle = ((to[1] - from[1]).atan2(to[0] - from[0]) / step).round() * step;
    [from[0] + long * angle.cos(), from[1] + long * angle.sin()]
}

/// `to` moved so the rectangle from `from` is a square.
pub fn square(from: Point, to: Point) -> Point {
    let side = (to[0] - from[0]).abs().max((to[1] - from[1]).abs());
    [0, 1].map(|i| from[i] + if to[i] < from[i] { -side } else { side })
}

/// The eight handles of a rectangle, clockwise from the top left.
pub fn corners(r: Rect) -> Vec<Point> {
    let (mx, my) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    vec![
        [r.x, r.y],
        [mx, r.y],
        [r.right(), r.y],
        [r.right(), my],
        [r.right(), r.bottom()],
        [mx, r.bottom()],
        [r.x, r.bottom()],
        [r.x, my],
    ]
}

/// `r` with handle `index` (see [`corners`]) pulled to `to`. It may turn inside out.
pub fn pull(r: Rect, index: usize, to: Point, keep_square: bool) -> Rect {
    let (mut a, mut b) = ([r.x, r.y], [r.right(), r.bottom()]);
    let to = match (keep_square, index) {
        (true, 0) => square(b, to),
        (true, 2) => square([a[0], b[1]], to),
        (true, 4) => square(a, to),
        (true, 6) => square([b[0], a[1]], to),
        _ => to,
    };
    match index {
        0 | 6 | 7 => a[0] = to[0],
        2..=4 => b[0] = to[0],
        _ => {}
    }
    match index {
        0..=2 => a[1] = to[1],
        4..=6 => b[1] = to[1],
        _ => {}
    }
    Rect::between(a, b)
}

/// A turn or a change of size, applied to everything in a document.
#[derive(Clone, Copy)]
pub enum Change {
    /// Clockwise, in a picture this high.
    Right { height: f64 },
    /// Anticlockwise, in a picture this wide.
    Left { width: f64 },
    Size { x: f64, y: f64 },
}

impl Change {
    fn point(self, p: Point) -> Point {
        match self {
            Self::Right { height } => [height - p[1], p[0]],
            Self::Left { width } => [p[1], width - p[0]],
            Self::Size { x, y } => [p[0] * x, p[1] * y],
        }
    }

    fn rect(self, r: Rect) -> Rect {
        Rect::between(self.point([r.x, r.y]), self.point([r.right(), r.bottom()]))
    }

    fn length(self, v: f64) -> f64 {
        match self {
            Self::Size { x, y } => v * (x * y).sqrt(),
            _ => v,
        }
    }
}

impl Mark {
    /// Where it is, without its line width.
    pub fn outline(&self, scale: f64) -> Rect {
        match &self.kind {
            Kind::Arrow { from, to, bend, .. } => around(&curve(*from, *bend, *to)),
            Kind::Line { from, to } | Kind::Ruler { from, to, .. } => around(&[*from, *to]),
            Kind::Rectangle { rect, .. }
            | Kind::Oval { rect, .. }
            | Kind::Hide { rect, .. }
            | Kind::Spotlight { rect, .. }
            | Kind::Overlay { rect, .. } => *rect,
            Kind::Free { points } | Kind::Highlight { points } => around(points),
            Kind::Text { at, text, look } => {
                let [w, h] = super::draw::text_size(text, self.size * scale, *look);
                Rect::new(at[0], at[1], w, h)
            }
            Kind::Counter { at, .. } => {
                let r = self.counter_radius(scale);
                Rect::new(at[0] - r, at[1] - r, r * 2.0, r * 2.0)
            }
            Kind::Magnifier { from, at, radius, zoom } => {
                let small = radius / zoom;
                Rect::new(at[0] - radius, at[1] - radius, radius * 2.0, radius * 2.0).union(
                    &Rect::new(from[0] - small, from[1] - small, small * 2.0, small * 2.0),
                )
            }
        }
    }

    /// Everything it paints, in whole pixels.
    pub fn bounds(&self, scale: f64) -> Rect {
        let wide = self.size * scale;
        let extra = match &self.kind {
            Kind::Arrow { .. } => wide * 5.0 + 4.0,
            Kind::Ruler { .. } => 48.0 * scale,
            Kind::Highlight { .. } => wide * 2.5 + 2.0,
            Kind::Hide { .. } | Kind::Spotlight { .. } | Kind::Overlay { .. } => 0.0,
            Kind::Text { .. } => wide * 0.25 + 2.0,
            Kind::Magnifier { .. } | Kind::Counter { .. } => 10.0 * scale,
            _ => wide * 1.5 + 4.0,
        };
        let r = grown(self.outline(scale), extra);
        let (x, y) = (r.x.floor(), r.y.floor());
        Rect::new(x, y, r.right().ceil() - x, r.bottom().ceil() - y)
    }

    pub fn counter_radius(&self, scale: f64) -> f64 {
        self.size * scale * 3.2 + 6.0 * scale
    }

    /// Too small to have been meant, such as a click without a drag.
    pub fn is_nothing(&self, scale: f64) -> bool {
        let least = 3.0 * scale;
        match &self.kind {
            Kind::Arrow { from, to, .. } | Kind::Line { from, to } => distance(*from, *to) < least,
            Kind::Ruler { from, to, .. } => distance(*from, *to) < 1.0,
            Kind::Rectangle { rect, .. } | Kind::Oval { rect, .. } => rect.w.max(rect.h) < least,
            Kind::Hide { rect, .. } | Kind::Spotlight { rect, .. } => rect.w < 1.0 || rect.h < 1.0,
            Kind::Free { points } | Kind::Highlight { points } => points.is_empty(),
            Kind::Text { text, .. } => text.trim().is_empty(),
            _ => false,
        }
    }

    /// Whether a click at `p` takes this drawing. `near` is the slack, in pixels.
    pub fn hit(&self, p: Point, near: f64, scale: f64) -> bool {
        let reach = self.size * scale / 2.0 + near;
        let on_edge = |r: &Rect| {
            grown(*r, reach).contains(p) && !(r.w > reach * 2.0 && r.h > reach * 2.0 && grown(*r, -reach).contains(p))
        };
        match &self.kind {
            Kind::Arrow { from, to, bend, .. } => to_path(p, &curve(*from, *bend, *to)) <= reach * 1.5,
            Kind::Line { from, to } | Kind::Ruler { from, to, .. } => to_segment(p, *from, *to) <= reach,
            Kind::Free { points } => to_path(p, points) <= reach,
            Kind::Highlight { points } => to_path(p, points) <= reach + self.size * scale * 2.0,
            Kind::Rectangle { rect, fill: Fill::None } => on_edge(rect),
            Kind::Oval { rect, fill } => {
                let c = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
                let at = |grow: f64| {
                    let (rx, ry) = (rect.w / 2.0 + grow, rect.h / 2.0 + grow);
                    rx > 0.0 && ry > 0.0
                        && ((p[0] - c[0]) / rx).powi(2) + ((p[1] - c[1]) / ry).powi(2) <= 1.0
                };
                at(reach) && (*fill != Fill::None || !at(-reach))
            }
            Kind::Spotlight { rect, .. } => on_edge(rect),
            Kind::Magnifier { from, at, radius, zoom } => {
                distance(p, *at) <= *radius || distance(p, *from) <= radius / zoom
            }
            _ => grown(self.outline(scale), near).contains(p),
        }
    }

    pub fn moved(&self, dx: f64, dy: f64) -> Mark {
        self.mapped(|p| plus(p, dx, dy), |r| r.moved(dx, dy), |v| v)
    }

    fn mapped(
        &self,
        point: impl Fn(Point) -> Point,
        rect: impl Fn(Rect) -> Rect,
        length: impl Fn(f64) -> f64,
    ) -> Mark {
        let mut mark = self.clone();
        match &mut mark.kind {
            Kind::Arrow { from, to, bend, .. } => {
                (*from, *to, *bend) = (point(*from), point(*to), bend.map(&point));
            }
            Kind::Line { from, to } | Kind::Ruler { from, to, .. } => {
                (*from, *to) = (point(*from), point(*to));
            }
            Kind::Rectangle { rect: r, .. }
            | Kind::Oval { rect: r, .. }
            | Kind::Spotlight { rect: r, .. }
            | Kind::Overlay { rect: r, .. } => *r = rect(*r),
            Kind::Hide { rect: r, words, .. } => {
                *r = rect(*r);
                words.iter_mut().for_each(|w| *w = rect(*w));
            }
            Kind::Free { points } | Kind::Highlight { points } => {
                points.iter_mut().for_each(|p| *p = point(*p));
            }
            Kind::Text { at, .. } | Kind::Counter { at, .. } => *at = point(*at),
            Kind::Magnifier { from, at, radius, .. } => {
                (*from, *at, *radius) = (point(*from), point(*at), length(*radius));
            }
        }
        mark
    }

    fn changed(&self, how: Change, scale: f64) -> Mark {
        let mut mark = self.mapped(|p| how.point(p), |r| how.rect(r), |v| how.length(v));
        mark.size = how.length(mark.size);
        match (&mut mark.kind, how) {
            // Words stay upright, so only the middle of the text turns.
            (Kind::Text { at, .. }, Change::Left { .. } | Change::Right { .. }) => {
                let r = self.outline(scale);
                let c = how.point([r.x + r.w / 2.0, r.y + r.h / 2.0]);
                *at = [c[0] - r.w / 2.0, c[1] - r.h / 2.0];
            }
            (Kind::Overlay { picture, .. }, Change::Right { .. }) => *picture = turned(picture, true),
            (Kind::Overlay { picture, .. }, Change::Left { .. }) => *picture = turned(picture, false),
            _ => {}
        }
        mark
    }

    /// The points that can be pulled to change its shape.
    pub fn handles(&self) -> Vec<Point> {
        match &self.kind {
            Kind::Arrow { from, to, bend, .. } => {
                let middle = bend.unwrap_or([(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0]);
                vec![*from, *to, middle]
            }
            Kind::Line { from, to } | Kind::Ruler { from, to, .. } => vec![*from, *to],
            Kind::Rectangle { rect, .. }
            | Kind::Oval { rect, .. }
            | Kind::Hide { rect, .. }
            | Kind::Spotlight { rect, .. }
            | Kind::Overlay { rect, .. } => corners(*rect),
            Kind::Magnifier { from, at, radius, .. } => {
                vec![*from, *at, [at[0] + radius, at[1]]]
            }
            _ => Vec::new(),
        }
    }

    /// Pulls handle `index` to `to`; `fixed` keeps lines straight and boxes square.
    pub fn pulled(&self, index: usize, to: Point, fixed: bool) -> Mark {
        let mut mark = self.clone();
        match &mut mark.kind {
            Kind::Arrow { from, to: end, bend, .. } => match index {
                0 => *from = if fixed { straight(*end, to) } else { to },
                1 => *end = if fixed { straight(*from, to) } else { to },
                // Pulled back onto the line, it is straight again.
                _ => *bend = (to_segment(to, *from, *end) > distance(*from, *end) * 0.03).then_some(to),
            },
            Kind::Line { from, to: end } | Kind::Ruler { from, to: end, .. } => {
                if index == 0 {
                    *from = if fixed { straight(*end, to) } else { to };
                } else {
                    *end = if fixed { straight(*from, to) } else { to };
                }
            }
            Kind::Overlay { rect, picture, .. } => {
                // A picture keeps its shape unless Shift is held.
                let free = pull(*rect, index, to, false);
                *rect = if fixed || index % 2 == 1 {
                    free
                } else {
                    let ratio = f64::from(picture.height) / f64::from(picture.width);
                    let h = free.w * ratio;
                    let y = if index <= 2 { rect.bottom() - h } else { rect.y };
                    Rect::new(free.x, y, free.w, h)
                };
            }
            Kind::Rectangle { rect, .. }
            | Kind::Oval { rect, .. }
            | Kind::Hide { rect, .. }
            | Kind::Spotlight { rect, .. } => *rect = pull(*rect, index, to, fixed),
            Kind::Magnifier { from, at, radius, .. } => match index {
                0 => *from = to,
                1 => *at = to,
                _ => *radius = distance(*at, to).max(8.0),
            },
            _ => {}
        }
        mark
    }
}

/// A quarter turn.
fn turned(p: &Picture, right: bool) -> Picture {
    let (w, h) = (p.width as usize, p.height as usize);
    let mut out = vec![0u8; p.rgba.len()];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = if right { (h - 1 - y, x) } else { (y, w - 1 - x) };
            let (from, to) = ((y * w + x) * 4, (ny * h + nx) * 4);
            out[to..to + 4].copy_from_slice(&p.rgba[from..from + 4]);
        }
    }
    Picture { width: p.height, height: p.width, scale: p.scale, rgba: out.into() }
}

impl Doc {
    pub fn new(base: Picture) -> Self {
        Self { frame: base.bounds(), base, marks: Vec::new(), backdrop: None }
    }

    pub fn scale(&self) -> f64 {
        f64::from(self.base.scale)
    }

    pub fn next_id(&self) -> u64 {
        self.marks.iter().map(|m| m.id).max().unwrap_or(0) + 1
    }

    /// The number after the newest counter's.
    pub fn next_number(&self) -> u8 {
        let last = self.marks.iter().rev().find_map(|m| match m.kind {
            Kind::Counter { number, .. } => Some(number),
            _ => None,
        });
        last.map_or(1, |n| (n + 1).min(99))
    }

    /// The topmost drawing at `p`.
    pub fn hit(&self, p: Point, near: f64) -> Option<u64> {
        let scale = self.scale();
        self.marks.iter().rev().find(|m| m.hit(p, near, scale)).map(|m| m.id)
    }

    pub fn mark(&self, id: u64) -> Option<&Mark> {
        self.marks.iter().find(|m| m.id == id)
    }

    pub fn mark_mut(&mut self, id: u64) -> Option<&mut Mark> {
        self.marks.iter_mut().find(|m| m.id == id)
    }

    /// Adds a drawing, growing the picture when it reaches outside. Says whether it was added.
    pub fn add(&mut self, mark: Mark) -> bool {
        if mark.is_nothing(self.scale()) {
            return false;
        }
        self.marks.push(mark);
        self.grow();
        true
    }

    /// Makes room for drawings outside the picture. Ones wholly outside a crop stay hidden.
    pub fn grow(&mut self) {
        let scale = self.scale();
        let limit = grown(self.base.bounds(), GROWTH * scale);
        for mark in &self.marks {
            // These only change what is there already.
            if matches!(mark.kind, Kind::Hide { .. } | Kind::Spotlight { .. }) {
                continue;
            }
            // Its real edge: `bounds` has slack, which would grow the picture for nothing.
            let b = grown(mark.outline(scale), mark.size * scale / 2.0).snapped();
            let out = self.frame.overlap(&b).is_some_and(|inside| inside != b);
            if out && !self.is_cropped() {
                if let Some(room) = self.frame.union(&b).overlap(&limit) {
                    self.frame = room;
                }
            }
        }
    }

    /// The frame with its backdrop.
    pub fn shown(&self) -> Rect {
        let edge = self.backdrop.as_ref().map_or(0.0, |b| (b.padding * self.scale()).round());
        grown(self.frame, edge)
    }

    pub fn is_cropped(&self) -> bool {
        let b = self.base.bounds();
        self.frame.x > b.x
            || self.frame.y > b.y
            || self.frame.right() < b.right()
            || self.frame.bottom() < b.bottom()
    }

    pub fn crop(&mut self, to: Rect) {
        if let Some(r) = to.snapped().overlap(&self.frame) {
            self.frame = r;
        }
    }

    pub fn reset_crop(&mut self) {
        self.frame = self.base.bounds();
        self.grow();
    }

    pub fn turn(&mut self, right: bool) {
        let how = if right {
            Change::Right { height: f64::from(self.base.height) }
        } else {
            Change::Left { width: f64::from(self.base.width) }
        };
        self.base = turned(&self.base, right);
        self.change(how);
    }

    /// Changes the size so the shown part is `width` × `height` pixels.
    pub fn resize(&mut self, width: f64, height: f64) -> anyhow::Result<()> {
        let (x, y) = (width / self.frame.w, height / self.frame.h);
        let to = |v: u32, by: f64| (f64::from(v) * by).round().clamp(1.0, f64::from(u32::MAX)) as u32;
        self.base = self.base.resized(to(self.base.width, x), to(self.base.height, y), self.base.scale)?;
        self.change(Change::Size { x, y });
        self.frame = Rect::new(self.frame.x.round(), self.frame.y.round(), width.round(), height.round());
        Ok(())
    }

    fn change(&mut self, how: Change) {
        let scale = self.scale();
        self.marks = self.marks.iter().map(|m| m.changed(how, scale)).collect();
        self.frame = how.rect(self.frame);
    }

    /// Makes the drawings part of the picture, so later ones can't move them.
    pub fn merge(&mut self) -> anyhow::Result<()> {
        let mut plain = self.clone();
        plain.backdrop = None;
        self.base = super::draw::export(&plain)?;
        self.marks.clear();
        self.frame = self.base.bounds();
        Ok(())
    }

    /// Moves a drawing in front of all others.
    pub fn to_front(&mut self, id: u64) {
        if let Some(at) = self.marks.iter().position(|m| m.id == id) {
            let mark = self.marks.remove(at);
            self.marks.push(mark);
        }
    }
}

/// Every step back and forward. A step is a whole document; the pixels in it are shared.
pub struct Steps {
    past: Vec<Doc>,
    future: Vec<Doc>,
}

impl Steps {
    const MOST: usize = 200;

    pub fn new() -> Self {
        Self { past: Vec::new(), future: Vec::new() }
    }

    /// Call with the document as it was before a change.
    pub fn keep(&mut self, before: Doc) {
        self.future.clear();
        self.past.push(before);
        if self.past.len() > Self::MOST {
            self.past.remove(0);
        }
    }

    pub fn undo(&mut self, doc: &mut Doc) -> bool {
        let Some(before) = self.past.pop() else { return false };
        self.future.push(std::mem::replace(doc, before));
        true
    }

    pub fn redo(&mut self, doc: &mut Doc) -> bool {
        let Some(after) = self.future.pop() else { return false };
        self.past.push(std::mem::replace(doc, after));
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn doc(w: u32, h: u32) -> Doc {
        Doc::new(Picture::new(w, h, 1.0, vec![255; (w * h * 4) as usize]).unwrap())
    }

    pub fn mark(kind: Kind) -> Mark {
        Mark { id: 1, kind, color: [255, 0, 0, 255], size: 4.0, stroke: Stroke::Plain, seed: 1 }
    }

    fn line(a: Point, b: Point) -> Mark {
        mark(Kind::Line { from: a, to: b })
    }

    #[test]
    fn nothing_sized_drawings_are_dropped() {
        let mut d = doc(100, 100);
        assert!(!d.add(line([5.0, 5.0], [6.0, 6.0])));
        assert!(!d.add(mark(Kind::Text { at: [1.0, 1.0], text: " \n".into(), look: TextLook::Plain })));
        assert!(d.add(line([5.0, 5.0], [60.0, 6.0])));
    }

    #[test]
    fn a_drawing_over_the_edge_grows_the_picture_but_not_a_crop() {
        let mut d = doc(100, 100);
        d.add(line([50.0, 50.0], [150.0, 50.0]));
        assert!(d.frame.right() > 150.0 && d.frame.x == 0.0);
        d.add(line([50.0, 50.0], [90_000.0, 50.0]));
        assert!(d.frame.right() <= 6100.0);
        d.crop(Rect::new(10.0, 10.0, 20.0, 20.0));
        d.add(line([15.0, 15.0], [90.0, 15.0]));
        assert_eq!(d.frame, Rect::new(10.0, 10.0, 20.0, 20.0));
        d.reset_crop();
        assert!(d.frame.right() > 150.0);
    }

    #[test]
    fn four_turns_bring_everything_back() {
        let mut d = doc(80, 40);
        d.marks.push(line([10.0, 5.0], [70.0, 30.0]));
        d.crop(Rect::new(5.0, 5.0, 60.0, 30.0));
        let before = d.clone();
        d.turn(true);
        assert_eq!((d.base.width, d.frame.w), (40, 30.0));
        assert_eq!(d.marks[0].kind, Kind::Line { from: [35.0, 10.0], to: [10.0, 70.0] });
        (0..3).for_each(|_| d.turn(true));
        assert_eq!(d, before);
        d.turn(true);
        d.turn(false);
        assert_eq!(d, before);
    }

    #[test]
    fn a_turn_moves_the_right_pixels() {
        let rgba = [[1, 0, 0, 255], [2, 0, 0, 255]].concat();
        let p = Picture::new(2, 1, 1.0, rgba).unwrap();
        let r = turned(&p, true);
        assert_eq!((r.width, r.height, r.pixel(0, 0).unwrap()[0]), (1, 2, 1));
        assert_eq!(turned(&p, false).pixel(0, 0).unwrap()[0], 2);
    }

    #[test]
    fn a_new_size_moves_drawings_with_it() {
        let mut d = doc(100, 50);
        d.marks.push(line([10.0, 10.0], [50.0, 20.0]));
        d.resize(200.0, 100.0).unwrap();
        assert_eq!((d.base.width, d.frame.h, d.marks[0].size), (200, 100.0, 8.0));
        assert_eq!(d.marks[0].kind, Kind::Line { from: [20.0, 20.0], to: [100.0, 40.0] });
    }

    #[test]
    fn undo_and_redo_bring_back_whole_steps() {
        let (mut d, mut steps) = (doc(10, 10), Steps::new());
        let first = d.clone();
        steps.keep(d.clone());
        d.crop(Rect::new(1.0, 1.0, 5.0, 5.0));
        let second = d.clone();
        assert!(steps.undo(&mut d) && d == first && !steps.undo(&mut d));
        assert!(steps.redo(&mut d) && d == second && !steps.redo(&mut d));
        steps.undo(&mut d);
        steps.keep(d.clone());
        assert!(!steps.can_redo());
    }

    #[test]
    fn clicks_take_the_line_and_not_the_empty_middle() {
        let r = Rect::new(10.0, 10.0, 80.0, 80.0);
        let empty = mark(Kind::Rectangle { rect: r, fill: Fill::None });
        assert!(empty.hit([10.0, 50.0], 2.0, 1.0) && !empty.hit([50.0, 50.0], 2.0, 1.0));
        assert!(mark(Kind::Rectangle { rect: r, fill: Fill::Tint }).hit([50.0, 50.0], 2.0, 1.0));
        let round = mark(Kind::Oval { rect: r, fill: Fill::None });
        assert!(round.hit([10.0, 50.0], 2.0, 1.0) && !round.hit([12.0, 12.0], 2.0, 1.0));
    }

    #[test]
    fn handles_can_turn_a_box_inside_out_and_keep_it_square() {
        let r = Rect::new(10.0, 10.0, 20.0, 10.0);
        assert_eq!(pull(r, 0, [40.0, 40.0], false), Rect::new(30.0, 20.0, 10.0, 20.0));
        assert_eq!(pull(r, 4, [50.0, 12.0], true), Rect::new(10.0, 10.0, 40.0, 40.0));
        assert_eq!(pull(r, 3, [50.0, 99.0], false), Rect::new(10.0, 10.0, 40.0, 10.0));
    }

    #[test]
    fn a_bent_arrow_passes_its_bend_and_straightens_again() {
        let a = mark(Kind::Arrow { from: [0.0, 0.0], to: [100.0, 0.0], bend: None, head: Head::Filled });
        let bent = a.pulled(2, [50.0, 40.0], false);
        let Kind::Arrow { from, to, bend, .. } = bent.kind.clone() else { panic!() };
        assert_eq!(curve(from, bend, to)[16], [50.0, 40.0]);
        assert_eq!(bent.pulled(2, [50.0, 1.0], false), a);
    }

    #[test]
    fn counters_follow_on_and_stop_at_99() {
        let mut d = doc(100, 100);
        assert_eq!(d.next_number(), 1);
        d.marks.push(mark(Kind::Counter { at: [5.0, 5.0], number: 41 }));
        assert_eq!(d.next_number(), 42);
        d.marks.push(mark(Kind::Counter { at: [5.0, 5.0], number: 99 }));
        assert_eq!(d.next_number(), 99);
    }
}
