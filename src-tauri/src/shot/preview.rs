//! Draws the screenshot screens over a made-up picture, for checking how they look:
//! `MULTITOAD_PREVIEW=shot-pick multitoad --snap out.png --scene pick-area`.

use rune::{App, AppSpec, Color, Cx, El};

use super::capture::{Screen, WindowInfo};
use super::{editor_view, picker, thumb, Picture, Rect};

/// The file in `MULTITOAD_PREVIEW_PICTURE`, or a coloured pattern.
pub fn picture() -> Picture {
    if let Some(p) = std::env::var_os("MULTITOAD_PREVIEW_PICTURE")
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| Picture::decode(&bytes).ok())
    {
        return p;
    }
    let (w, h) = (1640u32, 1280u32);
    let rgba = (0..w * h)
        .flat_map(|i| {
            let (x, y) = (i % w, i / w);
            let check = if (x / 40 + y / 40) % 2 == 0 { 24 } else { 0 };
            [(x * 200 / w) as u8 + check, 90 + check, (y * 200 / h) as u8 + check, 255]
        })
        .collect();
    Picture::new(w, h, 2.0, rgba).expect("a picture")
}

fn thumb_view(s: &thumb::Thumb, cx: &mut Cx<thumb::Thumb>) -> El {
    thumb::view(s, cx).fill(Color::srgb(0x5b7a99))
}

pub fn run() {
    if std::env::var("MULTITOAD_PREVIEW").is_ok_and(|which| which == "shot-thumb") {
        let spec = AppSpec {
            scenes: thumb::SCENES,
            ..AppSpec::new("Preview", (300.0, 260.0), || thumb::spec(Default::default()).1, thumb_view)
        };
        return App::new(spec).run();
    }
    if std::env::var("MULTITOAD_PREVIEW").is_ok_and(|which| which == "shot-edit") {
        let spec = AppSpec {
            scenes: editor_view::SCENES,
            ..AppSpec::new(
                "Preview",
                (900.0, 720.0),
                || {
                    let doc = super::doc::Doc::new(picture());
                    super::editor::Editor::new(Default::default(), doc, Default::default(), chrono::Local::now())
                },
                editor_view::view,
            )
        };
        return App::new(spec).run();
    }
    let spec = AppSpec {
        scenes: picker::SCENES,
        ..AppSpec::new(
            "Preview",
            (820.0, 640.0),
            || {
                let picture = picture();
                let frame = Rect::new(0.0, 0.0, 820.0, 640.0);
                let window = WindowInfo {
                    id: 1,
                    pid: 1,
                    frame: Rect::new(200.0, 120.0, 500.0, 380.0),
                    app: "Notes".into(),
                    title: "Shopping list".into(),
                    layer: 0,
                };
                picker::sample(Screen { id: 1, frame, picture }, window)
            },
            picker::view,
        )
    };
    App::new(spec).run();
}
