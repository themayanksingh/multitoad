//! Multitoad's colours and icons, shared by the window, the bar and the panel.

use rune::{Color, Icon};
use rune_kit::{Kit, PaletteSeed, SwitchLook};
use std::sync::OnceLock;

use crate::settings::Theme;

pub fn kit(dark: bool) -> &'static Kit {
    static KITS: OnceLock<[Kit; 2]> = OnceLock::new();
    let seed = |bg, fg, accent| {
        let mut kit = Kit::from_palette(PaletteSeed {
            bg: Color::srgb(bg),
            fg: Color::srgb(fg),
            accent: Color::srgb(accent),
        });
        if fg < bg {
            // The palette's knob is as dark as the text, and its off track almost as light as the page.
            kit.c.knob = Color::WHITE;
            kit.c.knob_on = Color::WHITE;
            kit.metrics.switch_look = Some(SwitchLook {
                sheen: false,
                track_border: 1.0,
                track_border_off: Color::srgb(0x8c8c8c),
                track_border_on: Color::srgb(0x4b9a2b),
                ..SwitchLook::kit(&kit)
            });
            kit.c.layer_04 = Color::srgb(0xb4b4b4);
        }
        kit
    };
    &KITS.get_or_init(|| {
        [
            seed(0xfbfbfb, 0x0f0f0f, 0x6cc644),
            seed(0x2c2b29, 0xfbfbfb, 0x7ed957),
        ]
    })[usize::from(dark)]
}

pub fn is_dark(theme: Theme, system_dark: bool) -> bool {
    match theme {
        Theme::System => system_dark,
        Theme::Light => false,
        Theme::Dark => true,
    }
}

pub fn error(dark: bool) -> Color {
    Color::srgb(if dark { 0xf87171 } else { 0xdc2626 })
}

pub fn warning(dark: bool) -> Color {
    Color::srgb(if dark { 0xfbbf24 } else { 0xd97706 })
}

/// An outline icon drawn on a 24-point grid.
macro_rules! line_icon {
    ($name:ident, $body:literal) => {
        pub static $name: Icon = Icon {
            name: stringify!($name),
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

line_icon!(CLOSE, r#"<path d="M18 6 6 18M6 6l12 12"/>"#);

pub static NOTICE: Icon = Icon {
    name: "NOTICE",
    view: 16.0,
    body: r#"<path fill="currentColor" fill-rule="evenodd" d="M8 0a8 8 0 1 0 0 16A8 8 0 0 0 8 0ZM7 4a1 1 0 0 1 2 0v4.6a1 1 0 0 1-2 0V4Zm1 6.7a1.1 1.1 0 1 0 0 2.2 1.1 1.1 0 0 0 0-2.2Z"/>"#,
};

line_icon!(GENERAL, r#"<path d="M4 6h10M18 6h2M4 12h2M10 12h10M4 18h7M15 18h5"/><circle cx="16" cy="6" r="2"/><circle cx="8" cy="12" r="2"/><circle cx="13" cy="18" r="2"/>"#);
line_icon!(FIX, r#"<path d="M4 7V5h12v2M10 5v13M7 18h6"/><path d="m15 17 2.5 2.5L22 15"/>"#);
line_icon!(HISTORY, r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5M12 7v5l3.5 2"/>"#);
line_icon!(ADVANCED, r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M4.9 4.9 7 7M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1 7 17M17 7l2.1-2.1"/>"#);
line_icon!(ABOUT, r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8v.01"/>"#);
line_icon!(COPY, r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15V6a2 2 0 0 1 2-2h8"/>"#);
line_icon!(STAR, r#"<path d="m12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.9-5.2-2.8-5.2 2.8 1-5.9-4.3-4.1 5.9-.8z"/>"#);
line_icon!(TRASH, r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"/>"#);
line_icon!(RETRY, r#"<path d="M20 12a8 8 0 1 1-2.6-5.9L20 8.5"/><path d="M20 3.5v5h-5"/>"#);
line_icon!(PLAY, r#"<path d="M7 4.5v15l12-7.5z"/>"#);
line_icon!(STOP, r#"<rect x="6" y="6" width="12" height="12" rx="1.5"/>"#);
line_icon!(PLUS, r#"<path d="M12 5v14M5 12h14"/>"#);
line_icon!(UNDO, r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10a6 6 0 0 1 0 12h-3"/>"#);
line_icon!(REDO, r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H10a6 6 0 0 0 0 12h3"/>"#);
line_icon!(CHEVRON, r#"<path d="m9 6 6 6-6 6"/>"#);
line_icon!(OPENED, r#"<path d="m6 9 6 6 6-6"/>"#);
line_icon!(TALK, r#"<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>"#);
line_icon!(CHECK, r#"<path d="m5 12.5 4.5 4.5L19 7.5"/>"#);

line_icon!(STARRED, r#"<path fill="currentColor" d="m12 3.5 2.6 5.4 5.9.8-4.3 4.1 1 5.9-5.2-2.8-5.2 2.8 1-5.9-4.3-4.1 5.9-.8z"/>"#);
line_icon!(SAVE, r#"<path d="M12 4v11M7.5 10.5 12 15l4.5-4.5M5 19h14"/>"#);
line_icon!(PIN, r#"<path d="M9 4h6l-1 6 3 3v2H7v-2l3-3zM12 15v6"/>"#);

line_icon!(MORE, r#"<path stroke-width="3" d="M5 12h.01M12 12h.01M19 12h.01"/>"#);
line_icon!(HAND_OFF, r#"<path d="M4 9V6a2 2 0 0 1 2-2h8l4 4v2M4 14v4a2 2 0 0 0 2 2h4M13 20l8-8M15 12h6v6"/>"#);
line_icon!(SELECT, r#"<path d="m5 3 6 16 2.3-6.7L20 10z"/>"#);
line_icon!(ARROW, r#"<path d="M5 19 19 5M9 5h10v10"/>"#);
line_icon!(TEXT, r#"<path d="M5 7V5h14v2M12 5v14M9 19h6"/>"#);
line_icon!(RECTANGLE, r#"<rect x="4" y="6" width="16" height="12" rx="1.5"/>"#);
line_icon!(OVAL, r#"<ellipse cx="12" cy="12" rx="9" ry="6.5"/>"#);
line_icon!(LINE, r#"<path d="M5 19 19 5"/>"#);
line_icon!(FREE, r#"<path d="M3 16c3-9 6-11 7-9s-3 8-1 9 4-6 6-6-1 5 1 5 3-2 5-3"/>"#);
line_icon!(MARKER, r#"<path d="m9 14 7.5-9.5 4 3L13 17zM9 14l-1.5 4 5.5-1M4 21h9"/>"#);
line_icon!(BLUR, r#"<path d="M12 3s6.5 6.6 6.5 11.2A6.5 6.5 0 0 1 12 21a6.5 6.5 0 0 1-6.5-6.8C5.5 9.6 12 3 12 3z"/><path d="M9 14.5a3 3 0 0 0 3 3"/>"#);
line_icon!(SPOTLIGHT, r#"<circle cx="12" cy="12" r="4"/><path d="M4 8V4h4M16 4h4v4M20 16v4h-4M8 20H4v-4"/>"#);
line_icon!(COUNTER, r#"<circle cx="12" cy="12" r="9"/><path d="M10.5 9 12.5 8v8"/>"#);
line_icon!(MAGNIFIER, r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="m15.5 15.5 5 5"/>"#);
line_icon!(RULER, r#"<rect x="2.5" y="8" width="19" height="8" rx="1.5"/><path d="M7 8v3M12 8v4M17 8v3"/>"#);
line_icon!(BACKDROP, r#"<rect x="3" y="3" width="18" height="18" rx="3"/><rect x="7.5" y="7.5" width="9" height="9" rx="1"/>"#);
line_icon!(HEAD_FILLED, r#"<path d="M3 12h9"/><path fill="currentColor" d="m12 7 9 5-9 5z"/>"#);
line_icon!(HEAD_OPEN, r#"<path d="M3 12h18M14 6l7 6-7 6"/>"#);
line_icon!(HEAD_DOUBLE, r#"<path d="M9 12h6"/><path fill="currentColor" d="m15 8 6 4-6 4zM9 8l-6 4 6 4z"/>"#);
line_icon!(HEAD_TAPERED, r#"<path fill="currentColor" stroke-width="1" d="M3 12l11-2v-4l7 6-7 6v-4z"/>"#);
line_icon!(FILL_SOLID, r#"<rect fill="currentColor" x="4" y="6" width="16" height="12" rx="1.5"/>"#);
line_icon!(FILL_TINT, r#"<rect fill="currentColor" fill-opacity="0.35" x="4" y="6" width="16" height="12" rx="1.5"/>"#);
line_icon!(STROKE_PLAIN, r#"<path d="M4 12h16"/>"#);
line_icon!(STROKE_DASHED, r#"<path d="M3 12h3M10.5 12h3M18 12h3"/>"#);
line_icon!(STROKE_HAND, r#"<path d="M3 13c2-3 4-3 5-1s3 2 5 0 4-2 8-1"/>"#);
line_icon!(TEXT_OUTLINED, r#"<path d="M4 9V4h16v5h-3.5V7.5h-2.7v9H16V20H8v-3.500h2.200v-9H7.500V9z"/>"#);
line_icon!(TEXT_BOXED, r#"<rect x="3" y="4" width="18" height="16" rx="3"/><path d="M8 9h8M12 9v7"/>"#);
line_icon!(HIDE_PIXELS, r#"<path fill="currentColor" stroke="none" d="M4 4h5.300v5.300H4zM14.700 4H20v5.300h-5.300zM9.300 9.300h5.400v5.400H9.300zM4 14.700h5.300V20H4zM14.700 14.700H20V20h-5.300z"/>"#);
line_icon!(HIDE_ERASE, r#"<path d="m4 15 9-10 7 6-8 9H8zM9 9.500l7 6"/>"#);
line_icon!(HIDE_TEXT, r#"<path d="M4 7h7M4 12h16M4 17h10"/><path stroke-dasharray="1 3" d="M14 7h6"/>"#);
line_icon!(SHOT, r#"<path d="M4 8V6a2 2 0 0 1 2-2h2M16 4h2a2 2 0 0 1 2 2v2M20 16v2a2 2 0 0 1-2 2h-2M8 20H6a2 2 0 0 1-2-2v-2"/><circle cx="12" cy="12" r="3.500"/>"#);
