//! One tall picture of something that scrolls: scroll a little, take it, find how far it moved,
//! and add the new part.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGScrollEventUnit, CGWarpMouseCursorPosition,
};

use super::{capture, Picture, Rect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Down,
    Up,
    /// The person scrolls.
    ByHand,
}

const BINS: usize = 64;
type Row = [u8; BINS];

/// How bright each of 64 parts of every row is: enough to know a row again, and quick to compare.
fn rows(p: &Picture) -> Vec<Row> {
    let wide = p.width as usize;
    let mut out = Vec::with_capacity(p.height as usize);
    for row in p.rgba.chunks_exact(wide * 4) {
        let (mut sums, mut counts) = ([0u32; BINS], [0u32; BINS]);
        for (x, px) in row.chunks_exact(4).enumerate() {
            let bin = x * BINS / wide;
            sums[bin] += u32::from(px[0]) * 3 + u32::from(px[1]) * 6 + u32::from(px[2]);
            counts[bin] += 10;
        }
        out.push(std::array::from_fn(|i| sums[i].checked_div(counts[i]).unwrap_or(0) as u8));
    }
    out
}

/// Whether two rows show the same. A moving scroll bar or a small spinner may differ.
fn same(a: &Row, b: &Row) -> bool {
    a.iter().zip(b).filter(|(a, b)| a.abs_diff(**b) > 4).count() <= 2
}

/// Whether a row stayed in place. Stricter than [`same`]: only a scroll bar at the right may differ,
/// or a line with one small letter would pass for a blank one and stay behind.
fn fixed(a: &Row, b: &Row) -> bool {
    a[..BINS - 3].iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 2)
}

#[derive(Debug, PartialEq)]
enum Moved {
    Not,
    By { rows: usize, head: usize },
    Lost,
}

/// How far the content went up from `a` to `b`. `guess` settles it when lines repeat.
fn moved(a: &[Row], b: &[Row], guess: usize) -> Moved {
    let h = a.len().min(b.len());
    let still = |a: &[Row], b: &[Row], percent: usize| {
        (0..h).filter(|i| same(&a[*i], &b[*i])).count() * 100 >= h * percent
    };
    if still(a, b, 98) {
        return Moved::Not;
    }
    // A bar at the top or bottom that stays in place while the rest moves.
    let head = (0..h).take_while(|i| fixed(&a[*i], &b[*i])).count();
    let foot = (head..h).rev().take_while(|i| fixed(&a[*i], &b[*i])).count();
    let view = head..h - foot;
    if let Some(rows) = forward(a, b, view.clone(), guess) {
        return Moved::By { rows, head };
    }
    // Scrolled back, or crept by less than a row while coming to rest: nothing new to add.
    let crept = |part| {
        let (up, down) = (between(a, part), between(b, 1.0 - part));
        still(&up, b, 90) || still(a, &down, 90) || still(&up, &down, 90)
    };
    if forward(b, a, view, 0).is_some() || [0.25, 0.5, 0.75].into_iter().any(crept) {
        return Moved::Not;
    }
    Moved::Lost
}

/// How many rows `b` lies below `a`, also when one or both are drawn between two rows of pixels,
/// which blurs each row into the next.
fn forward(a: &[Row], b: &[Row], view: std::ops::Range<usize>, guess: usize) -> Option<usize> {
    if let Some(rows) = shift(a, b, view.clone(), guess) {
        return Some(rows);
    }
    for part in [0.5, 0.25, 0.75] {
        let on = usize::from(part >= 0.5);
        if let Some(rows) = shift(&between(a, part), b, view.clone(), guess) {
            return Some(rows + on);
        }
        if let Some(rows) = shift(a, &between(b, part), view.clone(), guess) {
            return Some((rows - on).max(1));
        }
    }
    // Both between rows, at different heights.
    [0.25, 0.75].into_iter().find_map(|part| shift(&between(a, part), &between(b, 1.0 - part), view.clone(), guess))
}

/// The rows as they look when everything is drawn `part` of a row higher.
fn between(rows: &[Row], part: f32) -> Vec<Row> {
    let mix = |a: u8, b: u8| (f32::from(a) * (1.0 - part) + f32::from(b) * part).round() as u8;
    (0..rows.len())
        .map(|i| {
            let next = rows.get(i + 1).unwrap_or(&rows[i]);
            std::array::from_fn(|x| mix(rows[i][x], next[x]))
        })
        .collect()
}

/// How many rows `b` lies below `a` inside `view`.
fn shift(a: &[Row], b: &[Row], view: std::ops::Range<usize>, guess: usize) -> Option<usize> {
    let (from, to) = (view.start, view.end);
    let least = ((to - from) / 12).max(12);
    // Rows unlike the one above them say something; blank space matches anything.
    let telling: Vec<bool> = (0..b.len()).map(|i| i > 0 && !same(&b[i], &b[i - 1])).collect();
    let mut found: Vec<(usize, f64, usize)> = Vec::new();
    for by in 1..(to - from).saturating_sub(least) {
        let long = to - from - by;
        let (mut wrong, mut told) = (0, 0);
        for i in from..from + long {
            if !same(&a[i + by], &b[i]) {
                wrong += 1;
                if wrong * 3 > long {
                    break;
                }
            } else if telling[i] {
                told += 1;
            }
        }
        if wrong * 3 <= long && told >= 3 {
            found.push((by, wrong as f64 / long as f64, told));
        }
    }
    let best = found.iter().map(|f| f.1).min_by(f64::total_cmp)?;
    found
        .iter()
        .filter(|f| f.1 <= best + 0.02)
        .min_by_key(|f| f.0.abs_diff(guess))
        .map(|f| f.0)
}

/// The picture so far.
struct Strip {
    wide: usize,
    scale: f32,
    rgba: Vec<u8>,
    /// Where the latest view starts, in rows.
    top: usize,
    last: Vec<Row>,
    /// Scrolling up: everything is kept upside down.
    flipped: bool,
}

fn flip(p: &Picture) -> Picture {
    let row = p.width as usize * 4;
    let rgba: Vec<u8> = p.rgba.chunks_exact(row).rev().flatten().copied().collect();
    Picture { rgba: rgba.into(), ..p.clone() }
}

impl Strip {
    fn new(first: &Picture, flipped: bool) -> Self {
        let first = if flipped { flip(first) } else { first.clone() };
        Self {
            wide: first.width as usize,
            scale: first.scale,
            rgba: first.rgba.to_vec(),
            top: 0,
            last: rows(&first),
            flipped,
        }
    }

    fn high(&self) -> usize {
        self.rgba.len() / 4 / self.wide
    }

    fn add(&mut self, p: &Picture, guess: usize) -> Moved {
        if p.width as usize != self.wide {
            return Moved::Lost;
        }
        let p = if self.flipped { flip(p) } else { p.clone() };
        let next = rows(&p);
        let moved = moved(&self.last, &next, guess);
        if let Moved::By { rows, head } = moved {
            self.top += rows;
            // From below the fixed bar on, the new view replaces the old, so a fixed bar at the
            // bottom is always overwritten and stays only at the very end.
            let row = self.wide * 4;
            self.rgba.truncate((self.top + head) * row);
            self.rgba.extend_from_slice(&p.rgba[head * row..]);
            // Kept otherwise, so moves too small to notice can't add up to missing rows.
            self.last = next;
        }
        moved
    }

    fn finish(self, most: usize) -> Result<Picture> {
        let high = self.high().min(most.max(1));
        let mut rgba = self.rgba;
        rgba.truncate(high * self.wide * 4);
        let p = Picture::new(self.wide as u32, high as u32, self.scale, rgba)?;
        Ok(if self.flipped { flip(&p) } else { p })
    }
}

static STOP: AtomicBool = AtomicBool::new(false);
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Ends scrolling and keeps what there is. `false` when nothing was scrolling.
pub fn stop() -> bool {
    STOP.store(true, Ordering::SeqCst);
    RUNNING.load(Ordering::SeqCst)
}

fn stopped() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Hears a quick Esc even while two large pictures are being compared.
fn watch_escape() {
    while RUNNING.load(Ordering::SeqCst) && !stopped() {
        if CGEventSource::key_state(CGEventSourceStateID::HIDSystemState, 53) {
            STOP.store(true, Ordering::SeqCst);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wheel(by: i32) {
    let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, by, 0, 0);
    CGEvent::post(CGEventTapLocation::HIDEventTap, event.as_deref());
}

/// Scrolls `area` (points on the desktop; `local` is the same on screen `id`) and joins what it
/// shows. Blocks. The second value is a note for the person.
pub fn take(id: u32, area: Rect, local: Rect, way: Way, most: usize, speed: u8) -> Result<(Picture, Option<String>)> {
    STOP.store(false, Ordering::SeqCst);
    RUNNING.store(true, Ordering::SeqCst);
    std::thread::spawn(watch_escape);
    let was = capture::pointer();
    let result = run(id, area, local, way, most, speed);
    RUNNING.store(false, Ordering::SeqCst);
    if way != Way::ByHand {
        CGWarpMouseCursorPosition(CGPoint::new(was[0], was[1]));
    }
    result
}

fn run(id: u32, area: Rect, local: Rect, way: Way, most: usize, speed: u8) -> Result<(Picture, Option<String>)> {
    // The picker is still fading from the screen.
    std::thread::sleep(Duration::from_millis(250));
    let watch = capture::watch(id, local)?;
    let first = watch()?;
    let scale = f64::from(first.scale);
    let most = highest(first.width as usize, most);
    let mut strip = Strip::new(&first, way == Way::Up);
    if way == Way::ByHand {
        return by_hand(&watch, strip, most);
    }
    // The wheel goes to what is under the pointer.
    CGWarpMouseCursorPosition(CGPoint::new(area.x + area.w / 2.0, area.y + area.h / 2.0));
    let sign = if way == Way::Up { 1 } else { -1 };
    let part = [0.25, 0.4, 0.6][usize::from(speed.clamp(1, 3)) - 1];
    let mut step = (area.h * part).max(12.0);
    let (mut still, mut lost) = (0, 0);
    let mut note = None;
    while !stopped() && strip.high() < most {
        // Several small turns, as a hand makes; some apps ignore one large one.
        let turns = (step / 60.0).ceil().max(1.0);
        for _ in 0..turns as u32 {
            wheel(sign * (step / turns).round() as i32);
            std::thread::sleep(Duration::from_millis(8));
        }
        let view = settled(&watch)?;
        match strip.add(&view, (step * scale) as usize) {
            Moved::By { .. } => (still, lost) = (0, 0),
            Moved::Not => {
                // Pages that load more as you go need a moment.
                still += 1;
                if still == 3 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            Moved::Lost if lost < 3 => {
                // Too far, or something moved: go half back and try smaller steps.
                lost += 1;
                wheel(-sign * (step / 2.0).round() as i32);
                step = (step / 2.0).max(12.0);
                if !matches!(strip.add(&settled(&watch)?, (step * scale) as usize), Moved::Lost) {
                    lost = 0;
                }
            }
            Moved::Lost => {
                note = Some(CHANGED.to_string());
                break;
            }
        }
    }
    if strip.high() == first.height as usize {
        note = Some("Nothing scrolled there, so this is one picture.".to_string());
    } else if strip.high() >= most {
        note = Some(too_high(most));
    }
    Ok((strip.finish(most)?, note))
}

/// The view once it stopped moving, or after a short while when it never does.
fn settled(watch: &impl Fn() -> Result<Picture>) -> Result<Picture> {
    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(40));
    let mut last = watch()?;
    loop {
        std::thread::sleep(Duration::from_millis(30));
        let next = watch()?;
        if next.rgba == last.rgba || start.elapsed() > Duration::from_millis(900) {
            return Ok(next);
        }
        last = next;
    }
}

fn by_hand(watch: &impl Fn() -> Result<Picture>, mut strip: Strip, most: usize) -> Result<(Picture, Option<String>)> {
    let mut lost = false;
    // Nobody scrolls for longer; a forgotten one must not run for ever.
    let start = Instant::now();
    while !stopped() && strip.high() < most && start.elapsed() < Duration::from_secs(300) {
        std::thread::sleep(Duration::from_millis(40));
        let was = lost;
        lost = strip.add(&watch()?, 0) == Moved::Lost;
        if lost && !was {
            super::thumb::stay("Scroll back a little, that was too fast. Esc finishes.");
        } else if was && !lost {
            super::thumb::stay(BY_HAND);
        }
    }
    let note = if strip.high() >= most {
        Some(too_high(most))
    } else {
        lost.then(|| "Partial screenshot. The last part was scrolled too fast.".to_string())
    };
    Ok((strip.finish(most)?, note))
}

pub const CHANGED: &str = "Partial screenshot. The page changed while scrolling.";

/// 256 MB of pixels, so a wide area can't fill the memory before it reaches its height.
const BUDGET: usize = 64_000_000;

/// The most rows an area this wide may have.
fn highest(wide: usize, most: usize) -> usize {
    most.min(BUDGET / wide.max(1))
}

fn too_high(most: usize) -> String {
    format!("Height limit reached. The screenshot ends at {},{:03} pixels.", most / 1000, most % 1000)
}

pub const BY_HAND: &str = "Scroll down slowly. Esc finishes.";

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 128;

    #[test]
    fn a_wide_area_ends_before_it_fills_the_memory() {
        assert_eq!(highest(1000, 20_000), 20_000);
        assert_eq!(highest(6400, 60_000), 10_000);
        assert_eq!(highest(0, 500), 500);
    }

    #[test]
    fn a_page_that_stops_between_two_rows_is_followed() {
        let page: Vec<Row> = rows(&view(900, 0, page_row, 0, 0));
        for (from, to) in [(0.0, 0.5), (0.5, 0.0), (0.0, 0.3), (0.6, 0.0), (0.25, 0.75), (0.75, 0.25)] {
            let (a, b) = (between(&page, from), between(&page, to));
            for by in [7, 90, 210] {
                let Moved::By { rows, .. } = moved(&a[..400], &b[by..by + 400], 0) else {
                    panic!("lost from {from} to {to} after {by} rows")
                };
                assert!(rows.abs_diff(by) <= 1, "{rows} instead of {by}");
            }
        }
    }

    #[test]
    fn coming_to_rest_or_going_back_is_not_too_fast() {
        let page: Vec<Row> = rows(&view(900, 0, page_row, 0, 0));
        for (from, to) in [(0.0, 0.5), (0.5, 0.0), (0.3, 0.0), (0.25, 0.75), (0.75, 0.25)] {
            let (a, b) = (between(&page, from), between(&page, to));
            let found = moved(&a[..400], &b[..400], 0);
            assert!(matches!(found, Moved::Not | Moved::By { rows: 1, .. }), "{found:?} from {from} to {to}");
        }
        for back in [1, 2, 40, 200] {
            assert_eq!(moved(&page[300..700], &page[300 - back..700 - back], 0), Moved::Not, "{back} back");
        }
    }

    #[test]
    fn going_back_and_on_again_joins_without_a_gap() {
        let mut strip = Strip::new(&view(200, 0, page_row, 0, 0), false);
        for from in [60, 20, 59, 61, 120] {
            assert_ne!(strip.add(&view(200, from, page_row, 0, 0), 0), Moved::Lost, "at {from}");
        }
        assert_eq!(strip.finish(10_000).unwrap().rgba, view(320, 0, page_row, 0, 0).rgba);
    }

    /// Row `y` of a made-up page: blank space, and lines of different text.
    fn page_row(y: usize) -> [u8; W] {
        let line = y / 20;
        std::array::from_fn(|x| {
            // Letters 4 wide and 3 high that never repeat in the same order.
            let seed = (x / 4 + line * 40 + (y % 20) / 3 * 9001) as u64;
            let ink = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(23).wrapping_mul(0xbf58_476d_1ce4_e5b9) >> 62 == 0;
            if y % 20 < 12 && line % 5 != 4 && x > 8 && x < 110 && ink { 20 } else { 250 }
        })
    }

    fn view(high: usize, from: usize, row: impl Fn(usize) -> [u8; W], head: usize, foot: usize) -> Picture {
        let mut rgba = Vec::new();
        for y in 0..high {
            let line = if y < head || y >= high - foot { let from_edge = if y < head { y } else { high - y };
                std::array::from_fn(|x| (x * 3 + from_edge * 50) as u8) } else { row(from + y) };
            for v in line {
                rgba.extend([v, v, v, 255]);
            }
        }
        Picture::new(W as u32, high as u32, 1.0, rgba).unwrap()
    }

    #[test]
    fn steps_of_any_size_make_the_page_again() {
        for flipped in [false, true] {
            let steps = [0, 90, 171, 240, 330, 331, 400];
            let at = |s: usize| if flipped { 400 - s } else { s };
            let mut strip = Strip::new(&view(200, at(0), page_row, 0, 0), flipped);
            for w in steps.windows(2) {
                let m = strip.add(&view(200, at(w[1]), page_row, 0, 0), 80);
                assert!(matches!(m, Moved::By { rows, .. } if rows == w[1] - w[0]), "{m:?}");
            }
            let p = strip.finish(100_000).unwrap();
            assert_eq!(p, view(600, 0, page_row, 0, 0));
        }
    }

    #[test]
    fn fixed_bars_are_there_once() {
        let mut strip = Strip::new(&view(200, 0, page_row, 24, 16), false);
        for from in [70, 150, 220] {
            assert!(matches!(strip.add(&view(200, from, page_row, 24, 16), 75), Moved::By { .. }));
        }
        let p = strip.finish(100_000).unwrap();
        assert_eq!(p, view(420, 0, page_row, 24, 16));
    }

    #[test]
    fn the_end_a_jump_and_the_limit() {
        let mut strip = Strip::new(&view(200, 0, page_row, 0, 0), false);
        assert_eq!(strip.add(&view(200, 0, page_row, 0, 0), 80), Moved::Not);
        assert_eq!(strip.add(&view(200, 900, page_row, 0, 0), 80), Moved::Lost);
        assert!(matches!(strip.add(&view(200, 50, page_row, 0, 0), 80), Moved::By { rows: 50, .. }), "goes on after a jump");
        assert_eq!(strip.finish(220).unwrap().height, 220);
    }

    #[test]
    fn a_blinking_part_does_not_matter() {
        let with = |from: usize, v: u8| {
            let p = view(200, from, page_row, 0, 0);
            let mut rgba = p.rgba.to_vec();
            for y in 80..100 {
                for x in 0..W {
                    rgba[(y * W + x) * 4..][..3].fill(v);
                }
            }
            Picture::new(W as u32, 200, 1.0, rgba).unwrap()
        };
        let mut strip = Strip::new(&with(0, 40), false);
        assert!(matches!(strip.add(&with(70, 200), 80), Moved::By { rows: 70, .. }));
    }

    #[test]
    fn repeated_lines_follow_the_wheel() {
        let table = |y: usize| page_row(y % 20);
        let mut strip = Strip::new(&view(200, 0, table, 0, 0), false);
        // The same after every 20 rows, so only the wheel can tell.
        assert!(matches!(strip.add(&view(200, 67, table, 0, 0), 65), Moved::By { rows: 67, .. }));
    }
}
