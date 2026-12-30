//! A picture in memory, and the Mac's reading and writing of image files.

use std::ffi::c_void;
use std::sync::Arc;

use base64::Engine as _;
use anyhow::{anyhow, bail, Context, Result};
use objc2_core_foundation::{
    CFData, CFDictionary, CFMutableData, CFNumber, CFRetained, CFString, CFType, CGFloat, CGPoint,
    CGRect, CGSize,
};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapContextCreate, CGBitmapInfo, CGColorRenderingIntent, CGColorSpace,
    CGContext, CGDataProvider, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_image_io::{
    kCGImageDestinationLossyCompressionQuality, kCGImagePropertyDPIHeight,
    kCGImagePropertyDPIWidth, kCGImagePropertyGIFDictionary, kCGImagePropertyGIFLoopCount,
    kCGImagePropertyGIFUnclampedDelayTime, CGImageDestination, CGImageSource,
};

/// The most pixels a picture may have: a 4K-wide capture 100,000 pixels tall.
/// shortcut: held in memory at once, tile the canvas if anyone needs more.
pub const MAX_PIXELS: u64 = 400_000_000;

/// A rectangle in picture pixels, or in screen points while capturing.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// The rectangle with these two points as opposite corners.
    pub fn between(a: [f64; 2], b: [f64; 2]) -> Self {
        Self::new(
            a[0].min(b[0]),
            a[1].min(b[1]),
            (a[0] - b[0]).abs(),
            (a[1] - b[1]).abs(),
        )
    }

    pub fn from_cg(r: CGRect) -> Self {
        Self::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn contains(&self, p: [f64; 2]) -> bool {
        p[0] >= self.x && p[1] >= self.y && p[0] < self.right() && p[1] < self.bottom()
    }

    /// The part both cover; `None` when they only touch or are apart.
    pub fn overlap(&self, other: &Rect) -> Option<Rect> {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let w = self.right().min(other.right()) - x;
        let h = self.bottom().min(other.bottom()) - y;
        (w > 0.0 && h > 0.0).then(|| Rect::new(x, y, w, h))
    }

    pub fn union(&self, other: &Rect) -> Rect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub fn moved(&self, dx: f64, dy: f64) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    pub fn scaled(&self, by: f64) -> Rect {
        Rect::new(self.x * by, self.y * by, self.w * by, self.h * by)
    }

    /// Edges on whole numbers, never smaller than one.
    pub fn snapped(&self) -> Rect {
        let (x, y) = (self.x.round(), self.y.round());
        Rect::new(
            x,
            y,
            (self.right().round() - x).max(1.0),
            (self.bottom().round() - y).max(1.0),
        )
    }
}

/// sRGB pixels with straight alpha, rows from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Pixels per point of the screen it came from.
    pub scale: f32,
    pub rgba: Arc<[u8]>,
}

/// Kept in history files as a PNG.
impl serde::Serialize for Picture {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let png = self.png().map_err(serde::ser::Error::custom)?;
        (self.scale, base64::engine::general_purpose::STANDARD.encode(png)).serialize(to)
    }
}

impl<'de> serde::Deserialize<'de> for Picture {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let (scale, png) = <(f32, String)>::deserialize(from)?;
        let bytes = base64::engine::general_purpose::STANDARD.decode(png).map_err(serde::de::Error::custom)?;
        let mut picture = Picture::decode(&bytes).map_err(serde::de::Error::custom)?;
        picture.scale = scale;
        Ok(picture)
    }
}

impl Picture {
    pub fn new(width: u32, height: u32, scale: f32, rgba: Vec<u8>) -> Result<Self> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 {
            bail!("The picture is empty.");
        }
        if pixels > MAX_PIXELS {
            bail!("The picture is too large.");
        }
        if rgba.len() as u64 != pixels * 4 {
            bail!("The picture is damaged.");
        }
        Ok(Self {
            width,
            height,
            scale: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
            rgba: rgba.into(),
        })
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0.0, 0.0, f64::from(self.width), f64::from(self.height))
    }

    pub fn pixel(&self, x: i64, y: i64) -> Option<[u8; 4]> {
        if x < 0 || y < 0 || x >= i64::from(self.width) || y >= i64::from(self.height) {
            return None;
        }
        let at = (y as usize * self.width as usize + x as usize) * 4;
        self.rgba[at..at + 4].try_into().ok()
    }

    pub fn is_opaque(&self) -> bool {
        self.rgba.chunks_exact(4).all(|p| p[3] == 255)
    }

    /// The part inside `rect`, which is snapped to whole pixels and cut to the picture.
    pub fn crop(&self, rect: Rect) -> Result<Picture> {
        let r = rect
            .snapped()
            .overlap(&self.bounds())
            .context("The area is outside the picture.")?;
        let (x, y, w, h) = (r.x as usize, r.y as usize, r.w as usize, r.h as usize);
        let stride = self.width as usize * 4;
        let mut out = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            let from = row * stride + x * 4;
            out.extend_from_slice(&self.rgba[from..from + w * 4]);
        }
        Picture::new(w as u32, h as u32, self.scale, out)
    }

    /// Redrawn at another size.
    pub fn resized(&self, width: u32, height: u32, scale: f32) -> Result<Picture> {
        let mut canvas = Canvas::new(width, height)?;
        canvas.draw_picture(self, Rect::new(0.0, 0.0, width.into(), height.into()))?;
        canvas.finish(scale)
    }

    pub fn to_cg(&self) -> Result<CFRetained<CGImage>> {
        let data = CFData::from_bytes(&self.rgba);
        let space = srgb()?;
        let provider = CGDataProvider::with_cf_data(Some(&data)).context("No picture data")?;
        // SAFETY: a null decode array is allowed, and the provider holds exactly
        // `width * height * 4` bytes (checked in `new`).
        unsafe {
            CGImage::new(
                self.width as usize,
                self.height as usize,
                8,
                32,
                self.width as usize * 4,
                Some(&space),
                CGBitmapInfo(CGImageAlphaInfo::Last.0),
                Some(&provider),
                std::ptr::null(),
                true,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .context("The Mac could not read the picture")
    }

    pub fn from_cg(image: &CGImage, scale: f32) -> Result<Picture> {
        let (w, h) = (CGImage::width(Some(image)), CGImage::height(Some(image)));
        let mut canvas = Canvas::new(w.try_into()?, h.try_into()?)?;
        canvas.draw_image(image, Rect::new(0.0, 0.0, w as f64, h as f64));
        canvas.finish(scale)
    }

    fn encode(&self, kind: &str, quality: Option<f64>) -> Result<Vec<u8>> {
        let image = self.to_cg()?;
        let dpi = CFNumber::new_f64(72.0 * f64::from(self.scale));
        let quality = CFNumber::new_f64(quality.unwrap_or(1.0));
        // SAFETY: these are constant strings ImageIO always exports.
        let keys = unsafe {
            [
                kCGImagePropertyDPIWidth,
                kCGImagePropertyDPIHeight,
                kCGImageDestinationLossyCompressionQuality,
            ]
        };
        let properties: CFRetained<CFDictionary<CFString, CFType>> =
            CFDictionary::from_slices(&keys, &[&dpi, &dpi, &quality]);
        write_images(kind, &[(&image, &properties)], None)
    }

    pub fn png(&self) -> Result<Vec<u8>> {
        self.encode("public.png", None)
    }

    /// JPEG has no transparency, so see-through parts are put on white.
    pub fn jpeg(&self) -> Result<Vec<u8>> {
        if self.is_opaque() {
            return self.encode("public.jpeg", Some(0.9));
        }
        let mut canvas = Canvas::new(self.width, self.height)?;
        canvas.fill(self.bounds(), [255, 255, 255, 255]);
        canvas.draw_picture(self, self.bounds())?;
        canvas.finish(self.scale)?.encode("public.jpeg", Some(0.9))
    }

    /// Reads any image file the Mac can open, with the size it asks to be shown at.
    pub fn decode(bytes: &[u8]) -> Result<Picture> {
        let data = CFData::from_bytes(bytes);
        // SAFETY: plain calls with a live data object and no options.
        unsafe {
            let source =
                CGImageSource::with_data(&data, None).context("This is not a picture.")?;
            let image = source.image_at_index(0, None).context("This is not a picture.")?;
            let dpi = source
                .properties_at_index(0, None)
                .and_then(|p| number(&p, kCGImagePropertyDPIWidth))
                .unwrap_or(72.0);
            let (w, h) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
            if w as u64 * h as u64 > MAX_PIXELS {
                bail!("The picture is too large.");
            }
            // Print files say 300 and more; only screen shots are 144 or 216.
            let scale = if (140.0..=220.0).contains(&dpi) { dpi / 72.0 } else { 1.0 };
            Picture::from_cg(&image, scale as f32)
        }
    }
}

/// A GIF that shows each picture for `seconds`, for ever.
pub fn gif(pictures: &[Picture], seconds: f64) -> Result<Vec<u8>> {
    let images = pictures.iter().map(Picture::to_cg).collect::<Result<Vec<_>>>()?;
    let delay = CFNumber::new_f64(seconds);
    let forever = CFNumber::new_i32(0);
    // SAFETY: constant strings ImageIO always exports.
    let (group, delay_key, loop_key) = unsafe {
        (
            kCGImagePropertyGIFDictionary,
            kCGImagePropertyGIFUnclampedDelayTime,
            kCGImagePropertyGIFLoopCount,
        )
    };
    let wrap = |key: &CFString, value: &CFNumber| -> CFRetained<CFDictionary<CFString, CFType>> {
        let inner: CFRetained<CFDictionary<CFString, CFType>> =
            CFDictionary::from_slices(&[key], &[value.as_ref()]);
        CFDictionary::from_slices(&[group], &[inner.as_ref()])
    };
    let (frame, file) = (wrap(delay_key, &delay), wrap(loop_key, &forever));
    let frames: Vec<_> = images.iter().map(|image| (&**image, &*frame)).collect();
    write_images("com.compuserve.gif", &frames, Some(&file))
}

type Properties = CFDictionary<CFString, CFType>;

fn write_images(
    kind: &str,
    images: &[(&CGImage, &Properties)],
    file: Option<&Properties>,
) -> Result<Vec<u8>> {
    let out = CFMutableData::new(None, 0).context("Out of memory")?;
    // SAFETY: `out` outlives the destination, and every dictionary has the key and value types
    // ImageIO documents.
    unsafe {
        let to = CGImageDestination::with_data(&out, &CFString::from_str(kind), images.len(), None)
            .context("The Mac can't write this kind of picture")?;
        if let Some(file) = file {
            to.set_properties(Some(file.as_opaque()));
        }
        for (image, properties) in images {
            to.add_image(image, Some(properties.as_opaque()));
        }
        if !to.finalize() {
            bail!("The picture could not be written.");
        }
    }
    Ok(out.to_vec())
}

fn number(dictionary: &CFDictionary, key: &CFString) -> Option<f64> {
    // SAFETY: the pointer comes from the dictionary, which outlives this function, and its type
    // is checked before use.
    unsafe {
        let value = dictionary.value((key as *const CFString).cast());
        value
            .cast::<CFType>()
            .as_ref()?
            .downcast_ref::<CFNumber>()?
            .as_f64()
    }
}

pub fn srgb() -> Result<CFRetained<CGColorSpace>> {
    // SAFETY: a constant string CoreGraphics always exports.
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))
        .ok_or_else(|| anyhow!("No sRGB colours"))
}

/// Something to draw on, with the origin at the top left.
pub struct Canvas {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    context: CFRetained<CGContext>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let count = u64::from(width) * u64::from(height);
        if count == 0 || count > MAX_PIXELS {
            bail!("The picture is empty or too large.");
        }
        let space = srgb()?;
        let mut pixels = vec![0u8; count as usize * 4];
        // SAFETY: `pixels` holds height rows of width * 4 bytes, is never resized, and lives as
        // long as the context (both are fields of `Canvas`).
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                width as usize,
                height as usize,
                8,
                width as usize * 4,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
            )
        }
        .context("Out of memory")?;
        CGContext::translate_ctm(Some(&context), 0.0, f64::from(height));
        CGContext::scale_ctm(Some(&context), 1.0, -1.0);
        Ok(Self {
            pixels,
            width,
            height,
            context,
        })
    }

    pub fn context(&self) -> &CGContext {
        &self.context
    }

    pub fn draw_image(&mut self, image: &CGImage, to: Rect) {
        let c = Some(&*self.context);
        CGContext::save_g_state(c);
        // Images draw from the bottom left, so turn this one the right way up in its place.
        CGContext::translate_ctm(c, to.x, to.bottom());
        CGContext::scale_ctm(c, 1.0, -1.0);
        CGContext::draw_image(c, cg_rect(Rect::new(0.0, 0.0, to.w, to.h)), Some(image));
        CGContext::restore_g_state(c);
    }

    pub fn draw_picture(&mut self, picture: &Picture, to: Rect) -> Result<()> {
        self.draw_image(&*picture.to_cg()?, to);
        Ok(())
    }

    pub fn fill(&mut self, rect: Rect, color: [u8; 4]) {
        let c = Some(&*self.context);
        let [r, g, b, a] = color.map(|v| CGFloat::from(v) / 255.0);
        CGContext::set_rgb_fill_color(c, r, g, b, a);
        CGContext::fill_rect(c, cg_rect(rect));
    }

    pub fn finish(mut self, scale: f32) -> Result<Picture> {
        CGContext::flush(Some(&self.context));
        for p in self.pixels.chunks_exact_mut(4) {
            let a = u32::from(p[3]);
            if a != 0 && a != 255 {
                for v in &mut p[..3] {
                    *v = ((u32::from(*v) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        let pixels = std::mem::take(&mut self.pixels);
        Picture::new(self.width, self.height, scale, pixels)
    }
}

pub fn cg_rect(r: Rect) -> CGRect {
    CGRect::new(CGPoint::new(r.x, r.y), CGSize::new(r.w, r.h))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red, green / blue, half see-through white.
    fn sample() -> Picture {
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 128,
        ];
        Picture::new(2, 2, 2.0, rgba).unwrap()
    }

    #[test]
    fn png_keeps_every_pixel_and_the_size() {
        let picture = sample();
        assert_eq!(Picture::decode(&picture.png().unwrap()).unwrap(), picture);
    }

    #[test]
    fn jpeg_puts_transparency_on_white() {
        let clear = Picture::new(8, 8, 1.0, vec![0; 256]).unwrap();
        let back = Picture::decode(&clear.jpeg().unwrap()).unwrap();
        assert!(back.rgba.iter().all(|v| *v >= 250));
    }

    #[test]
    fn crop_is_cut_to_the_picture_and_never_empty() {
        let p = sample();
        let c = p.crop(Rect::new(1.0, -5.0, 90.0, 6.0)).unwrap();
        assert_eq!((c.width, c.height, &c.rgba[..]), (1, 1, &[0, 255, 0, 255][..]));
        assert_eq!(p.crop(Rect::new(1.0, 1.0, 0.0, 0.0)).unwrap().width, 1);
        assert!(p.crop(Rect::new(5.0, 5.0, 3.0, 3.0)).is_err());
    }

    #[test]
    fn refuses_empty_huge_and_damaged_pictures() {
        assert!(Picture::new(0, 4, 1.0, vec![]).is_err());
        assert!(Picture::new(2, 2, 1.0, vec![0; 15]).is_err());
        assert!(Canvas::new(1_000_000, 1_000_000).is_err());
        assert!(Picture::decode(b"not a picture").is_err());
    }

    #[test]
    fn a_resized_picture_stays_the_right_way_up() {
        let p = sample().resized(4, 4, 1.0).unwrap();
        assert_eq!(p.pixel(0, 0).unwrap()[0], 255);
        assert!(p.pixel(0, 3).unwrap()[2] > 200);
    }

    #[test]
    fn gif_has_both_pictures() {
        let bytes = gif(&[sample(), sample()], 0.5).unwrap();
        assert_eq!(&bytes[..3], b"GIF");
        let source =
            unsafe { CGImageSource::with_data(&CFData::from_bytes(&bytes), None) }.unwrap();
        assert_eq!(unsafe { source.count() }, 2);
    }
}
