//! A picture that floats above every window.


use std::sync::Arc;

use rune::{
    el, icon, Color, Cursor, Cx, DisplayTarget, Drag, El, Key, KeyPolicy, OverlayHandle,
    OverlayInput, OverlayLevel, OverlayOptions, OverlayPlacement, OverlaySpec, Phase, Pixels, PopupItem, PopupMenu,
};

use super::{Rect, Shot};
use crate::host::AppHandle;
use crate::ui::theme;

const SMALLEST: f64 = 40.0;
const LARGEST: f64 = 6000.0;

pub struct Pin {
    app: AppHandle,
    me: Arc<std::sync::OnceLock<OverlayHandle<Pin>>>,
    shot: Shot,
    pixels: Pixels,
    /// Points, from the main screen's top left.
    at: Rect,
    grabbed: Option<([f64; 2], Rect)>,
    clear: f32,
    over: bool,
    focused: bool,
}

impl Pin {
    fn place(&self) {
        if let Some(me) = self.me.get() {
            me.set_placement(Some(placement(self.at)));
        }
    }

    fn edit(&self) {
        super::open_editor(&self.app, self.shot.clone());
        self.close();
    }

    fn close(&self) {
        if let Some(me) = self.me.get() {
            me.close();
        }
    }
}

fn placement(r: Rect) -> OverlayPlacement {
    OverlayPlacement::Rect {
        x: r.x as f32,
        y: r.y as f32,
        width: r.w as f32,
        height: r.h as f32,
    }
}

/// `at` made `by` times as large round the point `about`, within sensible sizes.
fn resized(at: Rect, by: f64, about: [f64; 2]) -> Rect {
    let least = (SMALLEST / at.w.min(at.h)).min(1.0);
    let most = (LARGEST / at.w.max(at.h)).max(1.0);
    let by = by.clamp(least, most);
    Rect::new(
        about[0] - (about[0] - at.x) * by,
        about[1] - (about[1] - at.y) * by,
        at.w * by,
        at.h * by,
    )
}

/// Round the pointer, but all of it on `screen`; made smaller when it is larger than that.
fn first_place(w: f64, h: f64, pointer: [f64; 2], screen: Rect) -> Rect {
    let by = (screen.w / w).min(screen.h / h).min(1.0);
    let (w, h) = (w * by, h * by);
    let inside = |middle: f64, size: f64, from: f64, room: f64| (middle - size / 2.0).min(from + room - size).max(from);
    Rect::new(inside(pointer[0], w, screen.x, screen.w), inside(pointer[1], h, screen.y, screen.h), w, h)
}

/// Pins `shot` on the screen with the pointer.
pub fn open(app: &AppHandle, window: &crate::ui::Handle, shot: Shot) {
    let p = &shot.picture;
    let (w, h) = (f64::from(p.width) / f64::from(p.scale), f64::from(p.height) / f64::from(p.scale));
    let pointer = super::capture::pointer();
    let displays = super::capture::displays();
    let screen = displays.iter().find(|(_, r)| r.contains(pointer)).or(displays.first());
    let at = first_place(w, h, pointer, screen.map_or(Rect::new(0.0, 0.0, w, h), |(_, r)| *r));
    let pixels = Pixels::from_shared(p.width, p.height, p.rgba.clone());
    let me = Arc::new(std::sync::OnceLock::new());
    let state = Pin {
        app: app.clone(),
        me: me.clone(),
        shot,
        pixels,
        at,
        grabbed: None,
        clear: 1.0,
        over: false,
        focused: false,
    };
    let handle = window.overlay(move || {
        let spec = OverlaySpec::new("pin", (at.w as f32, at.h as f32), view)
            .interactive(true)
            .options(OverlayOptions {
                placement: Some(placement(at)),
                display: DisplayTarget::Primary,
                level: OverlayLevel::Status,
                keys: KeyPolicy::OnDemand,
                input: OverlayInput::All,
                ..OverlayOptions::default()
            });
        (spec, state)
    });
    let _ = me.set(handle.clone());
    handle.show();
}

fn view(s: &Pin, _: &mut Cx<Pin>) -> El {
    let line = Color { r: 0.5, g: 0.5, b: 0.5, a: 0.5 };
    let mut root = el()
        .key("pin")
        .label("Pinned screenshot")
        .w_full()
        .h_full()
        .focusable(true)
        .border(1.0, line)
        .cursor(Cursor::Grab)
        .child(el().w_full().h_full().pixels(&s.pixels).opacity(s.clear).absolute(0.0, 0.0))
        .on_hover_change(|s: &mut Pin, over, _| s.over = over)
        .on_focus_within_change(|s: &mut Pin, inside, _| s.focused = inside)
        .on_secondary_press(|_: &mut Pin, press, tx| {
            let menu = PopupMenu::new()
                .item(PopupItem::new("edit", "Edit"))
                .item(PopupItem::new("copy", "Copy").shortcut_hint("⌘C"))
                .item(PopupItem::new("save", "Save").shortcut_hint("⌘S"))
                .separator()
                .item(PopupItem::new("close", "Close").shortcut_hint("⌘W"));
            tx.popup_menu(menu, press, |s: &mut Pin, picked, _| match picked {
                Some("edit") => s.edit(),
                Some("copy") => super::copy(&s.app, &s.shot),
                Some("save") => super::save(&s.app, &s.shot),
                Some("close") => s.close(),
                _ => {}
            });
        })
        .on_drag(|s: &mut Pin, drag: &mut Drag, _| {
            let pointer = super::capture::pointer();
            match drag.phase {
                Phase::Down if drag.clicks == 2 => {
                    s.edit();
                }
                Phase::Down => s.grabbed = Some((pointer, s.at)),
                _ => {
                    if let Some((from, was)) = s.grabbed {
                        s.at = was.moved(pointer[0] - from[0], pointer[1] - from[1]);
                        s.place();
                    }
                    if drag.phase == Phase::Up {
                        s.grabbed = None;
                    }
                }
            }
        })
        .on_wheel(|s: &mut Pin, wheel, _| {
            let by = f64::from(wheel.dy) / 300.0;
            if wheel.mods.alt {
                s.clear = (s.clear + by as f32).clamp(0.15, 1.0);
            } else {
                s.at = resized(s.at, (1.0 + by).max(0.5), super::capture::pointer());
                s.place();
            }
            true
        })
        .on_key(|s: &mut Pin, event, _| {
            let far = if event.mods.shift { 10.0 } else { 1.0 };
            match &event.key {
                Key::Escape | Key::Delete | Key::Backspace | Key::Command('w') => s.close(),
                Key::Command('c') => super::copy(&s.app, &s.shot),
                Key::Command('s') => super::save(&s.app, &s.shot),
                Key::Text(t) => match t.parse::<u8>() {
                    Ok(0) => s.clear = 1.0,
                    Ok(n) => s.clear = (f32::from(n) / 10.0).max(0.15),
                    Err(_) => return false,
                },
                Key::Left => s.at = s.at.moved(-far, 0.0),
                Key::Right => s.at = s.at.moved(far, 0.0),
                Key::Up => s.at = s.at.moved(0.0, -far),
                Key::Down => s.at = s.at.moved(0.0, far),
                _ => return false,
            }
            s.place();
            true
        });
    if s.over || s.focused || super::voice_over() {
        // A pin can be hardly larger than the button.
        let side = 28.0f64.min(s.at.w - 8.0).min(s.at.h - 8.0).max(12.0) as f32;
        root = root.child(
            el().key("close-pin")
                .role("button")
                .label("Close pinned screenshot")
                .absolute(4.0, 4.0)
                .size(side, side)
                .center()
                .radius(side / 2.0)
                .fill(Color { a: 0.7, ..Color::BLACK })
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut Pin| s.close())
                .child(icon(&theme::CLOSE, 12.0).color(Color::WHITE)),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_pin_is_all_on_the_screen() {
        let screen = Rect::new(-1000.0, 100.0, 1000.0, 800.0);
        assert_eq!(first_place(200.0, 100.0, [-500.0, 500.0], screen), Rect::new(-600.0, 450.0, 200.0, 100.0));
        assert_eq!(first_place(600.0, 700.0, [-10.0, 110.0], screen), Rect::new(-600.0, 100.0, 600.0, 700.0));
        assert_eq!(first_place(4000.0, 400.0, [-10.0, 890.0], screen), Rect::new(-1000.0, 800.0, 1000.0, 100.0));
    }

    #[test]
    fn scrolling_keeps_the_point_under_the_pointer_and_the_shape() {
        let r = resized(Rect::new(100.0, 100.0, 200.0, 100.0), 2.0, [150.0, 125.0]);
        assert_eq!(r, Rect::new(50.0, 75.0, 400.0, 200.0));
        let tiny = resized(Rect::new(0.0, 0.0, 200.0, 100.0), 0.001, [0.0, 0.0]);
        assert_eq!((tiny.w, tiny.h), (80.0, 40.0));
        // A picture already below the smallest size may stay as it is, but not shrink.
        let small = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert_eq!(resized(small, 0.5, [0.0, 0.0]), small);
    }
}
