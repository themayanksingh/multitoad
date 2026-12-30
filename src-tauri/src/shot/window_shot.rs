//! A window's picture on the background the person chose, with a shadow of our own.

use anyhow::Result;
use objc2_core_foundation::CGSize;
use objc2_core_graphics::{CGColor, CGContext};

use super::picture::Canvas;
use super::{Picture, Rect};

/// Room round the window, in points.
pub const MARGIN: f64 = 56.0;

/// Puts `window` in the middle of `back` (or of nothing), with a soft shadow.
pub fn on_background(window: &Picture, back: Back) -> Result<Picture> {
    let scale = f64::from(window.scale);
    let edge = (MARGIN * scale).round();
    let own = window.bounds().moved(edge, edge);
    let (w, h) = (own.w + edge * 2.0, own.h + edge * 2.0);
    let mut canvas = Canvas::new(w as u32, h as u32)?;
    match back {
        Back::Nothing => {}
        Back::Color(color) => canvas.fill(Rect::new(0.0, 0.0, w, h), color),
        Back::Picture(picture) => canvas.draw_picture(&picture, cover(&picture, w, h))?,
    }
    let context = Some(canvas.context());
    CGContext::save_g_state(context);
    let shade = CGColor::new_generic_gray(0.0, 0.45);
    // Shadows ignore the flipped canvas, so down is negative here.
    let down = CGSize::new(0.0, -14.0 * scale);
    CGContext::set_shadow_with_color(context, down, 36.0 * scale, Some(&shade));
    canvas.draw_picture(window, own)?;
    CGContext::restore_g_state(Some(canvas.context()));
    canvas.finish(window.scale)
}

pub enum Back {
    Nothing,
    Color([u8; 4]),
    Picture(Picture),
}

/// Where to draw `picture` so it covers `w` × `h` without being stretched.
fn cover(picture: &Picture, w: f64, h: f64) -> Rect {
    let (pw, ph) = (f64::from(picture.width), f64::from(picture.height));
    let by = (w / pw).max(h / ph);
    Rect::new((w - pw * by) / 2.0, (h - ph * by) / 2.0, pw * by, ph * by)
}

/// `RRGGBB`, with or without #; `None` for anything else.
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8, 255])
}

/// The part of the desktop to show behind a window: `frame` and its margin, moved back inside the
/// screen when the window is near an edge.
pub fn behind(frame: Rect, screen: Rect) -> Rect {
    let want = Rect::new(
        frame.x - MARGIN,
        frame.y - MARGIN,
        frame.w + MARGIN * 2.0,
        frame.h + MARGIN * 2.0,
    );
    let slide = |at: f64, size: f64, from: f64, room: f64| {
        if size >= room { from } else { at.clamp(from, from + room - size) }
    };
    Rect::new(
        slide(want.x, want.w, screen.x, screen.w),
        slide(want.y, want.h, screen.y, screen.h),
        want.w.min(screen.w),
        want.h.min(screen.h),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_gets_room_and_a_shadow_below() {
        let window = Picture::new(40, 40, 1.0, [255, 0, 0, 255].repeat(1600)).unwrap();
        let p = on_background(&window, Back::Nothing).unwrap();
        assert_eq!((p.width, p.height), (152, 152));
        assert_eq!(p.pixel(76, 76), Some([255, 0, 0, 255]));
        let (above, below) = (p.pixel(76, 48).unwrap()[3], p.pixel(76, 103).unwrap()[3]);
        assert!(below > above, "the shadow falls the wrong way: {above} {below}");
        let white = on_background(&window, Back::Color([255; 4])).unwrap();
        assert!(white.is_opaque());
    }

    #[test]
    fn the_wallpaper_behind_stays_on_the_screen() {
        let screen = Rect::new(-100.0, 0.0, 1000.0, 800.0);
        let r = behind(Rect::new(-100.0, 700.0, 200.0, 100.0), screen);
        assert_eq!(r, Rect::new(-100.0, 588.0, 312.0, 212.0));
        let whole = behind(screen, screen);
        assert_eq!(whole, screen);
    }

    #[test]
    fn colours_are_checked() {
        assert_eq!(parse_color("#ff8000"), Some([255, 128, 0, 255]));
        assert_eq!(parse_color("ff80"), None);
        assert_eq!(parse_color("+12345"), None);
    }
}
