//! Taking pictures of screens and windows.

use std::sync::{mpsc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyClass;
use objc2::AnyThread;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowName,
    kCGWindowNumber, kCGWindowOwnerName, kCGWindowOwnerPID, CGDisplayBounds, CGEvent, CGGetActiveDisplayList, CGImage,
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent, SCStreamConfiguration,
    SCWindow,
};

use super::picture::cg_rect;
use super::{Picture, Rect};

/// How long the Mac may take before we give up; it answers in well under a second.
const PATIENCE: Duration = Duration::from_secs(8);

/// Shown when Screen Recording is off, and matched to offer the settings button.
pub const NOT_ALLOWED: &str = "Allow Multitoad to record the screen in System Settings.";

/// `kCGDesktopIconWindowLevel`
const DESKTOP_ICONS: isize = -2_147_483_603;

/// A picture of one whole screen. `frame` is in points, from the main screen's top left.
#[derive(Clone)]
pub struct Screen {
    pub id: u32,
    pub frame: Rect,
    pub picture: Picture,
}

/// A window on screen, in the same points as [`Screen::frame`].
#[derive(Clone, Debug, PartialEq)]
pub struct WindowInfo {
    pub id: u32,
    pub pid: i32,
    pub frame: Rect,
    pub app: String,
    pub title: String,
    pub layer: i32,
}

type WindowId = Box<dyn Fn() -> Option<u32> + Send>;
static HIDDEN: Mutex<Vec<WindowId>> = Mutex::new(Vec::new());

/// Keeps one of our own windows (the bar, the thumbnail) out of every picture.
pub fn hide_from_pictures(id: impl Fn() -> Option<u32> + Send + 'static) {
    HIDDEN.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(id));
}

/// Hands Apple's completion handler result back to the waiting thread.
struct Sent<T>(T);
// SAFETY: each value is moved once, from the callback's thread to the one waiting for it, and
// ScreenCaptureKit's objects are not tied to a thread.
unsafe impl<T> Send for Sent<T> {}

fn wait<T>(from: mpsc::Receiver<Sent<Result<T>>>) -> Result<T> {
    match from.recv_timeout(PATIENCE) {
        Ok(Sent(result)) => result,
        Err(_) => bail!("The Mac did not answer. Try again."),
    }
}

fn failure(error: *mut NSError) -> anyhow::Error {
    // SAFETY: the callback's error is null or valid while the callback runs.
    match unsafe { error.as_ref() } {
        // SCStreamErrorUserDeclined
        Some(e) if e.code() == -3801 => anyhow!(NOT_ALLOWED),
        Some(e) => anyhow!("{}", e.localizedDescription()),
        None => anyhow!("The screen could not be captured."),
    }
}

/// Checks what every capture needs. Never shows a prompt.
fn ready() -> Result<()> {
    if AnyClass::get(c"SCScreenshotManager").is_none() {
        bail!("Screenshots need macOS 14 or newer.");
    }
    if !CGPreflightScreenCaptureAccess() {
        bail!(NOT_ALLOWED);
    }
    Ok(())
}

/// Blocks, so call it off the main thread.
fn content() -> Result<Retained<SCShareableContent>> {
    ready()?;
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        // SAFETY: the content is null or valid while the callback runs; retaining keeps it.
        let content = unsafe { Retained::retain(content) }.ok_or_else(|| failure(error));
        let _ = tx.send(Sent(content));
    });
    // SAFETY: the block takes the documented arguments and owns all it uses.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            false, true, &done,
        );
    }
    wait(rx)
}

type Waiting = mpsc::Receiver<Sent<Result<CFRetained<CGImage>>>>;

/// Starts one capture of what `filter` shows; `part` is in points inside it.
fn start(filter: &SCContentFilter, part: Option<Rect>, pointer: bool) -> (Waiting, f32) {
    let (tx, rx) = mpsc::channel();
    // SAFETY: plain property calls on objects made here, and a block that owns all it uses.
    let scale = unsafe {
        let scale = filter.pointPixelScale().max(1.0);
        let whole = filter.contentRect().size;
        let size = part.map_or((whole.width, whole.height), |r| (r.w, r.h));
        let config = SCStreamConfiguration::new();
        config.setWidth(((size.0 * f64::from(scale)).round() as usize).max(1));
        config.setHeight(((size.1 * f64::from(scale)).round() as usize).max(1));
        if let Some(part) = part {
            config.setSourceRect(cg_rect(part));
        }
        config.setShowsCursor(pointer);
        // shortcut: colours outside sRGB are lost, keep Display P3 if photo work needs it.
        config.setColorSpaceName(kCGColorSpaceSRGB);
        config.setIgnoreShadowsSingleWindow(true);
        let done = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
            let image = std::ptr::NonNull::new(image)
                .map(|image| CFRetained::retain(image))
                .ok_or_else(|| failure(error));
            let _ = tx.send(Sent(image));
        });
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            &config,
            Some(&done),
        );
        scale
    };
    (rx, scale)
}

fn finish((waiting, scale): (Waiting, f32)) -> Result<Picture> {
    let image = wait(waiting)?;
    Picture::from_cg(&image, scale)
}

fn rect(r: CGRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

fn display_filter(content: &SCShareableContent, display: &SCDisplay) -> Retained<SCContentFilter> {
    // SAFETY: plain calls on live objects.
    unsafe {
        let hide: Vec<u32> = HIDDEN
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter_map(|id| id())
            .collect();
        let hidden: Vec<Retained<SCWindow>> = content
            .windows()
            .iter()
            .filter(|w| hide.contains(&w.windowID()))
            .collect();
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &NSArray::from_retained_slice(&hidden),
        )
    }
}

/// Every screen at the same moment, the main one first.
pub fn screens(pointer: bool) -> Result<Vec<Screen>> {
    let content = content()?;
    // All are started before any is waited for, so they show the same moment.
    // SAFETY: plain calls on live objects.
    let started: Vec<_> = unsafe {
        content
            .displays()
            .iter()
            .map(|d| {
                let filter = display_filter(&content, &d);
                (d.displayID(), rect(d.frame()), start(&filter, None, pointer))
            })
            .collect()
    };
    let mut screens = started
        .into_iter()
        .map(|(id, frame, shot)| {
            Ok(Screen {
                id,
                frame,
                picture: finish(shot)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if screens.is_empty() {
        bail!("No screen is on.");
    }
    screens.sort_by_key(|s| s.frame.x != 0.0 || s.frame.y != 0.0);
    Ok(screens)
}

/// The part of screen `id` inside `area` (points on that screen), as it looks now.
pub fn part(id: u32, area: Rect) -> Result<Picture> {
    let content = content()?;
    // SAFETY: plain calls on live objects.
    let display = unsafe { content.displays().iter().find(|d| d.displayID() == id) }
        .context("That screen is not connected any more.")?;
    finish(start(&display_filter(&content, &display), Some(area), false))
}

/// Takes the same part of a screen again and again, quickly.
pub fn watch(id: u32, area: Rect) -> Result<impl Fn() -> Result<Picture>> {
    let content = content()?;
    // SAFETY: plain calls on live objects.
    let display = unsafe { content.displays().iter().find(|d| d.displayID() == id) }
        .context("That screen is not connected any more.")?;
    let filter = display_filter(&content, &display);
    Ok(move || finish(start(&filter, Some(area), false)))
}

/// The desktop picture of screen `id` inside `area` (points on that screen), without icons.
pub fn wallpaper(id: u32, area: Rect) -> Result<Picture> {
    let content = content()?;
    // SAFETY: plain calls on live objects.
    let filter = unsafe {
        let display = content
            .displays()
            .iter()
            .find(|d| d.displayID() == id)
            .context("That screen is not connected any more.")?;
        // The wallpaper lies below the desktop icons, which are 20 levels up.
        let lowest: Vec<Retained<SCWindow>> = content
            .windows()
            .iter()
            .filter(|w| w.windowLayer() < DESKTOP_ICONS)
            .collect();
        if lowest.is_empty() {
            bail!("No wallpaper found.");
        }
        SCContentFilter::initWithDisplay_includingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::from_retained_slice(&lowest),
        )
    };
    finish(start(&filter, Some(area), false))
}

/// One window without its shadow, also when others cover it.
pub fn window(id: u32) -> Result<Picture> {
    let content = content()?;
    // SAFETY: plain calls on live objects.
    let filter = unsafe {
        let window = content
            .windows()
            .iter()
            .find(|w| w.windowID() == id)
            .context("That window is closed.")?;
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    finish(start(&filter, None, false))
}

/// Puts `area` (points) together from every screen it touches, at the sharpest one's scale.
pub fn join(screens: &[Screen], area: Rect) -> Result<Picture> {
    let touched: Vec<_> = screens
        .iter()
        .filter_map(|s| Some((s, s.frame.overlap(&area)?)))
        .collect();
    let scale = touched
        .iter()
        .map(|(s, _)| s.picture.scale)
        .fold(0.0, f32::max);
    if touched.is_empty() {
        bail!("The area is outside the screen.");
    }
    if let [(screen, _)] = touched[..] {
        let local = area.moved(-screen.frame.x, -screen.frame.y);
        return screen.picture.crop(local.scaled(f64::from(scale)));
    }
    let size = area.scaled(f64::from(scale)).snapped();
    let mut canvas = super::picture::Canvas::new(size.w as u32, size.h as u32)?;
    for (screen, part) in touched {
        let own = part
            .moved(-screen.frame.x, -screen.frame.y)
            .scaled(f64::from(screen.picture.scale));
        let to = part
            .moved(-area.x, -area.y)
            .scaled(f64::from(scale))
            .snapped();
        canvas.draw_picture(&screen.picture.crop(own)?, to)?;
    }
    canvas.finish(scale)
}

/// Windows from front to back, leaving out our bar, invisible ones and the desktop.
pub fn windows() -> Vec<WindowInfo> {
    let option =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(option, 0) else {
        return Vec::new();
    };
    // SAFETY: this function always returns an array of dictionaries with string keys.
    let list: &CFArray<CFDictionary<CFString, CFType>> = unsafe { list.cast_unchecked() };
    let own = std::process::id() as i32;
    let screens = displays();
    list.iter()
        .filter_map(|w| describe(&w))
        .filter(|w| (w.pid != own || w.layer == 0) && !is_cover(w, &screens))
        .collect()
}

/// A see-through layer over a whole screen, such as the one the Dock has. It would be picked
/// before every window under it. Full-screen apps are on layer 0.
fn is_cover(w: &WindowInfo, screens: &[(u32, Rect)]) -> bool {
    let holds = |s: &Rect| w.frame.x <= s.x && w.frame.y <= s.y && w.frame.right() >= s.right() && w.frame.bottom() >= s.bottom();
    w.layer > 0 && screens.iter().any(|(_, s)| holds(s))
}

fn describe(w: &CFDictionary<CFString, CFType>) -> Option<WindowInfo> {
    let number = |key: &CFString| w.get(key)?.downcast_ref::<CFNumber>()?.as_f64();
    let string = |key: &CFString| Some(w.get(key)?.downcast_ref::<CFString>()?.to_string());
    // SAFETY: the keys are constant strings CoreGraphics exports; the rectangle is written only
    // when the call says so.
    unsafe {
        let bounds = w.get(kCGWindowBounds)?;
        let mut frame = CGRect::default();
        if !CGRectMakeWithDictionaryRepresentation(bounds.downcast_ref(), &mut frame) {
            return None;
        }
        let layer = number(kCGWindowLayer)? as i32;
        // Menus and pop-ups sit up to layer 101; higher ones are the pointer and system shields.
        let seen = number(kCGWindowAlpha).unwrap_or(1.0) > 0.01
            && (0..=101).contains(&layer)
            && frame.size.width >= 20.0
            && frame.size.height >= 20.0;
        seen.then_some(WindowInfo {
            id: number(kCGWindowNumber)? as u32,
            pid: number(kCGWindowOwnerPID)? as i32,
            frame: rect(frame),
            app: string(kCGWindowOwnerName).unwrap_or_default(),
            title: string(kCGWindowName).unwrap_or_default(),
            layer,
        })
    }
}

/// The topmost window under `point`.
pub fn window_at(windows: &[WindowInfo], point: [f64; 2]) -> Option<&WindowInfo> {
    windows.iter().find(|w| w.frame.contains(point))
}

/// Every screen that is on: its id and its place in points.
pub fn displays() -> Vec<(u32, Rect)> {
    let mut ids = [0u32; 32];
    let mut count = 0;
    // SAFETY: the call writes at most 32 ids and how many it wrote.
    unsafe { CGGetActiveDisplayList(32, ids.as_mut_ptr(), &mut count) };
    ids[..count as usize]
        .iter()
        .map(|id| (*id, rect(CGDisplayBounds(*id))))
        .collect()
}

/// Where the pointer is, in the same points as the screens.
pub fn pointer() -> [f64; 2] {
    let at = CGEvent::location(CGEvent::new(None).as_deref());
    [at.x, at.y]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(id: u32, frame: Rect, scale: f32, color: [u8; 4]) -> Screen {
        let (w, h) = (
            (frame.w * f64::from(scale)) as u32,
            (frame.h * f64::from(scale)) as u32,
        );
        let picture = Picture::new(w, h, scale, color.repeat((w * h) as usize)).unwrap();
        Screen { id, frame, picture }
    }

    /// A sharp main screen with a plain one to its left, 10 points higher.
    fn desk() -> Vec<Screen> {
        vec![
            screen(1, Rect::new(0.0, 0.0, 50.0, 40.0), 2.0, [255, 0, 0, 255]),
            screen(2, Rect::new(-30.0, -10.0, 30.0, 20.0), 1.0, [0, 0, 255, 255]),
        ]
    }

    #[test]
    fn an_area_on_one_screen_keeps_that_screens_scale() {
        let p = join(&desk(), Rect::new(-20.0, 0.0, 10.0, 5.0)).unwrap();
        assert_eq!((p.width, p.height, p.scale), (10, 5, 1.0));
        assert_eq!(p.pixel(0, 0), Some([0, 0, 255, 255]));
    }

    #[test]
    fn an_area_over_two_screens_is_one_sharp_picture() {
        let p = join(&desk(), Rect::new(-10.0, 0.0, 20.0, 20.0)).unwrap();
        assert_eq!((p.width, p.height, p.scale), (40, 40, 2.0));
        assert_eq!(p.pixel(5, 5), Some([0, 0, 255, 255]));
        assert_eq!(p.pixel(30, 5), Some([255, 0, 0, 255]));
        // Below the left screen there is nothing.
        assert_eq!(p.pixel(5, 35), Some([0, 0, 0, 0]));
    }

    #[test]
    fn an_area_outside_every_screen_is_refused() {
        assert!(join(&desk(), Rect::new(500.0, 0.0, 5.0, 5.0)).is_err());
    }

    #[test]
    fn the_front_window_is_picked() {
        let w = |id, x| WindowInfo {
            id,
            pid: 1,
            frame: Rect::new(x, 0.0, 10.0, 10.0),
            app: String::new(),
            title: String::new(),
            layer: 0,
        };
        let all = [w(1, 5.0), w(2, 0.0)];
        assert_eq!(window_at(&all, [6.0, 1.0]).unwrap().id, 1);
        assert_eq!(window_at(&all, [1.0, 1.0]).unwrap().id, 2);
        assert!(window_at(&all, [40.0, 1.0]).is_none());
    }

    #[test]
    fn a_layer_over_the_whole_screen_is_not_a_window() {
        let screens = [(1, Rect::new(0.0, 0.0, 100.0, 80.0))];
        let w = |layer, h| WindowInfo {
            id: 1,
            pid: 1,
            frame: Rect::new(0.0, 0.0, 100.0, h),
            app: "Dock".into(),
            title: String::new(),
            layer,
        };
        assert!(is_cover(&w(20, 80.0), &screens));
        assert!(!is_cover(&w(0, 80.0), &screens));
        assert!(!is_cover(&w(24, 10.0), &screens));
    }

    /// Needs Screen Recording: `cargo test --lib takes_the_real_screen -- --ignored`
    #[test]
    #[ignore]
    fn takes_the_real_screen() {
        let screens = screens(false).unwrap();
        let first = &screens[0];
        assert_eq!(
            f64::from(first.picture.width),
            first.frame.w * f64::from(first.picture.scale)
        );
        let front = windows().into_iter().next().unwrap();
        window(front.id).unwrap();
    }
}
