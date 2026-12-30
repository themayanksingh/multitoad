//! Paints drawings. The editor shows these same pixels, so the saved file looks like the screen.

use anyhow::Result;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringNSExtendedStringDrawing, NSColor, NSFont, NSFontAttributeName, NSFontWeightBold,
    NSForegroundColorAttributeName, NSGraphicsContext, NSStringDrawingOptions,
    NSStrokeColorAttributeName, NSStrokeWidthAttributeName,
};
use objc2_core_foundation::{CGPoint, CGSize};
use objc2_core_graphics::{
    CGBlendMode, CGColor, CGContext, CGGradient, CGGradientDrawingOptions, CGLineCap, CGLineJoin,
    CGPathDrawingMode,
};
use objc2_foundation::{NSAttributedString, NSDictionary, NSNumber, NSRect, NSSize, NSString};

use super::doc::{curve, Backdrop, distance, Doc, Fill, Head, Hide, Kind, Mark, Point, Rgba, Stroke, TextLook};
use super::picture::{cg_rect, srgb, Canvas};
use super::{Picture, Rect};

/// A drawing's pixels and where they go, in picture pixels.
#[derive(Clone)]
pub struct Painted {
    pub picture: Picture,
    pub at: Rect,
}

fn set_color(c: &CGContext, [r, g, b, a]: Rgba) {
    let [r, g, b, a] = [r, g, b, a].map(|v| f64::from(v) / 255.0);
    CGContext::set_rgb_fill_color(Some(c), r, g, b, a);
    CGContext::set_rgb_stroke_color(Some(c), r, g, b, a);
}

/// Black or white, whichever is easier to read on `color`.
pub fn ink_on([r, g, b, _]: Rgba) -> Rgba {
    let light = 0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b);
    if light > 160.0 { [20, 20, 22, 255] } else { [255; 4] }
}

fn path(c: &CGContext, points: &[Point], close: bool) {
    let c = Some(c);
    CGContext::begin_path(c);
    for (i, p) in points.iter().enumerate() {
        if i == 0 {
            CGContext::move_to_point(c, p[0], p[1]);
        } else {
            CGContext::add_line_to_point(c, p[0], p[1]);
        }
    }
    if close {
        CGContext::close_path(c);
    }
}

/// A repeatable random number from -1 to 1.
fn wobble(seed: u64, i: u64) -> f64 {
    let mut v = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ i.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 31;
    v = v.wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^= v >> 29;
    (v % 20_001) as f64 / 10_000.0 - 1.0
}

/// `points` with small bends, as a hand draws them.
fn by_hand(points: &[Point], seed: u64, amount: f64) -> Vec<Point> {
    let mut out = Vec::new();
    let mut walked = 0.0;
    let step = amount * 14.0;
    for pair in points.windows(2) {
        let long = distance(pair[0], pair[1]);
        let count = (long / step).ceil().max(1.0) as usize;
        for i in 0..count {
            let t = i as f64 / count as f64;
            let n = ((walked + long * t) / step) as u64;
            out.push([0, 1].map(|axis| {
                pair[0][axis]
                    + (pair[1][axis] - pair[0][axis]) * t
                    + wobble(seed + axis as u64 * 977, n) * amount
            }));
        }
        walked += long;
    }
    out.extend(points.last());
    smooth(&out)
}

/// Rounds the corners between points.
fn smooth(points: &[Point]) -> Vec<Point> {
    let mut points = points.to_vec();
    for _ in 0..2 {
        if points.len() < 3 {
            return points;
        }
        let mut next = vec![points[0]];
        for pair in points.windows(2) {
            let at = |t: f64| [0, 1].map(|i| pair[0][i] + (pair[1][i] - pair[0][i]) * t);
            next.extend([at(0.25), at(0.75)]);
        }
        next.extend(points.last());
        points = next;
    }
    points
}

fn stroke(c: &CGContext, points: &[Point], wide: f64, look: Stroke, seed: u64, close: bool) {
    let some = Some(c);
    CGContext::set_line_width(some, wide);
    CGContext::set_line_cap(some, CGLineCap::Round);
    CGContext::set_line_join(some, CGLineJoin::Round);
    let mut points = points.to_vec();
    if close {
        points.extend(points.first().copied());
    }
    if look == Stroke::Dashed {
        let dash = [wide * 2.5, wide * 2.5];
        // SAFETY: the pointer is to two numbers, which the call copies.
        unsafe { CGContext::set_line_dash(some, 0.0, dash.as_ptr(), 2) };
    }
    if look == Stroke::Hand {
        for pass in 0..2 {
            path(c, &by_hand(&points, seed * 31 + pass, wide.max(1.5) * 0.5), false);
            CGContext::set_line_width(some, wide * 0.8);
            CGContext::stroke_path(some);
        }
    } else {
        // Closing gives the last corner a proper join.
        path(c, &points, close);
        CGContext::stroke_path(some);
    }
    // SAFETY: no dashes.
    unsafe { CGContext::set_line_dash(some, 0.0, std::ptr::null(), 0) };
}

fn fill_points(c: &CGContext, points: &[Point]) {
    path(c, points, true);
    CGContext::fill_path(Some(c));
}

fn oval(r: Rect) -> Vec<Point> {
    (0..96)
        .map(|i| {
            let a = f64::from(i) / 96.0 * std::f64::consts::TAU;
            [r.x + r.w / 2.0 * (1.0 + a.cos()), r.y + r.h / 2.0 * (1.0 + a.sin())]
        })
        .collect()
}

fn box_points(r: Rect) -> Vec<Point> {
    vec![[r.x, r.y], [r.right(), r.y], [r.right(), r.bottom()], [r.x, r.bottom()]]
}

fn rounded(c: &CGContext, r: Rect, radius: f64) {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    // SAFETY: a null transform is allowed.
    let shape = unsafe {
        objc2_core_graphics::CGPath::with_rounded_rect(cg_rect(r), radius, radius, std::ptr::null())
    };
    CGContext::begin_path(Some(c));
    CGContext::add_path(Some(c), Some(&shape));
}

fn arrow(c: &CGContext, m: &Mark, line: &[Point], head: Head, wide: f64) {
    let (Some(&tip), Some(&start)) = (line.last(), line.first()) else { return };
    let total: f64 = line.windows(2).map(|w| distance(w[0], w[1])).sum();
    let size = (wide * 4.2 + 4.0).min(total * 0.75);
    let wing = |tip: Point, back: Point| {
        let long = distance(tip, back).max(0.001);
        let d = [(back[0] - tip[0]) / long, (back[1] - tip[1]) / long];
        let at = |side: f64| {
            [tip[0] + (d[0] - d[1] * side) * size, tip[1] + (d[1] + d[0] * side) * size]
        };
        (at(0.5), at(-0.5), [tip[0] + d[0] * size * 0.8, tip[1] + d[1] * size * 0.8])
    };
    // Where the line is `far` from the end, so the head follows a bend.
    let before = |mut points: Box<dyn Iterator<Item = &Point> + '_>, far: f64| {
        let end = points.next().copied().unwrap_or(tip);
        points.find(|p| distance(**p, end) >= far).copied()
    };
    let back = before(Box::new(line.iter().rev()), size).unwrap_or(start);
    let (a, b, neck) = wing(tip, back);
    let mut body: Vec<Point> = line.to_vec();
    let shorten = |body: &mut Vec<Point>, end: Point, neck: Point| {
        body.retain(|p| distance(*p, end) >= size * 0.8);
        body.push(neck);
    };
    match head {
        Head::Open => {
            stroke(c, &body, wide, m.stroke, m.seed, false);
            stroke(c, &[a, tip, b], wide, if m.stroke == Stroke::Hand { Stroke::Hand } else { Stroke::Plain }, m.seed + 5, false);
        }
        Head::Tapered => {
            shorten(&mut body, tip, neck);
            let long: f64 = body.windows(2).map(|w| distance(w[0], w[1])).sum::<f64>().max(0.001);
            let (mut left, mut right, mut walked) = (Vec::new(), Vec::new(), 0.0);
            for i in 0..body.len() {
                let (p, q) = (body[i.saturating_sub(1)], body[(i + 1).min(body.len() - 1)]);
                if i > 0 {
                    walked += distance(body[i - 1], body[i]);
                }
                let d = distance(p, q).max(0.001);
                let half = wide * (0.15 + 0.65 * walked / long);
                let n = [-(q[1] - p[1]) / d * half, (q[0] - p[0]) / d * half];
                left.push([body[i][0] + n[0], body[i][1] + n[1]]);
                right.push([body[i][0] - n[0], body[i][1] - n[1]]);
            }
            left.extend(right.into_iter().rev());
            fill_points(c, &left);
            fill_points(c, &[a, tip, b, neck]);
        }
        Head::Filled | Head::Double => {
            shorten(&mut body, tip, neck);
            let mut heads = vec![[a, tip, b, neck]];
            if head == Head::Double {
                let back = before(Box::new(line.iter()), size).unwrap_or(tip);
                let (a, b, neck) = wing(start, back);
                body.reverse();
                shorten(&mut body, start, neck);
                heads.push([a, start, b, neck]);
            }
            stroke(c, &body, wide, m.stroke, m.seed, false);
            CGContext::set_line_width(Some(c), wide * 0.4);
            for head in heads {
                path(c, &head, true);
                CGContext::draw_path(Some(c), CGPathDrawingMode::FillStroke);
            }
        }
    }
}

type Attributes = Retained<NSDictionary<NSString, AnyObject>>;

fn attributed(text: &str, size: f64, color: Rgba, outline: Option<Rgba>) -> Retained<NSAttributedString> {
    let ns = |[r, g, b, a]: Rgba| {
        let [r, g, b, a] = [r, g, b, a].map(|v| f64::from(v) / 255.0);
        NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
    };
    // SAFETY: AppKit constants, and each attribute has the type AppKit documents for its key.
    unsafe {
        let font = NSFont::systemFontOfSize_weight(size.max(1.0), NSFontWeightBold);
        let mut keys: Vec<&NSString> = vec![NSFontAttributeName, NSForegroundColorAttributeName];
        let mut values: Vec<Retained<AnyObject>> =
            vec![Retained::cast_unchecked(font), Retained::cast_unchecked(ns(color))];
        if let Some(outline) = outline {
            keys.extend([NSStrokeColorAttributeName, NSStrokeWidthAttributeName]);
            values.push(Retained::cast_unchecked(ns(outline)));
            values.push(Retained::cast_unchecked(NSNumber::new_f64(22.0)));
        }
        let attributes: Attributes = NSDictionary::from_retained_objects(&keys, &values);
        NSAttributedString::initWithString_attributes(
            NSAttributedString::alloc(),
            &NSString::from_str(text),
            Some(&attributes),
        )
    }
}

pub fn text_padding(size: f64, look: TextLook) -> f64 {
    if look == TextLook::Boxed { size * 0.4 } else { 0.0 }
}

/// How much room `text` takes at `size` pixels.
pub fn text_size(text: &str, size: f64, look: TextLook) -> [f64; 2] {
    // An empty last line still needs its height, and an empty text room for the caret.
    let measured = if text.is_empty() || text.ends_with('\n') { format!("{text} ") } else { text.into() };
    let string = attributed(&measured, size, [0, 0, 0, 255], None);
    let r = string.boundingRectWithSize_options_context(
        NSSize::new(1e7, 1e7),
        NSStringDrawingOptions::UsesLineFragmentOrigin,
        None,
    );
    let pad = text_padding(size, look) * 2.0;
    [r.size.width.ceil() + pad, r.size.height.ceil() + pad]
}

fn write(c: &CGContext, string: &NSAttributedString, r: Rect) {
    NSGraphicsContext::saveGraphicsState_class();
    let context = NSGraphicsContext::graphicsContextWithCGContext_flipped(c, true);
    NSGraphicsContext::setCurrentContext(Some(&context));
    let to = NSRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w + 2.0, r.h + 2.0));
    string.drawWithRect_options_context(to, NSStringDrawingOptions::UsesLineFragmentOrigin, None);
    NSGraphicsContext::restoreGraphicsState_class();
}

/// Paints `mark`. `below` gives what is under it, for blur and the magnifier.
pub fn paint(mark: &Mark, doc: &Doc, below: &dyn Fn(Rect) -> Result<Picture>) -> Result<Option<Painted>> {
    let scale = doc.scale();
    let mut at = mark.bounds(scale);
    match &mark.kind {
        // Painted together, by `spotlights`.
        Kind::Spotlight { .. } => return Ok(None),
        Kind::Hide { rect, how, strength, words } => {
            let Some(part) = rect.snapped().overlap(&doc.frame) else { return Ok(None) };
            let picture = hide(&below(part)?, *how, cell(*strength, scale), part, words)?;
            return Ok(Some(Painted { picture, at: part }));
        }
        Kind::Overlay { rect, picture, clear } => {
            let mut p = picture.clone();
            if *clear < 10 {
                let mut rgba = p.rgba.to_vec();
                for px in rgba.chunks_exact_mut(4) {
                    px[3] = (u16::from(px[3]) * u16::from(*clear) / 10) as u8;
                }
                p.rgba = rgba.into();
            }
            return Ok(Some(Painted { picture: p, at: *rect }));
        }
        _ => {}
    }
    // Nothing outside the shown part is needed.
    let Some(seen) = at.overlap(&doc.frame) else { return Ok(None) };
    at = Rect::new(seen.x.floor(), seen.y.floor(), seen.w.ceil() + 1.0, seen.h.ceil() + 1.0);
    let mut canvas = Canvas::new(at.w as u32, at.h as u32)?;
    CGContext::translate_ctm(Some(canvas.context()), -at.x, -at.y);
    draw(&mut canvas, mark, scale, below)?;
    Ok(Some(Painted { picture: canvas.finish(doc.base.scale)?, at }))
}

fn draw(canvas: &mut Canvas, m: &Mark, scale: f64, below: &dyn Fn(Rect) -> Result<Picture>) -> Result<()> {
    let wide = (m.size * scale).max(0.5);
    let c: &CGContext = canvas.context();
    set_color(c, m.color);
    let tint = [m.color[0], m.color[1], m.color[2], m.color[3] / 4];
    let shape = |points: Vec<Point>, fill: Fill| {
        if fill != Fill::None {
            set_color(c, if fill == Fill::Tint { tint } else { m.color });
            fill_points(c, &points);
            set_color(c, m.color);
        }
        if fill != Fill::Solid {
            stroke(c, &points, wide, m.stroke, m.seed, true);
        }
    };
    match &m.kind {
        Kind::Arrow { from, to, bend, head } => arrow(c, m, &curve(*from, *bend, *to), *head, wide),
        Kind::Line { from, to } => stroke(c, &[*from, *to], wide, m.stroke, m.seed, false),
        Kind::Rectangle { rect, fill } => shape(box_points(*rect), *fill),
        Kind::Oval { rect, fill } => shape(oval(*rect), *fill),
        Kind::Free { points } => match points[..] {
            [p] => fill_points(c, &oval(Rect::new(p[0] - wide / 2.0, p[1] - wide / 2.0, wide, wide))),
            _ => stroke(c, &smooth(points), wide, m.stroke, m.seed, false),
        },
        Kind::Highlight { points } => {
            CGContext::set_line_width(Some(c), wide * 4.0);
            CGContext::set_line_cap(Some(c), CGLineCap::Butt);
            CGContext::set_line_join(Some(c), CGLineJoin::Round);
            let mut points = smooth(points);
            if let [p] = points[..] {
                points.push([p[0] + 1.0, p[1]]);
            }
            path(c, &points, false);
            // Like a real marker: it darkens a light page and keeps the letters black. On a dark
            // page that would show nothing, so there it lightens.
            CGContext::replace_path_with_stroked_path(Some(c));
            let covered = Rect::from_cg(CGContext::path_bounding_box(Some(c))).snapped();
            CGContext::clip(Some(c));
            let Ok(under) = below(covered) else { return Ok(()) };
            let dark = super::measure::average(&under, under.bounds())
                .is_some_and(|c| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]) < 240 && c[3] > 128);
            canvas.draw_picture(&under, covered)?;
            let c: &CGContext = canvas.context();
            if dark {
                set_color(c, [m.color[0], m.color[1], m.color[2], 96]);
            } else {
                CGContext::set_blend_mode(Some(c), CGBlendMode::Multiply);
            }
            CGContext::fill_rect(Some(c), cg_rect(covered));
        }
        Kind::Text { at, text, look } => {
            let [w, h] = text_size(text, wide, *look);
            let r = Rect::new(at[0], at[1], w, h);
            let pad = text_padding(wide, *look);
            let inner = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad * 2.0);
            let ink = ink_on(m.color);
            match look {
                TextLook::Plain => write(c, &attributed(text, wide, m.color, None), inner),
                TextLook::Outlined => {
                    // The outline first, so it never covers thin letters.
                    write(c, &attributed(text, wide, ink, Some(ink)), inner);
                    write(c, &attributed(text, wide, m.color, None), inner);
                }
                TextLook::Boxed => {
                    rounded(c, r, wide * 0.35);
                    CGContext::fill_path(Some(c));
                    write(c, &attributed(text, wide, ink, None), inner);
                }
            }
        }
        Kind::Counter { at, number } => {
            let r = m.counter_radius(scale);
            fill_points(c, &oval(Rect::new(at[0] - r, at[1] - r, r * 2.0, r * 2.0)));
            let size = r * if *number > 9 { 1.0 } else { 1.2 };
            let label = number.to_string();
            let [w, h] = text_size(&label, size, TextLook::Plain);
            let string = attributed(&label, size, ink_on(m.color), None);
            write(c, &string, Rect::new(at[0] - w / 2.0, at[1] - h / 2.0, w, h));
        }
        Kind::Ruler { from, to, pixels } => ruler(c, *from, *to, *pixels, m.color, scale),
        Kind::Magnifier { from, at, radius, zoom } => {
            let small = radius / zoom;
            let source = Rect::new(from[0] - small, from[1] - small, small * 2.0, small * 2.0);
            let picture = below(source.snapped()).ok();
            let line = 2.0 * scale;
            CGContext::set_line_width(Some(c), line);
            // Lines from the small circle to the large one, along both sides.
            let far = distance(*from, *at);
            if far > radius + small {
                let d = [(at[0] - from[0]) / far, (at[1] - from[1]) / far];
                for side in [1.0, -1.0] {
                    let n = [-d[1] * side, d[0] * side];
                    path(c, &[
                        [from[0] + n[0] * small, from[1] + n[1] * small],
                        [at[0] + n[0] * radius, at[1] + n[1] * radius],
                    ], false);
                    CGContext::stroke_path(Some(c));
                }
            }
            path(c, &oval(source), true);
            CGContext::stroke_path(Some(c));
            let big = Rect::new(at[0] - radius, at[1] - radius, radius * 2.0, radius * 2.0);
            CGContext::save_g_state(Some(c));
            path(c, &oval(big), true);
            CGContext::clip(Some(c));
            if let Some(picture) = picture {
                canvas.draw_picture(&picture, big)?;
            }
            let c: &CGContext = canvas.context();
            CGContext::restore_g_state(Some(c));
            CGContext::set_line_width(Some(c), line * 1.5);
            path(c, &oval(big), true);
            CGContext::stroke_path(Some(c));
        }
        Kind::Hide { .. } | Kind::Spotlight { .. } | Kind::Overlay { .. } => {}
    }
    Ok(())
}

fn ruler(c: &CGContext, from: Point, to: Point, pixels: bool, color: Rgba, scale: f64) {
    let long = distance(from, to);
    let d = [(to[0] - from[0]) / long.max(0.001), (to[1] - from[1]) / long.max(0.001)];
    let end = |p: Point| {
        let n = [-d[1] * 5.0 * scale, d[0] * 5.0 * scale];
        [[p[0] + n[0], p[1] + n[1]], [p[0] - n[0], p[1] - n[1]]]
    };
    CGContext::set_line_width(Some(c), scale);
    for line in [[from, to], end(from), end(to)] {
        path(c, &line, false);
        CGContext::stroke_path(Some(c));
    }
    let (one, unit) = if pixels { (1.0, "px") } else { (scale, "pt") };
    let label = format!("{} {unit}", (long / one * 10.0).round() / 10.0);
    let size = 11.0 * scale;
    let [w, h] = text_size(&label, size, TextLook::Boxed);
    let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
    // Beside a line that is too short to hold it.
    let aside = if long < w.max(h) * 1.6 { [d[1].abs() * (w / 2.0 + 8.0 * scale), d[0].abs() * (h / 2.0 + 8.0 * scale)] } else { [0.0; 2] };
    let r = Rect::new(middle[0] - w / 2.0 + aside[0], middle[1] - h / 2.0 + aside[1], w, h);
    rounded(c, r, 4.0 * scale);
    CGContext::fill_path(Some(c));
    let pad = text_padding(size, TextLook::Boxed);
    let inner = Rect::new(r.x + pad, r.y + pad, r.w - pad * 2.0, r.h - pad * 2.0);
    write(c, &attributed(&label, size, ink_on(color), None), inner);
}

/// The average colour of the picture's outermost pixels.
fn edge_color(p: &Picture) -> Rgba {
    let (w, h) = (i64::from(p.width), i64::from(p.height));
    let edge = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    // The most common colour, not the mean: a letter on the edge must not grey a white page.
    let mut counts = std::collections::HashMap::<[u8; 3], (u32, Rgba)>::new();
    for (x, y) in edge {
        let c = p.pixel(x, y).unwrap_or_default();
        let entry = counts.entry([c[0] / 8, c[1] / 8, c[2] / 8]).or_insert((0, c));
        entry.0 += 1;
    }
    counts.into_values().max_by_key(|(n, c)| (*n, *c)).map_or([0; 4], |(_, c)| c)
}

/// Hides what `p` shows. The result holds nothing that could bring the original back: every
/// block is the average of many pixels, with a little noise so averages can't be matched.
/// How many pixels become one when hiding. Even the weakest is half a line of ordinary
/// text, on any screen, so the letters cannot be made out.
fn cell(strength: u8, scale: f64) -> f64 {
    (f64::from(strength) * 2.0 + 6.0) * scale.max(1.0)
}

fn hide(p: &Picture, how: Hide, cell: f64, at: Rect, words: &[Rect]) -> Result<Picture> {
    if how == Hide::Erase {
        let color = edge_color(p);
        return Picture::new(p.width, p.height, p.scale, color.repeat(p.rgba.len() / 4));
    }
    let small = |v: u32| ((f64::from(v) / cell).ceil() as u32).max(1);
    let (sw, sh) = (small(p.width), small(p.height));
    let mut blocks = averaged(p, sw, sh);
    let seed = u64::from(p.width) * 31 + u64::from(p.height);
    for (i, px) in blocks.chunks_exact_mut(4).enumerate() {
        let noise = wobble(seed, i as u64) * 6.0;
        for v in &mut px[..3] {
            *v = (f64::from(*v) + noise).clamp(0.0, 255.0) as u8;
        }
    }
    let blocks = Picture::new(sw, sh, 1.0, blocks)?;
    let hidden = if how == Hide::Pixels {
        let mut out = Vec::with_capacity(p.rgba.len());
        for y in 0..p.height {
            for x in 0..p.width {
                let from = (i64::from(x * sw / p.width), i64::from(y * sh / p.height));
                out.extend(blocks.pixel(from.0, from.1).unwrap_or_default());
            }
        }
        Picture::new(p.width, p.height, p.scale, out)?
    } else {
        soft(&blocks, p.width, p.height, p.scale)?
    };
    // Until the words are known everything is hidden, so nothing shows by accident.
    if how != Hide::Text || words.is_empty() {
        return Ok(hidden);
    }
    // Only the words; the rest stays as it was.
    let mut out = p.rgba.to_vec();
    for word in words {
        let Some(r) = word.moved(-at.x, -at.y).snapped().overlap(&p.bounds()) else { continue };
        for y in r.y as usize..r.bottom() as usize {
            let row = y * p.width as usize * 4;
            let (from, to) = (row + r.x as usize * 4, row + r.right() as usize * 4);
            out[from..to].copy_from_slice(&hidden.rgba[from..to]);
        }
    }
    Picture::new(p.width, p.height, p.scale, out)
}

fn averaged(p: &Picture, w: u32, h: u32) -> Vec<u8> {
    let mut sums = vec![[0u64; 5]; (w * h) as usize];
    for (i, px) in p.rgba.chunks_exact(4).enumerate() {
        let (x, y) = (i as u32 % p.width, i as u32 / p.width);
        let sum = &mut sums[((y * h / p.height) * w + x * w / p.width) as usize];
        for (s, v) in sum.iter_mut().zip(px) {
            *s += u64::from(*v);
        }
        sum[4] += 1;
    }
    sums.iter().flat_map(|s| [0, 1, 2, 3].map(|i| (s[i] / s[4].max(1)) as u8)).collect()
}

/// Small blocks spread smoothly over a large area, with no grid showing through.
fn soft(p: &Picture, w: u32, h: u32, scale: f32) -> Result<Picture> {
    // The four blocks round each pixel and their shares (a cubic B-spline).
    let shares = |size: u32, small: u32| -> Vec<([usize; 4], [f32; 4])> {
        (0..size)
            .map(|v| {
                let at = (v as f32 + 0.5) / size as f32 * small as f32 - 0.5;
                let (first, t) = (at.floor() as i64 - 1, at - at.floor());
                let u = 1.0 - t;
                let parts = [
                    u * u * u,
                    3.0 * t * t * t - 6.0 * t * t + 4.0,
                    3.0 * u * u * u - 6.0 * u * u + 4.0,
                    t * t * t,
                ];
                let index = [0, 1, 2, 3].map(|i| (first + i).clamp(0, i64::from(small) - 1) as usize);
                (index, parts.map(|v| v / 6.0))
            })
            .collect()
    };
    let (across, down) = (shares(w, p.width), shares(h, p.height));
    let wide = p.width as usize * 4;
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for (rows, by) in &down {
        let row: Vec<f32> = (0..wide)
            .map(|i| (0..4).map(|n| f32::from(p.rgba[rows[n] * wide + i]) * by[n]).sum())
            .collect();
        for (blocks, by) in &across {
            for i in 0..4 {
                let v: f32 = (0..4).map(|n| row[blocks[n] * 4 + i] * by[n]).sum();
                out.push(v.round() as u8);
            }
        }
    }
    Picture::new(w, h, scale, out)
}

/// The dark layer with its lit holes, `by` times the size of the shown part.
pub fn spotlights(doc: &Doc, by: f64) -> Result<Option<Picture>> {
    let lit: Vec<(Rect, u8)> = doc
        .marks
        .iter()
        .filter_map(|m| match m.kind {
            Kind::Spotlight { rect, dark } => Some((rect, dark)),
            _ => None,
        })
        .collect();
    let Some(dark) = lit.iter().map(|(_, dark)| *dark).max() else { return Ok(None) };
    let to = |v: f64| ((v * by).round() as u32).max(1);
    let mut canvas = Canvas::new(to(doc.frame.w), to(doc.frame.h))?;
    let shade = (f64::from(dark.clamp(1, 9)) * 25.5) as u8;
    let all = Rect::new(0.0, 0.0, f64::from(to(doc.frame.w)), f64::from(to(doc.frame.h)));
    canvas.fill(all, [0, 0, 0, shade]);
    let c = canvas.context();
    CGContext::set_blend_mode(Some(c), CGBlendMode::Clear);
    for (rect, _) in lit {
        rounded(c, rect.moved(-doc.frame.x, -doc.frame.y).scaled(by), 6.0 * doc.scale() * by);
        CGContext::fill_path(Some(c));
    }
    CGContext::set_blend_mode(Some(c), CGBlendMode::Normal);
    canvas.finish(doc.base.scale).map(Some)
}

/// The base and the first `count` drawings, inside `area`.
pub fn flatten(doc: &Doc, count: usize, area: Rect) -> Result<Picture> {
    let area = area.snapped();
    let mut canvas = Canvas::new(area.w as u32, area.h as u32)?;
    if let Some(part) = area.overlap(&doc.base.bounds()) {
        canvas.draw_picture(&doc.base.crop(part)?, part.moved(-area.x, -area.y))?;
    }
    for (i, mark) in doc.marks[..count].iter().enumerate() {
        if mark.bounds(doc.scale()).overlap(&area).is_none() {
            continue;
        }
        if let Some(p) = paint(mark, doc, &|r| flatten(doc, i, r))? {
            canvas.draw_picture(&p.picture, p.at.moved(-area.x, -area.y))?;
        }
    }
    canvas.finish(doc.base.scale)
}

/// The finished picture, as it is copied and saved.
pub fn export(doc: &Doc) -> Result<Picture> {
    let mut picture = flatten(doc, doc.marks.len(), doc.frame)?;
    if let Some(dark) = spotlights(doc, 1.0)? {
        let mut canvas = Canvas::new(picture.width, picture.height)?;
        canvas.draw_picture(&picture, picture.bounds())?;
        canvas.draw_picture(&dark, picture.bounds())?;
        picture = canvas.finish(doc.base.scale)?;
    }
    let Some(back) = &doc.backdrop else { return Ok(picture) };
    let (layer, own) = backdrop(doc, back)?;
    let mut canvas = Canvas::new(layer.width, layer.height)?;
    canvas.draw_picture(&layer, layer.bounds())?;
    CGContext::save_g_state(Some(canvas.context()));
    rounded(canvas.context(), own, back.corners * doc.scale());
    CGContext::clip(Some(canvas.context()));
    canvas.draw_picture(&picture, own)?;
    CGContext::restore_g_state(Some(canvas.context()));
    canvas.finish(doc.base.scale)
}

/// What is behind the picture, with a white page where it goes, and where that is.
pub fn backdrop(doc: &Doc, back: &Backdrop) -> Result<(Picture, Rect)> {
    let scale = doc.scale();
    let edge = (back.padding * scale).round();
    let own = Rect::new(edge, edge, doc.frame.w, doc.frame.h);
    let all = Rect::new(0.0, 0.0, own.w + edge * 2.0, own.h + edge * 2.0);
    let canvas = Canvas::new(all.w as u32, all.h as u32)?;
    let c = canvas.context();
    gradient(c, back.colors, all)?;
    if back.shadow {
        let shade = CGColor::new_generic_gray(0.0, 0.4);
        let down = CGSize::new(0.0, -10.0 * scale);
        CGContext::set_shadow_with_color(Some(c), down, 30.0 * scale, Some(&shade));
    }
    set_color(c, [255; 4]);
    rounded(c, own, back.corners * scale);
    CGContext::fill_path(Some(c));
    Ok((canvas.finish(doc.base.scale)?, own))
}

fn gradient(c: &CGContext, colors: [Rgba; 2], r: Rect) -> Result<()> {
    let parts: Vec<f64> = colors.iter().flatten().map(|v| f64::from(*v) / 255.0).collect();
    let stops = [0.0, 1.0];
    // SAFETY: two colours of four parts, and two stops, all copied by the call.
    let gradient = unsafe {
        CGGradient::with_color_components(Some(&*srgb()?), parts.as_ptr(), stops.as_ptr(), 2)
    };
    let (from, to) = (CGPoint::new(r.x, r.y), CGPoint::new(r.right(), r.bottom()));
    CGContext::draw_linear_gradient(Some(c), gradient.as_deref(), from, to, CGGradientDrawingOptions::empty());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::doc::tests::{doc, mark};
    use super::*;

    fn with(kind: Kind) -> Picture {
        let mut d = doc(200, 200);
        assert!(d.add(mark(kind)));
        export(&d).unwrap()
    }

    #[test]
    fn shapes_are_painted_where_they_were_drawn() {
        let r = Rect::new(20.0, 40.0, 100.0, 60.0);
        let p = with(Kind::Rectangle { rect: r, fill: Fill::None });
        assert_eq!(p.pixel(20, 70), Some([255, 0, 0, 255]));
        assert_eq!(p.pixel(70, 70), Some([255; 4]));
        let p = with(Kind::Oval { rect: r, fill: Fill::Solid });
        assert_eq!(p.pixel(70, 70), Some([255, 0, 0, 255]));
        assert_eq!(p.pixel(22, 42), Some([255; 4]));
        let p = with(Kind::Arrow { from: [20.0, 100.0], to: [180.0, 100.0], bend: None, head: Head::Filled });
        assert_eq!(p.pixel(60, 100), Some([255, 0, 0, 255]));
        assert!(p.pixel(165, 105).unwrap()[1] < 40);
        assert_eq!(p.pixel(25, 105), Some([255; 4]));
    }

    #[test]
    fn text_reads_top_to_bottom_and_every_script_has_width() {
        let p = with(Kind::Text { at: [10.0, 10.0], text: "L".into(), look: TextLook::Boxed });
        assert!(p.rgba.chunks_exact(4).any(|v| v[1] < 40));
        let [one, line] = text_size("a", 20.0, TextLook::Plain);
        assert!(text_size("a\nb", 20.0, TextLook::Plain)[1] > line * 1.8);
        assert!(text_size("a\n", 20.0, TextLook::Plain)[1] > line * 1.8);
        assert!(text_size("नमस्ते 👋🏽", 20.0, TextLook::Plain)[0] > one * 3.0);
        assert!(text_size("", 20.0, TextLook::Plain)[1] > 10.0);
    }

    /// Black and white columns, one pixel wide: as fine as text gets.
    fn striped() -> Doc {
        let rgba = (0..120 * 60).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [255; 4] }).collect();
        Doc::new(Picture::new(120, 60, 1.0, rgba).unwrap())
    }

    #[test]
    fn hidden_parts_hold_nothing_of_the_original() {
        for how in [Hide::Blur, Hide::Pixels] {
            let mut d = striped();
            d.add(mark(Kind::Hide { rect: Rect::new(20.0, 10.0, 60.0, 30.0), how, strength: 1, words: vec![] }));
            let p = export(&d).unwrap();
            for y in 10..40 {
                for x in 20..80 {
                    let v = p.pixel(x, y).unwrap()[0];
                    assert!((90..=165).contains(&v), "{how:?} shows {v} at {x},{y}");
                }
            }
            assert_eq!(p.pixel(10, 5), Some([0, 0, 0, 255]));
        }
    }

    #[test]
    fn erasing_uses_the_colour_around_and_covers_drawings_below() {
        let mut d = doc(100, 100);
        d.add(mark(Kind::Line { from: [30.0, 50.0], to: [70.0, 50.0] }));
        let rect = Rect::new(20.0, 20.0, 60.0, 60.0);
        d.add(mark(Kind::Hide { rect, how: Hide::Erase, strength: 1, words: vec![] }));
        assert_eq!(export(&d).unwrap().pixel(50, 50), Some([255; 4]));
    }

    #[test]
    fn only_words_are_hidden_when_asked() {
        let mut d = striped();
        let words = vec![Rect::new(30.0, 20.0, 10.0, 10.0)];
        d.add(mark(Kind::Hide { rect: Rect::new(20.0, 10.0, 60.0, 30.0), how: Hide::Text, strength: 3, words }));
        let p = export(&d).unwrap();
        assert!((90..=165).contains(&p.pixel(35, 25).unwrap()[0]));
        assert_eq!(p.pixel(50, 25), Some([0, 0, 0, 255]));
    }

    #[test]
    fn a_spotlight_darkens_only_the_rest() {
        let mut d = doc(100, 100);
        d.add(mark(Kind::Spotlight { rect: Rect::new(30.0, 30.0, 40.0, 40.0), dark: 5 }));
        let p = export(&d).unwrap();
        assert_eq!(p.pixel(50, 50), Some([255; 4]));
        assert!(p.pixel(5, 5).unwrap()[0] < 140);
    }

    #[test]
    fn the_magnifier_shows_the_right_place_larger() {
        let mut rgba = vec![255u8; 200 * 200 * 4];
        for y in 48..52 {
            for x in 48..52 {
                rgba[(y * 200 + x) * 4 + 1] = 0;
            }
        }
        let mut d = Doc::new(Picture::new(200, 200, 1.0, rgba).unwrap());
        d.add(mark(Kind::Magnifier { from: [50.0, 50.0], at: [140.0, 140.0], radius: 30.0, zoom: 3.0 }));
        let p = export(&d).unwrap();
        assert!(p.pixel(144, 144).unwrap()[1] < 60);
        assert!(p.pixel(152, 140).unwrap()[1] > 240);
    }

    #[test]
    fn a_backdrop_adds_room_and_rounds_corners() {
        let mut d = doc(100, 100);
        let blue = [0, 0, 255, 255];
        d.backdrop = Some(super::super::doc::Backdrop { colors: [blue; 2], padding: 20.0, corners: 16.0, shadow: false });
        let p = export(&d).unwrap();
        assert_eq!((p.width, p.pixel(70, 70), p.pixel(21, 21)), (140, Some([255; 4]), Some(blue)));
    }

    #[test]
    fn a_see_through_picture_mixes_with_what_is_below() {
        let mut d = doc(100, 100);
        let picture = Picture::new(10, 10, 1.0, [0, 0, 0, 255].repeat(100)).unwrap();
        d.add(mark(Kind::Overlay { rect: Rect::new(20.0, 20.0, 40.0, 40.0), picture, clear: 5 }));
        let v = export(&d).unwrap().pixel(40, 40).unwrap()[0];
        assert!((120..=136).contains(&v), "{v}");
    }

    #[test]
    fn a_crop_exports_only_its_part() {
        let mut d = doc(100, 100);
        d.add(mark(Kind::Line { from: [0.0, 50.0], to: [100.0, 50.0] }));
        d.crop(Rect::new(10.0, 45.0, 30.0, 10.0));
        let p = export(&d).unwrap();
        assert_eq!((p.width, p.height, p.pixel(5, 5)), (30, 10, Some([255, 0, 0, 255])));
    }

    #[test]
    fn a_marker_keeps_the_letters_dark() {
        let mut d = striped();
        let mut m = mark(Kind::Highlight { points: vec![[10.0, 30.0], [100.0, 30.0]] });
        m.color = [255, 220, 0, 255];
        d.add(m);
        let p = export(&d).unwrap();
        assert_eq!((p.pixel(50, 30), p.pixel(51, 30)), (Some([0, 0, 0, 255]), Some([255, 220, 0, 255])));
        assert_eq!(p.pixel(51, 5), Some([255; 4]));
    }

    /// Every drawing on one sheet, to look at: `MULTITOAD_SAMPLE=out.png cargo test sheet -- --ignored`.
    #[test]
    #[ignore]
    fn sheet() {
        let mut base = Canvas::new(1400, 900).unwrap();
        base.fill(Rect::new(0.0, 0.0, 1400.0, 900.0), [250, 250, 248, 255]);
        let text = attributed("The quick brown fox jumps over\nthe lazy dog. Card 4242 4242", 30.0, [40, 40, 44, 255], None);
        for y in [560.0, 700.0] {
            write(base.context(), &text, Rect::new(40.0, y, 600.0, 100.0));
        }
        let mut d = Doc::new(base.finish(2.0).unwrap());
        let mut put = |kind, stroke, color| {
            let id = d.next_id();
            assert!(d.add(Mark { id, kind, color, size: 4.0, stroke, seed: id }));
        };
        let red = [235, 64, 52, 255];
        for (i, head) in [Head::Filled, Head::Open, Head::Double, Head::Tapered].into_iter().enumerate() {
            let x = 40.0 + i as f64 * 170.0;
            put(Kind::Arrow { from: [x, 40.0], to: [x + 130.0, 110.0], bend: None, head }, Stroke::Plain, red);
            put(Kind::Arrow { from: [x, 140.0], to: [x + 130.0, 210.0], bend: Some([x + 100.0, 130.0]), head }, Stroke::Plain, red);
        }
        for (i, look) in [Stroke::Plain, Stroke::Dashed, Stroke::Hand].into_iter().enumerate() {
            let x = 40.0 + i as f64 * 220.0;
            put(Kind::Rectangle { rect: Rect::new(x, 250.0, 180.0, 90.0), fill: Fill::None }, look, [20, 110, 230, 255]);
            put(Kind::Oval { rect: Rect::new(x, 370.0, 180.0, 90.0), fill: Fill::Tint }, look, [20, 150, 90, 255]);
            put(Kind::Line { from: [x, 490.0], to: [x + 180.0, 510.0] }, look, red);
            put(Kind::Arrow { from: [x + 720.0, 60.0], to: [x + 860.0, 130.0], bend: None, head: Head::Filled }, look, red);
        }
        for (i, look) in [TextLook::Plain, TextLook::Outlined, TextLook::Boxed].into_iter().enumerate() {
            let id = d.next_id();
            let kind = Kind::Text { at: [720.0 + i as f64 * 220.0, 170.0], text: "Look here\nनमस्ते 👋".into(), look };
            d.add(Mark { id, kind, color: [250, 200, 40, 255], size: 18.0, stroke: Stroke::Plain, seed: id });
        }
        let mut put = |kind, color| {
            let id = d.next_id();
            assert!(d.add(Mark { id, kind, color, size: 4.0, stroke: Stroke::Plain, seed: id }));
        };
        for number in [1, 9, 42] {
            put(Kind::Counter { at: [740.0 + f64::from(number.min(12)) * 20.0, 330.0], number }, red);
        }
        put(Kind::Ruler { from: [720.0, 420.0], to: [1000.0, 420.0], pixels: false }, red);
        put(Kind::Ruler { from: [1040.0, 300.0], to: [1040.0, 340.0], pixels: false }, red);
        put(Kind::Highlight { points: vec![[40.0, 580.0], [300.0, 580.0]] }, [250, 220, 40, 255]);
        put(Kind::Free { points: (0..40).map(|i| [1120.0 + f64::from(i) * 6.0, 330.0 + (f64::from(i) / 4.0).sin() * 40.0]).collect() }, red);
        for (i, how) in [Hide::Blur, Hide::Pixels, Hide::Erase].into_iter().enumerate() {
            put(Kind::Hide { rect: Rect::new(40.0 + i as f64 * 170.0, 695.0, 140.0, 90.0), how, strength: 4, words: vec![] }, red);
        }
        put(Kind::Magnifier { from: [420.0, 615.0], at: [840.0, 650.0], radius: 130.0, zoom: 3.0 }, red);
        put(Kind::Spotlight { rect: Rect::new(20.0, 20.0, 1360.0, 800.0), dark: 5 }, red);
        d.backdrop = Some(super::super::doc::Backdrop {
            colors: [[90, 120, 240, 255], [230, 110, 190, 255]], padding: 40.0, corners: 12.0, shadow: true,
        });
        let start = std::time::Instant::now();
        let picture = export(&d).unwrap();
        eprintln!("export took {:?}", start.elapsed());
        std::fs::write(std::env::var("MULTITOAD_SAMPLE").unwrap(), picture.png().unwrap()).unwrap();
    }
}
