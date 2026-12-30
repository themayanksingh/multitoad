//! Finds edges, objects and colours in a picture.

use std::collections::HashMap;

use super::doc::Rgba;
use super::settings::{ColorFormat, Contrast};
use super::{Picture, Rect};

/// How different two colours are, 0 to 255.
fn apart(a: Rgba, b: Rgba) -> u8 {
    (0..4).map(|i| a[i].abs_diff(b[i])).max().unwrap_or(0)
}

/// Where the even colour under `at` ends to the left, top, right and bottom. `outer` goes on
/// past the edge until the colour is steady again, so it takes in a border or soft edge.
pub fn edges(p: &Picture, at: [i64; 2], tolerance: u8, outer: bool) -> Option<Rect> {
    let start = p.pixel(at[0], at[1])?;
    let reach = |dx: i64, dy: i64| {
        let get = |n: i64| p.pixel(at[0] + dx * n, at[1] + dy * n);
        let mut n = 0;
        while get(n + 1).is_some_and(|c| apart(c, start) <= tolerance) {
            n += 1;
        }
        if outer {
            while let (Some(a), Some(b)) = (get(n + 1), get(n + 2)) {
                if apart(a, b) <= tolerance / 2 && apart(a, start) > tolerance {
                    break;
                }
                n += 1;
            }
        }
        n
    };
    let (l, t, r, b) = (reach(-1, 0), reach(0, -1), reach(1, 0), reach(0, 1));
    let f = |v: i64| v as f64;
    Some(Rect::new(f(at[0] - l), f(at[1] - t), f(l + r + 1), f(t + b + 1)))
}

/// Which sides [`tighten`] may move: left, top, right, bottom.
pub type Sides = [bool; 4];
pub const ALL_SIDES: Sides = [true; 4];

/// `area` without the even-coloured rows and columns at its edges. Each side is compared with
/// its own outermost colour. `None` when nothing is inside.
pub fn tighten(p: &Picture, area: Rect, tolerance: u8, sides: Sides) -> Option<Rect> {
    let r = area.snapped().overlap(&p.bounds())?;
    let (mut l, mut t, mut right, mut b) = (r.x as i64, r.y as i64, r.right() as i64, r.bottom() as i64);
    let pixel = |x: i64, y: i64| p.pixel(x, y).unwrap_or_default();
    let even_row = |y: i64, l: i64, right: i64, c: Rgba| (l..right).all(|x| apart(pixel(x, y), c) <= tolerance);
    let even_column = |x: i64, t: i64, b: i64, c: Rgba| (t..b).all(|y| apart(pixel(x, y), c) <= tolerance);
    if sides[1] {
        let c = pixel(l, t);
        while t < b && even_row(t, l, right, c) {
            t += 1;
        }
    }
    if sides[3] {
        let c = pixel(l, b - 1);
        while b > t && even_row(b - 1, l, right, c) {
            b -= 1;
        }
    }
    if t >= b {
        return None;
    }
    if sides[0] {
        let c = pixel(l, t);
        while l < right && even_column(l, t, b, c) {
            l += 1;
        }
    }
    if sides[2] {
        let c = pixel(right - 1, t);
        while right > l && even_column(right - 1, t, b, c) {
            right -= 1;
        }
    }
    (l < right).then(|| Rect::new(l as f64, t as f64, (right - l) as f64, (b - t) as f64))
}

/// The box round the connected, even-coloured patch under `at`.
pub fn object(p: &Picture, at: [i64; 2], tolerance: u8) -> Option<Rect> {
    let start = p.pixel(at[0], at[1])?;
    let (w, h) = (i64::from(p.width), i64::from(p.height));
    let mut seen = vec![false; (w * h) as usize];
    let mut open = vec![at];
    seen[(at[1] * w + at[0]) as usize] = true;
    let (mut l, mut t, mut r, mut b) = (at[0], at[1], at[0], at[1]);
    while let Some([x, y]) = open.pop() {
        (l, t, r, b) = (l.min(x), t.min(y), r.max(x), b.max(y));
        for [x, y] in [[x - 1, y], [x + 1, y], [x, y - 1], [x, y + 1]] {
            if x < 0 || y < 0 || x >= w || y >= h || seen[(y * w + x) as usize] {
                continue;
            }
            if p.pixel(x, y).is_some_and(|c| apart(c, start) <= tolerance) {
                seen[(y * w + x) as usize] = true;
                open.push([x, y]);
            }
        }
    }
    Some(Rect::new(l as f64, t as f64, (r - l + 1) as f64, (b - t + 1) as f64))
}

pub fn average(p: &Picture, area: Rect) -> Option<Rgba> {
    let part = p.crop(area.snapped().overlap(&p.bounds())?).ok()?;
    let mut sums = [0u64; 4];
    for px in part.rgba.chunks_exact(4) {
        for (s, v) in sums.iter_mut().zip(px) {
            *s += u64::from(*v);
        }
    }
    let n = part.rgba.len() as u64 / 4;
    Some(sums.map(|s| ((s + n / 2) / n) as u8))
}

/// The two main colours in `area`: what is behind, and what stands out most from it.
pub fn pair(p: &Picture, area: Rect) -> Option<[Rgba; 2]> {
    let part = p.crop(area.snapped().overlap(&p.bounds())?).ok()?;
    let mut counts = HashMap::<Rgba, u32>::new();
    // Every pixel of a small area, a spread of a large one.
    let step = (part.rgba.len() / 4 / 40_000).max(1);
    for px in part.rgba.chunks_exact(4).step_by(step) {
        *counts.entry([px[0], px[1], px[2], px[3]]).or_default() += 1;
    }
    let total: u32 = counts.values().sum();
    let (behind, _) = counts.iter().max_by_key(|(c, n)| (**n, **c))?;
    // Letters have few pixels of their full colour, so a small share is enough.
    let least = (total / 2000).max(1);
    let front = counts
        .iter()
        .filter(|(_, n)| **n >= least)
        .max_by_key(|(c, n)| (apart(**c, *behind), **n, **c))
        .map(|(c, _)| *c)?;
    (apart(front, *behind) > 8).then_some([*behind, front])
}

/// The colour of the text or shape nearest `at`: what stands out most in a small square.
pub fn ink_near(p: &Picture, at: [i64; 2], reach: f64) -> Option<Rgba> {
    let square = Rect::new(at[0] as f64 - reach, at[1] as f64 - reach, reach * 2.0 + 1.0, reach * 2.0 + 1.0);
    let [behind, front] = pair(p, square)?;
    // With the pointer on the letter itself, that colour is the answer.
    let own = p.pixel(at[0], at[1])?;
    Some(if apart(own, behind) > 40 { own } else { front })
}

fn linear(v: u8) -> f64 {
    let v = f64::from(v) / 255.0;
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn wcag([r, g, b, _]: Rgba, [r2, g2, b2, _]: Rgba) -> f64 {
    let light = |r, g, b| 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
    let (a, b) = (light(r, g, b), light(r2, g2, b2));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// APCA 0.1.9 for `text` on `behind`.
fn apca(behind: Rgba, text: Rgba) -> f64 {
    let y = |[r, g, b, _]: Rgba| {
        let v = |v: u8| (f64::from(v) / 255.0).powf(2.4);
        let y = 0.212_672_9 * v(r) + 0.715_152_2 * v(g) + 0.072_175 * v(b);
        if y < 0.022 { y + (0.022 - y).powf(1.414) } else { y }
    };
    let (b, t) = (y(behind), y(text));
    if (b - t).abs() < 0.0005 {
        return 0.0;
    }
    let (by, ty, sign) = if b > t { (0.56, 0.57, 1.0) } else { (0.65, 0.62, -1.0) };
    let c = (b.powf(by) - t.powf(ty)) * 1.14 * sign;
    if c < 0.1 { 0.0 } else { (c - 0.027) * 100.0 * sign }
}

/// The contrast of a pair from [`pair`], ready to show.
pub fn contrast([behind, front]: [Rgba; 2], how: Contrast) -> String {
    match how {
        Contrast::Wcag => format!("{:.1}:1", (wcag(behind, front) * 10.0).floor() / 10.0),
        Contrast::Apca => format!("Lc {:.0}", apca(behind, front)),
    }
}

pub fn written([r, g, b, _]: Rgba, format: ColorFormat) -> String {
    match format {
        ColorFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        ColorFormat::Plain => format!("{r:02X}{g:02X}{b:02X}"),
        ColorFormat::Rgb => format!("rgb({r}, {g}, {b})"),
        ColorFormat::Hsl => {
            let [r, g, b] = [r, g, b].map(|v| f64::from(v) / 255.0);
            let (most, least) = (r.max(g).max(b), r.min(g).min(b));
            let (light, spread) = ((most + least) / 2.0, most - least);
            let strong = if spread == 0.0 { 0.0 } else { spread / (1.0 - (2.0 * light - 1.0).abs()) };
            let hue = if spread == 0.0 {
                0.0
            } else if most == r {
                ((g - b) / spread).rem_euclid(6.0)
            } else if most == g {
                (b - r) / spread + 2.0
            } else {
                (r - g) / spread + 4.0
            };
            format!("hsl({:.0}, {:.0}%, {:.0}%)", (hue * 60.0).round() % 360.0, strong * 100.0, light * 100.0)
        }
        ColorFormat::Oklch => {
            let [r, g, b] = [r, g, b].map(linear);
            let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_993_0 * b).cbrt();
            let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
            let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
            let light = 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s;
            let a = 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s;
            let b = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s;
            let strong = a.hypot(b);
            // A grey has no hue; rounding noise would show one.
            let hue = if strong < 0.0005 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
            format!("oklch({:.1}% {strong:.3} {hue:.1})", light * 100.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba = [255; 4];
    const INK: Rgba = [20, 20, 20, 255];

    /// A 20 × 10 dark box at 30, 20 on a 100 × 60 white page.
    fn page() -> Picture {
        let rgba = (0..100 * 60)
            .flat_map(|i| {
                let (x, y) = (i % 100, i / 100);
                if (30..50).contains(&x) && (20..30).contains(&y) { INK } else { WHITE }
            })
            .collect();
        Picture::new(100, 60, 1.0, rgba).unwrap()
    }

    #[test]
    fn edges_are_found_inside_and_beside_a_box() {
        let p = page();
        assert_eq!(edges(&p, [35, 25], 10, false), Some(Rect::new(30.0, 20.0, 20.0, 10.0)));
        assert_eq!(edges(&p, [10, 25], 10, false), Some(Rect::new(0.0, 0.0, 30.0, 60.0)));
        assert_eq!(edges(&p, [200, 25], 10, false), None);
    }

    #[test]
    fn the_outside_takes_in_a_soft_edge() {
        let row = [200, 200, 200, 120, 60, 10, 10, 10].iter().flat_map(|v| [*v, *v, *v, 255]).collect();
        let p = Picture::new(8, 1, 1.0, row).unwrap();
        assert_eq!(edges(&p, [1, 0], 10, false).unwrap().right(), 3.0);
        assert_eq!(edges(&p, [1, 0], 10, true).unwrap().right(), 5.0);
    }

    #[test]
    fn a_loose_selection_closes_on_what_is_inside() {
        let p = page();
        let box_ = Rect::new(30.0, 20.0, 20.0, 10.0);
        assert_eq!(tighten(&p, Rect::new(5.0, 5.0, 80.0, 50.0), 10, ALL_SIDES), Some(box_));
        assert_eq!(tighten(&p, Rect::new(-9.0, -9.0, 300.0, 300.0), 10, ALL_SIDES), Some(box_));
        let left = tighten(&p, Rect::new(5.0, 5.0, 80.0, 50.0), 10, [true, false, false, false]);
        assert_eq!(left, Some(Rect::new(30.0, 5.0, 55.0, 50.0)));
        assert_eq!(tighten(&p, Rect::new(0.0, 0.0, 10.0, 10.0), 10, ALL_SIDES), None);
        assert_eq!(tighten(&p, Rect::new(500.0, 0.0, 10.0, 10.0), 10, ALL_SIDES), None);
    }

    #[test]
    fn one_click_takes_the_whole_object() {
        assert_eq!(object(&page(), [31, 29], 10), Some(Rect::new(30.0, 20.0, 20.0, 10.0)));
        assert_eq!(object(&page(), [-1, 0], 10), None);
    }

    #[test]
    fn colours_are_written_every_way() {
        let c = [255, 128, 0, 255];
        assert_eq!(written(c, ColorFormat::Hex), "#FF8000");
        assert_eq!(written(c, ColorFormat::Plain), "FF8000");
        assert_eq!(written(c, ColorFormat::Rgb), "rgb(255, 128, 0)");
        assert_eq!(written(c, ColorFormat::Hsl), "hsl(30, 100%, 50%)");
        assert_eq!(written([255, 0, 0, 255], ColorFormat::Oklch), "oklch(62.8% 0.258 29.2)");
        assert_eq!(written(WHITE, ColorFormat::Oklch), "oklch(100.0% 0.000 0.0)");
        assert_eq!(written([255, 0, 1, 255], ColorFormat::Hsl), "hsl(0, 100%, 50%)");
    }

    #[test]
    fn contrast_matches_the_published_values() {
        let black = [0, 0, 0, 255];
        assert_eq!(contrast([WHITE, black], Contrast::Wcag), "21.0:1");
        assert_eq!(contrast([WHITE, black], Contrast::Apca), "Lc 106");
        assert_eq!(contrast([black, WHITE], Contrast::Apca), "Lc -108");
        assert_eq!(contrast([WHITE, [136, 136, 136, 255]], Contrast::Apca), "Lc 63");
        // 4.48 must not pass as 4.5.
        assert_eq!(contrast([WHITE, [119, 119, 119, 255]], Contrast::Wcag), "4.4:1");
    }

    #[test]
    fn the_pair_is_page_and_ink() {
        let p = page();
        assert_eq!(pair(&p, p.bounds()), Some([WHITE, INK]));
        assert_eq!(pair(&p, Rect::new(0.0, 0.0, 10.0, 10.0)), None);
        assert_eq!(ink_near(&p, [27, 25], 6.0), Some(INK));
        assert_eq!(average(&p, Rect::new(29.0, 20.0, 2.0, 1.0)), Some([138, 138, 138, 255]));
    }
}
