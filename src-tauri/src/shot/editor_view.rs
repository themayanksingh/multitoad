//! How the editor looks, and where presses on it go.

use rune::{
    canvas, col, el, icon, row, text, text_input, Color, Cursor, Cx, Drag, DragItem, El, Family,
    Icon, ImageFilter, LineCap, Phase, PointerButton, PopupItem, PopupMenu, Shape, TextStyle, Tx,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Slider, Switch, TextInput};

use super::desk::{Camera, Command, Tool, TOOLS};
use super::doc::{corners, Backdrop, Doc, Fill, Head, Hide, Kind, Point, Rgba, Stroke, TextLook};
use super::editor::{Editor, Panel, BOTTOM, TOP};
use super::settings::{Style, COLORS};
use super::{draw, measure, Rect};
use crate::ui::theme;

const BLUE: Color = Color { r: 0.03, g: 0.22, b: 0.95, a: 1.0 };
const PINK: Color = Color { r: 0.95, g: 0.05, b: 0.35, a: 1.0 };
const DIM: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.35 };

const fn backdrop(from: u32, to: u32) -> Backdrop {
    const fn rgba(v: u32) -> Rgba {
        [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
    }
    Backdrop { colors: [rgba(from), rgba(to)], padding: 48.0, corners: 10.0, shadow: true }
}

pub const BACKDROPS: [Backdrop; 8] = [
    backdrop(0x5b7cfa, 0xe66fbf),
    backdrop(0xff9a5a, 0xf0457a),
    backdrop(0x35c9a5, 0x2b7de0),
    backdrop(0xfbd786, 0xf7797d),
    backdrop(0xb8c6db, 0xf5f7fa),
    backdrop(0x3a3d4d, 0x14151c),
    backdrop(0xffffff, 0xffffff),
    backdrop(0x111114, 0x111114),
];

const BACKDROP_NAMES: [&str; 8] = [
    "Blue and pink", "Orange and pink", "Green and blue", "Yellow and red", "Light grey", "Dark grey", "White", "Black",
];

/// The names of `COLORS`.
const COLOR_NAMES: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Black", "White"];

/// Points without a needless ".0".
pub fn short(v: f64) -> String {
    format!("{}", (v * 10.0).round() / 10.0)
}

fn color([r, g, b, _]: Rgba) -> Color {
    Color::srgb(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

fn floats(r: Rect) -> [f32; 4] {
    [r.x as f32, r.y as f32, r.w as f32, r.h as f32]
}

fn spot(p: Point) -> [f32; 2] {
    p.map(|v| v as f32)
}

fn place(e: El, r: Rect) -> El {
    e.size(r.w as f32, r.h as f32).absolute(r.x as f32, r.y as f32)
}

pub fn view(s: &Editor, cx: &mut Cx<Editor>) -> El {
    cx.keyboard_focus_only();
    let theme = crate::settings::get_settings(&s.app).theme;
    let dark = theme::is_dark(theme, cx.system_dark());
    let k = theme::kit(dark);
    let (w, h) = cx.window_size();
    let room = [f64::from(w), f64::from(h - TOP - BOTTOM).max(1.0)];
    let mut root = col()
        .key("editor")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .child(toolbar(s, k))
        .child(desk(s, k, room))
        .child(status(s, k, dark));
    let bar = match s.panel {
        Some(Panel::Backdrop) => Some(backdrops(s, k)),
        Some(Panel::Size) => Some(sizes(s, k)),
        Some(Panel::Color) => Some(own_color(s, k)),
        None => looks(s, k),
    };
    if let Some(bar) = bar {
        root = root.child(
            row()
                .absolute(0.0, TOP + 10.0)
                .w(w)
                .px(8.0)
                .justify_center()
                .child(bar.key("looks").max_w(w - 16.0)),
        );
    }
    root
}

fn button(k: &Kit, shape: &'static Icon, help: &str, on: bool, press: impl Fn(&mut Editor, &mut Tx) + 'static) -> El {
    el().key(help.to_string())
        .role("button")
        .label(help)
        .help(help)
        .size(30.0, 30.0)
        .center()
        .radius(7.0)
        .fill(if on { k.c.layer_02 } else { Color::TRANSPARENT })
        .hover(k.c.hover)
        .checked(on)
        .on_press(press)
        .child(icon(shape, 17.0).color(if on { k.c.text_base } else { k.c.text_muted }))
}

fn split(k: &Kit) -> El {
    el().w(1.0).h(20.0).fill(k.c.border_base)
}

fn tool_icon(tool: Tool) -> &'static Icon {
    match tool {
        Tool::Select => &theme::SELECT,
        Tool::Arrow => &theme::ARROW,
        Tool::Text => &theme::TEXT,
        Tool::Rectangle => &theme::RECTANGLE,
        Tool::Oval => &theme::OVAL,
        Tool::Line => &theme::LINE,
        Tool::Free => &theme::FREE,
        Tool::Highlight => &theme::MARKER,
        Tool::Blur => &theme::BLUR,
        Tool::Spotlight => &theme::SPOTLIGHT,
        Tool::Counter => &theme::COUNTER,
        Tool::Magnifier => &theme::MAGNIFIER,
        Tool::Ruler => &theme::RULER,
    }
}

fn toolbar(s: &Editor, k: &Kit) -> El {
    let does = |command| move |s: &mut Editor, tx: &mut Tx| s.run(command, tx);
    let drag = el()
        .key("drag-file")
        .label("Drag the picture into another app")
        .help("Drag the picture into another app")
        .size(30.0, 30.0)
        .center()
        .radius(7.0)
        .hover(k.c.hover)
        .cursor(Cursor::Grab)
        .drag_out(|s: &Editor| {
            let path = super::thumb::drag_file(&s.app, &s.shot().ok()?)?;
            Some(DragItem::new().file(path))
        })
        .child(icon(&theme::HAND_OFF, 17.0).color(k.c.text_muted));
    let now = s.desk.tool;
    let tool = |tool: Tool| {
        let (_, name, key) = TOOLS.into_iter().find(|(t, ..)| *t == tool).unwrap_or(TOOLS[0]);
        button(k, tool_icon(tool), &format!("{name} ({key})"), now == tool, move |s, _| s.desk.set_tool(tool))
    };
    // A group shows the one in use; the style bar below switches between them.
    let group = |name: &str, tools: &'static [Tool]| {
        let used = tools.iter().copied().find(|t| *t == now);
        let first = used.unwrap_or(tools[0]);
        button(k, tool_icon(first), name, used.is_some(), move |s, _| s.desk.set_tool(first))
    };
    let rest = s.desk.doc.backdrop.is_some() || matches!(now, Tool::Counter | Tool::Magnifier | Tool::Ruler);
    row()
        .w_full()
        .h(TOP)
        .pl(84.0)
        .pr(10.0)
        .gap(2.0)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .child(button(k, &theme::COPY, "Copy (⌘C)", false, does(Command::Copy)))
        .child(button(k, &theme::SAVE, "Save (⌘S)", false, does(Command::Save)))
        .child(button(k, &theme::PIN, "Pin on top (⌘P)", false, does(Command::Pin)))
        .child(drag)
        .child(split(k))
        .child(tool(Tool::Select))
        .child(tool(Tool::Arrow))
        .child(tool(Tool::Text))
        .child(group("Draw (P, L, H)", DRAW))
        .child(group("Shapes (R, O)", SHAPES))
        .child(split(k))
        .child(tool(Tool::Blur))
        .child(tool(Tool::Spotlight))
        .child(split(k))
        .child(button(k, &theme::MORE, "More", rest, |s, tx| {
            let menu = more(s);
            open_menu(menu, "More", tx);
        }))
        .child(el().grow(1.0))
        .child(button(k, &theme::UNDO, "Undo (⌘Z)", false, does(Command::Undo)).opacity(if s.desk.steps.can_undo() { 1.0 } else { 0.4 }))
        .child(button(k, &theme::REDO, "Redo (⇧⌘Z)", false, does(Command::Redo)).opacity(if s.desk.steps.can_redo() { 1.0 } else { 0.4 }))
}

const DRAW: &[Tool] = &[Tool::Free, Tool::Line, Tool::Highlight];
const SHAPES: &[Tool] = &[Tool::Rectangle, Tool::Oval];

/// The menu commands: their text and shortcut. `None` is a line between groups.
const MENU: &[Option<(Command, &str, &str)>] = &[
    Some((Command::Tool(Tool::Counter), "Number", "N")),
    Some((Command::Tool(Tool::Magnifier), "Magnifier", "M")),
    Some((Command::Tool(Tool::Ruler), "Ruler", "U")),
    Some((Command::Backdrop, "Background…", "")),
    None,
    Some((Command::SaveAs, "Save As…", "⇧⌘S")),
    Some((Command::Open, "Open File…", "⌘O")),
    Some((Command::OpenClipboard, "Open From Clipboard", "⇧⌘V")),
    None,
    Some((Command::AddCapture, "Add Another Screenshot", "")),
    Some((Command::ReadText, "Copy Text", "")),
    Some((Command::Gif, "Save Two Pictures as GIF", "")),
    None,
    Some((Command::ResetCrop, "Reset Crop", "")),
    Some((Command::Resize, "Change Size…", "")),
    Some((Command::TurnLeft, "Rotate Left", "")),
    Some((Command::TurnRight, "Rotate Right", "")),
    Some((Command::Merge, "Merge Drawings", "⇧⌘R")),
    Some((Command::Snap, "Line Up With Other Drawings", "")),
    None,
    Some((Command::ZoomIn, "Zoom In", "⌘+")),
    Some((Command::ZoomOut, "Zoom Out", "⌘−")),
    Some((Command::Actual, "100%", "⌘0")),
    Some((Command::Fit, "Fit", "⌘1")),
    Some((Command::ZoomSelection, "Zoom to Selection", "⌘2")),
    None,
    Some((Command::Previous, "Previous Screenshot", "⌘[")),
    Some((Command::Next, "Next Screenshot", "⌘]")),
];

/// A drawing's own menu, on a right click.
const MARK_MENU: &[Option<(Command, &str, &str)>] = &[
    Some((Command::Duplicate, "Duplicate", "⌘D")),
    Some((Command::Front, "Bring to Front", "")),
    Some((Command::Delete, "Delete", "⌫")),
];

fn menu(s: &Editor, items: &[Option<(Command, &str, &str)>]) -> PopupMenu {
    items.iter().fold(PopupMenu::new(), |menu, item| match item {
        None => menu.separator(),
        Some((command, title, keys)) => {
            let enabled = match command {
                Command::ResetCrop => s.desk.doc.is_cropped(),
                Command::Merge => !s.desk.doc.marks.is_empty(),
                Command::Gif => {
                    let top = s.desk.picked.and_then(|id| s.desk.doc.mark(id));
                    top.is_some_and(|m| matches!(m.kind, Kind::Overlay { .. }))
                }
                Command::ZoomSelection => s.desk.area.is_some() || s.desk.picked.is_some(),
                _ => true,
            };
            let checked = match command {
                Command::Snap => s.desk.style.snap,
                Command::Tool(tool) => s.desk.tool == *tool,
                Command::Backdrop => s.desk.doc.backdrop.is_some(),
                _ => false,
            };
            let mut item = PopupItem::new(format!("{command:?}"), *title).enabled(enabled).checked(checked);
            if !keys.is_empty() {
                item = item.shortcut_hint(*keys);
            }
            menu.item(item)
        }
    })
}

fn more(s: &Editor) -> PopupMenu {
    menu(s, MENU)
}

fn open_menu(menu: PopupMenu, at: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    tx.popup_menu(menu, at, |s: &mut Editor, picked, tx| {
        let all = MENU.iter().chain(MARK_MENU).flatten();
        let command = picked.and_then(|id| all.map(|(c, ..)| *c).find(|c| format!("{c:?}") == id));
        if let Some(command) = command {
            s.run(command, tx);
        }
    });
}

fn status(s: &Editor, k: &Kit, dark: bool) -> El {
    let words = |t: String| text(t).font(TextStyle::new(12.0, 500.0)).color(k.c.text_muted).single_line();
    let mut left = row().grow(1.0).shrink().gap(8.0).items_center();
    let base = &s.desk.doc.base;
    if let Some((note, _)) = &s.note {
        left = left.child(words(note.clone()).role("status").color(k.c.text_base).truncate());
    } else if let Some(warning) = &s.warning {
        left = left
            .child(icon(&theme::NOTICE, 14.0).color(theme::warning(dark)))
            .child(words(warning.clone()).role("status").color(k.c.text_base).truncate())
            .child(
                el().role("button")
                    .label("Dismiss warning")
                    .size(24.0, 24.0)
                    .center()
                    .radius(5.0)
                    .hover(k.c.hover)
                    .on_press(|s: &mut Editor| s.warning = None)
                    .child(icon(&theme::CLOSE, 11.0).color(k.c.text_muted)),
            );
    } else if s.desk.styled_tool() == Tool::Blur && s.set.history {
        left = left.child(words("The original remains in screenshot history.".into()).truncate());
    } else if let Some(pair) = s.desk.area.and_then(|a| measure::pair(base, a)) {
        for c in pair {
            left = left.child(swatch(k, c));
        }
        left = left.child(words(format!("Contrast {}", measure::contrast(pair, s.set.contrast))));
    } else if let Some(c) = s.desk.pixel().and_then(|[x, y]| base.pixel(x, y)) {
        left = left
            .child(swatch(k, c))
            .child(words(measure::written(c, s.set.color_format)).color(k.c.text_base))
            .child(words("Tab to copy".into()));
    }
    let shown = s.desk.area.unwrap_or(s.desk.doc.frame);
    let one = s.unit();
    let size = format!("{} × {} {}", short(shown.w / one), short(shown.h / one), if s.set.pixels { "px" } else { "pt" });
    let zoom = format!("{:.0}%", s.desk.camera().zoom * s.desk.doc.scale() * 100.0);
    let tap = |key: &'static str, help: &'static str, label: String| {
        el().key(key)
            .role("button")
            .label(help)
            .help(help)
            .h(22.0)
            .px(6.0)
            .center()
            .radius(5.0)
            .hover(k.c.hover)
            .child(words(label))
    };
    row()
        .w_full()
        .h(BOTTOM)
        .px(12.0)
        .gap(6.0)
        .items_center()
        .border_sides([1.0, 0.0, 0.0, 0.0], k.c.border_muted)
        .child(left)
        .child(tap("size", "Change between points and pixels", size).on_press(|s: &mut Editor| {
            let pixels = !s.set.pixels;
            s.change(|set| set.pixels = pixels);
        }))
        .child(tap("zoom", "100% or fit", zoom).on_press(|s: &mut Editor| {
            let one = 1.0 / s.desk.doc.scale();
            if (s.desk.camera().zoom - one).abs() < one * 0.005 { s.desk.fit() } else { s.desk.actual() }
        }))
}

fn swatch(k: &Kit, c: Rgba) -> El {
    el().size(14.0, 14.0).radius(4.0).fill(color(c)).border(1.0, k.c.border_base)
}

fn pill(k: &Kit) -> El {
    row()
        .min_h(42.0)
        .px(10.0)
        .py(4.0)
        .gap(4.0)
        .items_center()
        // The smallest window is narrower than the longest row.
        .flex_wrap()
        .justify_center()
        .radius(11.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(4.0, 14.0, Color { a: 0.18, ..Color::BLACK })
}

fn slider(k: &Kit, name: &'static str, value: f64, range: (f64, f64), step: f64, change: fn(&mut Editor, f64)) -> El {
    Slider::new(format!("slider-{name}"), value as f32)
        .range(range.0 as f32..=range.1 as f32)
        .step(step as f32)
        .label(name)
        .hide_label()
        .width(96.0)
        .value_text(short(value))
        .on_change(move |s: &mut Editor, value, _| change(s, f64::from(value)))
        .build(k)
        .help(name)
}

fn restyle(s: &mut Editor, change: impl Fn(&mut Style)) {
    s.desk.restyle(change);
    s.remember_style();
    s.find_words();
}

/// One row of choices, such as the arrow heads.
fn choices<T: Copy + PartialEq + 'static>(
    k: &Kit,
    now: T,
    all: &[(T, &'static Icon, &str)],
    set: fn(&mut Style, T),
) -> Vec<El> {
    all.iter()
        .map(|(value, shape, name)| {
            let value = *value;
            button(k, shape, name, value == now, move |s, _| restyle(s, |style| set(style, value)))
        })
        .collect()
}

/// The style bar for the picked drawing or the tool in use.
fn looks(s: &Editor, k: &Kit) -> Option<El> {
    let tool = s.desk.styled_tool();
    if let Some(Kind::Overlay { clear, .. }) = s.desk.picked.and_then(|id| s.desk.doc.mark(id)).map(|m| &m.kind) {
        let bar = slider(k, "See-through", f64::from(*clear), (1.0, 10.0), 1.0, |s, v| {
            let Some(id) = s.desk.picked else { return };
            s.desk.edit(|doc| {
                if let Some(Kind::Overlay { clear, .. }) = doc.mark_mut(id).map(|m| &mut m.kind) {
                    *clear = v as u8;
                }
            });
        });
        return Some(pill(k).child(bar));
    }
    if tool == Tool::Select {
        return None;
    }
    let style = s.desk.shown_style();
    let name = TOOLS.iter().find(|(t, ..)| *t == tool).map_or("", |(_, name, _)| name);
    let mut bar = pill(k).child(text(name).font(TextStyle::new(12.0, 600.0)).color(k.c.text_base).single_line().px(4.0));
    let family = [DRAW, SHAPES].into_iter().find(|tools| tools.contains(&tool) && s.desk.picked.is_none());
    for other in family.into_iter().flatten().copied() {
        let (_, name, key) = TOOLS.into_iter().find(|(t, ..)| *t == other).unwrap_or(TOOLS[0]);
        bar = bar.child(button(k, tool_icon(other), &format!("{name} ({key})"), other == tool, move |s, _| s.desk.set_tool(other)));
    }
    bar = bar.child(split(k));
    if !matches!(tool, Tool::Blur | Tool::Spotlight) {
        for (i, c) in COLORS.iter().chain(&style.own).copied().enumerate() {
            let on = c == style.color(tool);
            bar = bar.child(
                el().key(format!("color-{c:?}"))
                    .role("button")
                    .label(COLOR_NAMES.get(i).map_or_else(|| measure::written(c, s.set.color_format), |name| name.to_string()))
                    .size(24.0, 24.0)
                    .center()
                    .radius(12.0)
                    .border(if on { 2.0 } else { 0.0 }, k.c.text_base)
                    .checked(on)
                    .on_press(move |s: &mut Editor| restyle(s, |style| style.set_color(tool, c)))
                    .child(el().size(16.0, 16.0).radius(8.0).fill(color(c)).border(1.0, k.c.border_base)),
            );
        }
        bar = bar.child(button(k, &theme::PLUS, "Add a colour", false, |s, _| {
            let near = s.desk.pixel().and_then(|[x, y]| s.desk.doc.base.pixel(x, y)).unwrap_or(s.desk.style.color(s.desk.styled_tool()));
            s.fields.insert("color", rune::TextEdit::new(measure::written(near, super::settings::ColorFormat::Plain)));
            s.panel = Some(Panel::Color);
        }));
        bar = bar.child(split(k));
        let most = if tool == Tool::Text { (8.0, 120.0) } else { (1.0, 24.0) };
        bar = bar.child(slider(k, "Size", style.size(tool), most, 1.0, |s, v| {
            let tool = s.desk.styled_tool();
            restyle(s, |style| {
                style.sizes.insert(tool, v);
            });
        }));
    }
    let mut groups: Vec<Vec<El>> = Vec::new();
    match tool {
        Tool::Arrow => groups.push(choices(k, style.head, &[
            (Head::Filled, &theme::HEAD_FILLED, "Filled head"),
            (Head::Open, &theme::HEAD_OPEN, "Open head"),
            (Head::Double, &theme::HEAD_DOUBLE, "Head on both ends"),
            (Head::Tapered, &theme::HEAD_TAPERED, "Tapered"),
        ], |s, v| s.head = v)),
        Tool::Rectangle | Tool::Oval => groups.push(choices(k, style.fill, &[
            (Fill::None, &theme::RECTANGLE, "Outline"),
            (Fill::Tint, &theme::FILL_TINT, "See-through"),
            (Fill::Solid, &theme::FILL_SOLID, "Solid"),
        ], |s, v| s.fill = v)),
        Tool::Text => groups.push(choices(k, style.look, &[
            (TextLook::Plain, &theme::TEXT, "Plain text"),
            (TextLook::Outlined, &theme::TEXT_OUTLINED, "Outlined text"),
            (TextLook::Boxed, &theme::TEXT_BOXED, "Text in a box"),
        ], |s, v| s.look = v)),
        Tool::Blur => {
            groups.push(choices(k, style.hide, &[
                (Hide::Blur, &theme::BLUR, "Blur"),
                (Hide::Pixels, &theme::HIDE_PIXELS, "Pixelate"),
                (Hide::Text, &theme::HIDE_TEXT, "Blur detected text"),
                (Hide::Erase, &theme::HIDE_ERASE, "Erase area"),
            ], |s, v| s.hide = v));
            if style.hide != Hide::Erase {
                groups.push(vec![slider(k, "Strength", f64::from(style.strength), (1.0, 10.0), 1.0, |s, v| {
                    restyle(s, |style| style.strength = v as u8);
                })]);
            }
        }
        Tool::Spotlight => groups.push(vec![slider(k, "Darkness", f64::from(style.dark), (1.0, 9.0), 1.0, |s, v| {
            restyle(s, |style| style.dark = v as u8);
        })]),
        Tool::Magnifier => groups.push(vec![slider(k, "Zoom", style.zoom, (1.5, 6.0), 0.5, |s, v| {
            restyle(s, |style| style.zoom = v);
        })]),
        _ => {}
    }
    if matches!(tool, Tool::Arrow | Tool::Line | Tool::Rectangle | Tool::Oval | Tool::Free) {
        groups.push(choices(k, style.stroke, &[
            (Stroke::Plain, &theme::STROKE_PLAIN, "Plain line"),
            (Stroke::Dashed, &theme::STROKE_DASHED, "Dashed line"),
            (Stroke::Hand, &theme::STROKE_HAND, "Drawn by hand (⌘R for another)"),
        ], |s, v| s.stroke = v));
    }
    let first = matches!(tool, Tool::Blur | Tool::Spotlight);
    for (i, group) in groups.into_iter().enumerate() {
        if i > 0 || !first {
            bar = bar.child(split(k));
        }
        bar = bar.children(group);
    }
    Some(bar)
}

fn field(s: &Editor, k: &Kit, key: &'static str, label: &str, done: fn(&mut Editor)) -> El {
    let empty = rune::TextEdit::new("");
    TextInput::new(s.fields.get(key).unwrap_or(&empty))
        .label(label)
        .width(Some(92.0))
        .on_edit(move |s: &mut Editor| s.fields.entry(key).or_insert_with(|| rune::TextEdit::new("")))
        .on_submit(move |s: &mut Editor, _| done(s))
        .build(k)
}

fn text_button(k: &Kit, label: &str, main: bool, press: fn(&mut Editor)) -> El {
    Button::new(label)
        .variant(if main { ButtonVariant::Contrast } else { ButtonVariant::Neutral })
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut Editor, _: &mut Tx| press(s))
        .build(k)
}

fn sizes(s: &Editor, k: &Kit) -> El {
    let cross = text("×").font(TextStyle::new(13.0, 500.0)).color(k.c.text_muted);
    pill(k)
        .child(field(s, k, "width", "Width", Editor::resize))
        .child(cross)
        .child(field(s, k, "height", "Height", Editor::resize))
        .child(text_button(k, "Half", false, |s| {
            let f = s.desk.doc.frame;
            s.fields.insert("width", rune::TextEdit::new(short(f.w / 2.0 / s.unit())));
            s.fields.insert("height", rune::TextEdit::new(short(f.h / 2.0 / s.unit())));
            s.resize();
        }))
        .child(text_button(k, "Change Size", true, Editor::resize))
        .child(button(k, &theme::CLOSE, "Close", false, |s, _| s.panel = None))
}

fn add_color(s: &mut Editor) {
    let typed = s.fields.get("color").map(|e| e.text.trim().trim_start_matches('#').to_string());
    let Some(c) = typed.and_then(|t| super::window_shot::parse_color(&t)) else {
        return s.say("Type a colour as six letters and digits, such as FF8000.");
    };
    s.panel = None;
    let tool = s.desk.styled_tool();
    restyle(s, |style| {
        style.set_color(tool, c);
        if !COLORS.contains(&c) && !style.own.contains(&c) {
            style.own.push(c);
            // The bar has room for a few.
            if style.own.len() > 4 {
                style.own.remove(0);
            }
        }
    });
}

fn own_color(s: &Editor, k: &Kit) -> El {
    pill(k)
        .child(text("#").font(TextStyle::new(13.0, 500.0)).color(k.c.text_muted))
        .child(field(s, k, "color", "Colour", add_color))
        .child(text_button(k, "Add", true, add_color))
        .child(button(k, &theme::CLOSE, "Close", false, |s, _| s.panel = None))
}

fn change_back(s: &mut Editor, change: impl FnOnce(&mut Backdrop)) {
    s.desk.whole(|doc| {
        if let Some(back) = &mut doc.backdrop {
            change(back);
        }
    });
}

fn backdrops(s: &Editor, k: &Kit) -> El {
    let Some(now) = &s.desk.doc.backdrop else { return pill(k) };
    let mut bar = pill(k);
    for (back, name) in BACKDROPS.into_iter().zip(BACKDROP_NAMES) {
        let colors = back.colors;
        let on = colors == now.colors;
        bar = bar.child(
            el().key(format!("back-{colors:?}"))
                .role("button")
                .label(name)
                .help(name)
                .size(24.0, 24.0)
                .radius(7.0)
                .fill(color(colors[0]))
                .linear_gradient(2.36, [(0.0, color(colors[0])), (1.0, color(colors[1]))])
                .border(if on { 2.0 } else { 1.0 }, if on { k.c.text_base } else { k.c.border_base })
                .checked(on)
                .on_press(move |s: &mut Editor| change_back(s, |b| b.colors = colors)),
        );
    }
    bar.child(split(k))
        .child(slider(k, "Room round the picture", now.padding, (0.0, 160.0), 8.0, |s, v| change_back(s, |b| b.padding = v)))
        .child(slider(k, "Round corners", now.corners, (0.0, 40.0), 2.0, |s, v| change_back(s, |b| b.corners = v)))
        .child(
            Switch::new(now.shadow)
                .key("shadow")
                .label("Shadow")
                .on_toggle(|s: &mut Editor| change_back(s, |b| b.shadow = !b.shadow))
                .build(k),
        )
        .child(text_button(k, "Remove", false, |s| {
            s.desk.whole(|doc| doc.backdrop = None);
            s.panel = None;
        }))
        .child(button(k, &theme::CLOSE, "Close", false, |s, _| s.panel = None))
}

fn desk(s: &Editor, k: &Kit, room: Point) -> El {
    let camera = s.desk.look(room);
    let doc = Doc { marks: s.desk.marks(), ..s.desk.doc.clone() };
    let (w, h) = (room[0] as f32, room[1] as f32);
    let mut layers = s.layers.borrow_mut();
    let sharp = |e: El| if camera.zoom > 1.0 { e.image_filter(ImageFilter::Nearest) } else { e };

    let mut root = el()
        .key("canvas")
        .label("Picture")
        .size(w, h)
        .clip_rounded(0.0)
        .fill(k.c.layer_02)
        .cursor(cursor(s, camera));
    if let Some(back) = layers.back(&doc) {
        root = root.child(place(el().pixels(&back), camera.rect(doc.shown())));
    }
    let on = camera.rect(doc.frame);
    let near = Camera { at: [camera.at[0] - on.x, camera.at[1] - on.y], ..camera };
    let mut page = place(el(), on).clip_rounded(0.0);
    if let Some(back) = &doc.backdrop {
        page = page.clip_rounded((back.corners * doc.scale() * camera.zoom) as f32);
    }
    for (r, pixels) in layers.base(&doc.base) {
        page = page.child(place(sharp(el().pixels(pixels)), near.rect(*r)));
    }
    for (r, pixels) in layers.marks(&doc) {
        page = page.child(place(sharp(el().pixels(&pixels)), near.rect(r)));
    }
    if let Some(dark) = layers.dark(&doc, camera.zoom * 2.0) {
        page = page.child(place(el().pixels(&dark), Rect::new(0.0, 0.0, on.w, on.h)));
    }
    root = root.child(page).child(canvas(marks(s, camera, room)).size(w, h).absolute(0.0, 0.0));
    if let Some(typing) = typing(s, camera) {
        root = root.child(typing);
    }
    for (at, words) in labels(s, camera) {
        root = root.child(label(at, words, room));
    }
    root.on_pointer_move_local(|s: &mut Editor, e, tx| {
        s.desk.at = Some([f64::from(e.x), f64::from(e.y)]);
        s.desk.outer = tx.mods().shift;
    })
    .on_hover_change(|s: &mut Editor, over, _| {
        if !over && !s.desk.is_busy() {
            s.desk.at = None;
        }
    })
    .pointer_buttons([PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle])
    .on_drag(|s: &mut Editor, drag: &mut Drag, tx| {
        let at = [f64::from(drag.x), f64::from(drag.y)];
        let mods = tx.mods();
        let second = tx.button() != PointerButton::Primary;
        match drag.phase {
            Phase::Down => {
                if s.panel != Some(Panel::Backdrop) {
                    s.panel = None;
                }
                s.second = second.then_some(at);
                tx.blur();
                s.desk.press(at, mods, drag.clicks, second);
            }
            Phase::Move => s.desk.drag(at, mods),
            Phase::Up if drag.cancelled() => s.desk.cancel(),
            Phase::Up => {
                s.desk.release(mods);
                s.find_words();
                let still = |from: Point| super::doc::distance(from, at) < 4.0;
                if tx.button() == PointerButton::Secondary && s.second.take().is_some_and(still) {
                    let p = s.desk.camera().to_picture(at);
                    let hit = s.desk.doc.hit(p, 6.0 / s.desk.camera().zoom);
                    let items = if hit.is_some() { MARK_MENU } else { MENU };
                    s.desk.picked = hit;
                    open_menu(menu(s, items), (at[0] as f32, at[1] as f32 + TOP), tx);
                }
            }
        }
    })
    .on_wheel(|s: &mut Editor, wheel, _| {
        let (dx, dy) = (f64::from(wheel.dx), f64::from(wheel.dy));
        let at = Some([f64::from(wheel.x), f64::from(wheel.y)]);
        if wheel.mods.cmd || s.desk.zoom_key {
            s.desk.zoom((dy / 200.0).exp(), at);
        } else if s.desk.tool == Tool::Ruler && !wheel.mods.shift {
            let by = if dy > 0.0 { 1i16 } else { -1 };
            s.desk.tolerance = (i16::from(s.desk.tolerance) + by).clamp(0, 120) as u8;
            let now = s.desk.tolerance;
            s.say(format!("Ruler passes over colour changes up to {now}"));
        } else {
            s.desk.pan(dx, dy);
        }
        true
    })
    .on_magnify(|s: &mut Editor, e, _| {
        s.desk.zoom(1.0 + f64::from(e.delta), Some([f64::from(e.x), f64::from(e.y)]));
        true
    })
    .on_drop_files(|s: &mut Editor, files: &[std::path::PathBuf], _| s.drop_files(files))
}

fn cursor(s: &Editor, camera: Camera) -> Cursor {
    let desk = &s.desk;
    if desk.is_panning() {
        return Cursor::Grab;
    }
    let Some(p) = desk.pointer() else { return Cursor::Default };
    let near = 9.0 / camera.zoom;
    let on = |points: &[Point]| points.iter().rposition(|q| super::doc::distance(*q, p) <= near);
    let edge = |i: usize| [Cursor::ResizeNwse, Cursor::ResizeNs, Cursor::ResizeNesw, Cursor::ResizeEw][i % 4];
    if let Some(mark) = desk.picked.and_then(|id| desk.doc.mark(id)) {
        let handles = mark.handles();
        if let Some(i) = on(&handles) {
            return if handles.len() == 8 { edge(i) } else { Cursor::Pointer };
        }
        if mark.hit(p, 6.0 / camera.zoom, desk.doc.scale()) {
            return Cursor::Move;
        }
    }
    match desk.tool {
        Tool::Select => {
            if let Some(area) = desk.area {
                if let Some(i) = on(&corners(area)) {
                    return edge(i);
                }
                if area.contains(p) {
                    return Cursor::Move;
                }
            }
            if desk.doc.hit(p, 6.0 / camera.zoom).is_some() { Cursor::Pointer } else { Cursor::Crosshair }
        }
        Tool::Text => Cursor::Text,
        _ => Cursor::Crosshair,
    }
}

fn frame(shape: Shape, r: Rect, wide: f32, c: Color) -> Shape {
    let [x, y, w, h] = floats(r);
    shape
        .rect([x, y, w, wide], c)
        .rect([x, y + h - wide, w, wide], c)
        .rect([x, y, wide, h], c)
        .rect([x + w - wide, y, wide, h], c)
}

fn handles(mut shape: Shape, points: impl IntoIterator<Item = Point>) -> Shape {
    for p in points {
        let [x, y] = spot(p);
        for (r, c) in [(5.0, BLUE), (3.5, Color::WHITE)] {
            shape = shape.line([x, y], [x + 0.01, y], r * 2.0, LineCap::Round, c);
        }
    }
    shape
}

/// The lines and handles that help but are not part of the picture.
fn marks(s: &Editor, camera: Camera, room: Point) -> Shape {
    let desk = &s.desk;
    let mut shape = Shape::new();
    let line = |shape: Shape, g: &super::desk::Guide, c: Color| {
        let at = camera.to_view([g.at, g.at]);
        if g.upright {
            shape.rect([at[0] as f32 - 0.5, 0.0, 1.0, room[1] as f32], c)
        } else {
            shape.rect([0.0, at[1] as f32 - 0.5, room[0] as f32, 1.0], c)
        }
    };
    // Up close, a line between pixels.
    if camera.zoom >= 12.0 {
        let (on, thin) = (camera.rect(desk.doc.frame), Color { a: 0.18, r: 0.5, g: 0.5, b: 0.5 });
        let (left, right) = (on.x.max(0.0), on.right().min(room[0]));
        let (top, bottom) = (on.y.max(0.0), on.bottom().min(room[1]));
        let first = |v: f64, start: f64| start + ((v - start) / camera.zoom).ceil() * camera.zoom;
        let mut x = first(left, on.x);
        while x < right {
            shape = shape.rect([x as f32, top as f32, 0.5, (bottom - top) as f32], thin);
            x += camera.zoom;
        }
        let mut y = first(top, on.y);
        while y < bottom {
            shape = shape.rect([left as f32, y as f32, (right - left) as f32, 0.5], thin);
            y += camera.zoom;
        }
    }
    if desk.tool == Tool::Ruler && !desk.is_busy() {
        for (a, b) in desk.ruler() {
            let ([x1, y1], [x2, y2]) = (spot(camera.to_view(a)), spot(camera.to_view(b)));
            let across = y1 == y2;
            shape = if across {
                shape.rect([x1, y1 - 0.5, x2 - x1, 1.0], PINK)
            } else {
                shape.rect([x1 - 0.5, y1, 1.0, y2 - y1], PINK)
            };
            for (x, y) in [(x1, y1), (x2, y2)] {
                let end = if across { [x - 0.5, y - 5.0, 1.0, 10.0] } else { [x - 5.0, y - 0.5, 10.0, 1.0] };
                shape = shape.rect(end, PINK);
            }
        }
    }
    for g in &desk.guides {
        shape = line(shape, g, BLUE);
    }
    for g in &desk.snapped {
        shape = line(shape, g, PINK);
    }
    if let Some(area) = desk.area {
        let (r, all) = (camera.rect(area), camera.rect(desk.doc.frame));
        for part in [
            Rect::between([all.x, all.y], [all.right(), r.y]),
            Rect::between([all.x, r.bottom()], [all.right(), all.bottom()]),
            Rect::between([all.x, r.y], [r.x, r.bottom()]),
            Rect::between([r.right(), r.y], [all.right(), r.bottom()]),
        ] {
            shape = shape.rect(floats(part), DIM);
        }
        shape = frame(shape, r, 1.0, Color::WHITE);
        // Handles would hide a tiny selection.
        if r.w > 24.0 && r.h > 24.0 {
            shape = handles(shape, corners(r));
        }
    }
    if let Some(mark) = desk.picked.and_then(|id| desk.doc.mark(id)) {
        let points = mark.handles();
        if points.is_empty() {
            let r = camera.rect(mark.outline(desk.doc.scale()));
            shape = frame(shape, Rect::new(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0), 1.0, BLUE);
        }
        shape = handles(shape, points.into_iter().map(|p| camera.to_view(p)));
    }
    if let Some(r) = desk.zoom_box() {
        shape = frame(shape, camera.rect(r), 1.0, BLUE);
    }
    shape
}

/// Sizes shown on the canvas: what the ruler finds, and the shape being drawn or selected.
fn labels(s: &Editor, camera: Camera) -> Vec<(Point, String)> {
    let (desk, one) = (&s.desk, s.unit());
    if desk.is_busy() {
        let Some(at) = desk.at else { return Vec::new() };
        let new = desk.marks().last().filter(|m| desk.doc.mark(m.id).is_none()).map(|m| m.outline(desk.doc.scale()));
        let Some(r) = desk.area.or(new) else { return Vec::new() };
        let words = format!("{} × {}", short(r.w / one), short(r.h / one));
        return vec![([at[0] + 14.0, at[1] + 18.0], words)];
    }
    if desk.tool != Tool::Ruler {
        return Vec::new();
    }
    let Some([x, y]) = desk.at else { return Vec::new() };
    let lines = desk.ruler();
    lines
        .into_iter()
        .map(|(a, b)| {
            let words = format!("{} {}", short(super::doc::distance(a, b) / one), if s.set.pixels { "px" } else { "pt" });
            // Beside the pointer, where the line may be longer than the window.
            let across = a[1] == b[1];
            let near = camera.to_view(b);
            let at = if across {
                [(x + 16.0).min(near[0].max(x + 16.0)), y - 24.0]
            } else {
                [x + 8.0, (y + 16.0).min(near[1].max(y + 16.0))]
            };
            (at, words)
        })
        .collect()
}

fn label(at: Point, words: String, room: Point) -> El {
    // About as wide as these digits are, so a label at the edge stays inside.
    let wide = words.chars().count() as f64 * 8.0 + 14.0;
    let x = at[0].clamp(4.0, (room[0] - wide - 4.0).max(4.0));
    let y = at[1].clamp(4.0, (room[1] - 24.0).max(4.0));
    row()
        .absolute(x as f32, y as f32)
        .h(20.0)
        .px(6.0)
        .items_center()
        .radius(5.0)
        .fill(Color { a: 0.82, ..Color::BLACK })
        .child(text(words).font(TextStyle::new(11.0, 600.0)).color(Color::WHITE).single_line())
}

/// The field that takes the typing. The letters come from the picture's own renderer, so this
/// shows only the caret and the selection, over them.
fn typing(s: &Editor, camera: Camera) -> Option<El> {
    let typing = s.desk.typing.as_ref()?;
    let mark = typing.shown();
    let scale = s.desk.doc.scale();
    let size = mark.size * scale;
    let r = camera.rect(mark.outline(scale));
    let pad = (draw::text_padding(size, typing.look()) * camera.zoom) as f32;
    let line = (draw::text_size("x", size, TextLook::Plain)[1] * camera.zoom) as f32;
    let style = TextStyle::new((size * camera.zoom) as f32, 700.0)
        .family(Family::Named("SF Pro, .SF NS, .AppleSystemUIFont, Helvetica Neue"))
        .lh(line);
    let input = text_input(&typing.edit, style)
        .key("typing")
        .label("Text")
        .color(Color::TRANSPARENT)
        .caret_color(color(if typing.look() == TextLook::Boxed { draw::ink_on(mark.color) } else { mark.color }))
        .smart_quotes(false)
        .smart_dashes(false)
        .size(r.w as f32 - pad * 2.0 + 24.0, r.h as f32 - pad * 2.0)
        .on_edit(|s: &mut Editor| &mut s.desk.typing.as_mut().expect("text is being typed").edit)
        .on_escape(|s: &mut Editor, _| s.desk.commit());
    Some(input.absolute(r.x as f32 + pad, r.y as f32 + pad))
}

#[cfg(debug_assertions)]
pub const SCENES: &[(&str, fn(&mut Editor))] = &[
    ("edit", |_| {}),
    ("edit-warning", |s| s.warning = Some(super::scroll::CHANGED.into())),
    ("edit-arrow", |s| {
        s.desk.set_tool(Tool::Arrow);
        s.desk.put(Kind::Arrow { from: [300.0, 900.0], to: [700.0, 500.0], bend: Some([400.0, 600.0]), head: Head::Filled });
    }),
    ("edit-shape", |s| {
        s.desk.style.own = vec![[0, 128, 128, 255], [90, 60, 20, 255], [200, 0, 120, 255], [40, 40, 90, 255]];
        s.desk.set_tool(Tool::Rectangle);
    }),
    ("edit-area", |s| {
        s.desk.area = Some(Rect::new(400.0, 80.0, 700.0, 460.0));
    }),
    ("edit-text", |s| {
        s.desk.set_tool(Tool::Text);
        s.desk.press([300.0, 200.0], rune::Mods::NONE, 1, false);
        if let Some(t) = &mut s.desk.typing {
            t.edit = rune::TextEdit::new("Look here, नमस्ते\nsecond line");
            t.edit.focused = true;
            t.edit.anchor = 5;
            t.edit.focus = 9;
        }
    }),
    ("edit-many", |s| {
        let doc = &mut s.desk;
        doc.set_tool(Tool::Blur);
        doc.put(Kind::Hide { rect: Rect::new(420.0, 100.0, 500.0, 160.0), how: Hide::Blur, strength: 5, words: vec![] });
        doc.set_tool(Tool::Highlight);
        doc.put(Kind::Highlight { points: vec![[420.0, 660.0], [800.0, 660.0]] });
        doc.set_tool(Tool::Counter);
        doc.put(Kind::Counter { at: [380.0, 660.0], number: 1 });
        doc.set_tool(Tool::Magnifier);
        doc.put(Kind::Magnifier { from: [1400.0, 300.0], at: [1100.0, 700.0], radius: 180.0, zoom: 2.0 });
        doc.set_tool(Tool::Spotlight);
        doc.put(Kind::Spotlight { rect: Rect::new(360.0, 60.0, 1200.0, 900.0), dark: 5 });
    }),
    // For the pictures in the documents, over `docs/media/source/poster.html`.
    ("edit-poster", |s| {
        let doc = &mut s.desk;
        doc.set_tool(Tool::Blur);
        doc.put(Kind::Hide { rect: Rect::new(416.0, 750.0, 416.0, 58.0), how: Hide::Blur, strength: 6, words: vec![] });
        doc.set_tool(Tool::Counter);
        doc.put(Kind::Counter { at: [76.0, 568.0], number: 1 });
        doc.set_tool(Tool::Arrow);
        doc.put(Kind::Arrow { from: [1290.0, 330.0], to: [960.0, 450.0], bend: Some([1210.0, 440.0]), head: Head::Filled });
    }),
    ("edit-back", |s| {
        s.desk.doc.backdrop = Some(BACKDROPS[0].clone());
        s.panel = Some(Panel::Backdrop);
    }),
    ("edit-size", |s| {
        s.fields.insert("width", rune::TextEdit::new("820"));
        s.fields.insert("height", rune::TextEdit::new("640"));
        s.panel = Some(Panel::Size);
    }),
    ("edit-ruler", |s| {
        s.desk.set_tool(Tool::Ruler);
        s.desk.at = Some([420.0, 220.0]);
    }),
    ("edit-near", |s| {
        s.desk.look([900.0, 642.0]);
        s.desk.zoom(40.0, Some([300.0, 300.0]));
        s.desk.at = Some([420.0, 220.0]);
    }),
];
