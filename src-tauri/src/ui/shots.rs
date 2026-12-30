//! The Screenshots page.

use rune::privacy::Permission;
use rune::{col, row, El};
use rune_kit::ButtonVariant;

use super::setup;
use super::window::{stored, Confirm, Ui, Window};
use crate::shot::settings::ShotSettings;
use crate::shot::{history, shortcut_groups};

fn change(s: &mut Window, change: impl FnOnce(&mut ShotSettings)) {
    let mut all = crate::settings::get_settings(&s.app);
    change(&mut all.shot);
    crate::settings::write_settings(&s.app, all);
    s.refresh();
}

fn toggle(ui: &Ui, title: &str, about: &str, on: bool, set: fn(&mut ShotSettings, bool)) -> El {
    ui.toggle_with(title, about, on, move |s| change(s, |shot| set(shot, !on)))
}

/// One of a few values, matched by how the settings file writes them.
fn choice<T: serde::Serialize + serde::de::DeserializeOwned + 'static>(
    ui: &mut Ui,
    title: &str,
    about: &str,
    now: &T,
    options: &[(&str, &str)],
    set: fn(&mut ShotSettings, T),
) -> El {
    let options = options.iter().map(|(id, name)| (id.to_string(), name.to_string())).collect();
    ui.choice_with(title, about, &stored(now), options, move |s, id| {
        if let Ok(value) = serde_json::from_value(id.into()) {
            change(s, |shot| set(shot, value));
        }
    })
}

fn words(
    ui: &Ui,
    title: &'static str,
    about: &str,
    now: &str,
    empty: &str,
    set: fn(&mut ShotSettings, String),
) -> El {
    ui.words(title, about, now, empty, |_| None, move |s, typed| change(s, |shot| set(shot, typed)))
}

/// One of the places a screenshot goes. The last one can't be turned off.
fn place(ui: &Ui, title: &str, on: bool, set: fn(&mut ShotSettings, bool)) -> El {
    ui.toggle_with(title, "", on, move |s| put(s, |shot| set(shot, !on)))
}

fn put(s: &mut Window, edit: impl FnOnce(&mut ShotSettings)) {
    let mut next = s.settings.shot.clone();
    edit(&mut next);
    if next.goes_somewhere() {
        change(s, |shot| *shot = next);
    } else {
        s.message = Some("Choose where your screenshots go.".into());
    }
}

pub fn view(ui: &mut Ui) -> El {
    let header = ui.header(
        "Screenshots",
        "Drag to capture an area. Press Space to select a window. Esc cancels.",
        Some(ui.keys("screenshot", "Screenshot")),
    );
    let header = ui.with_trouble("screenshot", header);
    let mut page = col().w_full().gap(22.0).child(header);
    if !setup::shots_ready(ui.s) {
        page = page.child(ui.boxed(vec![setup::permission(
            ui,
            "Allow Screen Recording access",
            "Multitoad needs it to take screenshots. They stay on this Mac. macOS may ask to reopen Multitoad.",
            Permission::ScreenRecording,
        )]));
    }
    let (after, kept) = (after(ui), kept(ui));
    page = page.child(ui.group("After capture", after)).child(ui.group("History", kept));
    let more = col()
        .w_full()
        .gap(6.0)
        .child(ui.disclosure("shot-keys", "More capture shortcuts", shortcuts))
        .child(ui.disclosure("shot-files", "File naming and format", files))
        .child(ui.disclosure("shot-taking", "Windows and scrolling", taking))
        .child(ui.disclosure("shot-text", "Text recognition", reading))
        .child(ui.disclosure("shot-measuring", "Colours and measurements", measuring));
    page.child(more)
}

fn after(ui: &mut Ui) -> Vec<El> {
    let set = ui.s.settings.shot.clone();
    let shown = if set.show { stored(&set.area_opens) } else { "nothing".into() };
    let options = [("thumbnail", "Thumbnail"), ("editor", "Editor"), ("nothing", "Don't show")];
    let options = options.map(|(id, name)| (id.to_string(), name.to_string())).to_vec();
    let mut rows = vec![ui.choice_with("Show", "", &shown, options, |s, id| {
        let opens = serde_json::from_value(id.into());
        put(s, |shot| {
            shot.show = opens.is_ok();
            shot.area_opens = opens.unwrap_or(shot.area_opens);
        });
    })];
    if shown == "thumbnail" {
        rows.push(choice(
            ui,
            "Hide thumbnail",
            "",
            &set.thumbnail_hides,
            &[("soon", "After 6 seconds"), ("click_outside", "When clicking elsewhere"), ("never", "Manually")],
            |s, v| s.thumbnail_hides = v,
        ));
    }
    rows.push(place(ui, "Copy to clipboard", set.copy, |s, on| s.copy = on));
    rows.push(place(ui, "Save to folder", set.save, |s, on| s.save = on));
    if set.save {
        let folder = set.folder();
        let name = folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().to_string();
        rows.push(ui.row(
            "Save location",
            &folder.to_string_lossy(),
            ui.button(&format!("{name}…"), |s, tx| {
                let options = rune::FileDialogOptions::new();
                let options = rune::FileDialogOptions { directory: Some(s.settings.shot.folder()), ..options };
                tx.open_folder(options, |s: &mut Window, answer, _| match answer {
                    Ok(Some(path)) => change(s, |shot| shot.folder = path.to_string_lossy().to_string()),
                    Ok(None) => {}
                    Err(e) => s.message = Some(format!("Couldn't open the folder list: {e}")),
                });
            }),
        ));
    }
    rows
}

fn kept(ui: &mut Ui) -> Vec<El> {
    let on = ui.s.settings.shot.history;
    let about = "Keeps the last 50 on this Mac so you can edit them again. The original picture stays under any blur.";
    let clear = ui.button_as("Clear Screenshot History…", ButtonVariant::Ghost, |s, _| {
        s.confirm = Some(Confirm {
            title: "Clear screenshot history?".into(),
            body: "Files you saved to a folder stay. You can't undo this.".into(),
            action: "Clear",
            run: std::rc::Rc::new(|s| {
                let result = history::folder(&s.app).and_then(|folder| history::clear(&folder));
                s.shots = Default::default();
                s.done(result.map_err(|e| e.to_string()));
            }),
        });
    });
    vec![
        toggle(ui, "Keep screenshot history", about, on, |s, on| s.history = on),
        row().w_full().px(6.0).py(6.0).child(clear),
    ]
}

fn shortcuts(ui: &mut Ui) -> Vec<El> {
    let mut rows = Vec::new();
    for (kind, list) in shortcut_groups() {
        let title = rune::text(kind).font(ui.k.ty.small_medium).color(ui.k.c.text_muted);
        rows.push(row().w_full().px(14.0).pt(10.0).pb(6.0).child(title));
        // The page's header already has the shortcut for an area.
        for (id, title, about) in list.iter().filter(|(id, ..)| *id != "screenshot") {
            rows.push(ui.shortcut(id, title, about));
        }
    }
    rows
}

fn files(ui: &mut Ui) -> Vec<El> {
    let set = ui.s.settings.shot.clone();
    let about = crate::shot::About { app: "Safari".into(), title: "Apple".into() };
    let example = format!(
        "Example: {}.png. %Y %m %d is the date, %H %M %S the time, %n the app, %t the window, %Q a short code.",
        crate::shot::file_name(&set.name, chrono::Local::now(), &about)
    );
    vec![
        words(ui, "File name", &example, &set.name, crate::shot::DEFAULT_NAME, |s, v| {
            s.name = if v.is_empty() { crate::shot::DEFAULT_NAME.to_string() } else { v };
        }),
        choice(
            ui,
            "File format",
            "",
            &set.format,
            &[("png", "PNG"), ("auto", "PNG, or JPEG for photos")],
            |s, v| s.format = v,
        ),
        toggle(ui, "Save Retina screenshots at 1×", "Smaller files, less sharp.", set.plain_size, |s, on| s.plain_size = on),
    ]
}

fn taking(ui: &mut Ui) -> Vec<El> {
    let set = ui.s.settings.shot.clone();
    let mut rows = vec![choice(
        ui,
        "Window background",
        "",
        &set.window_background,
        &[("wallpaper", "Wallpaper"), ("transparent", "Transparent"), ("solid", "One colour"), ("trimmed", "Window only")],
        |s, v| s.window_background = v,
    )];
    if stored(&set.window_background) == "solid" {
        let color = |typed: &str| {
            let typed = typed.trim_start_matches('#');
            let fits = typed.len() == 6 && typed.chars().all(|c| c.is_ascii_hexdigit());
            (!fits).then_some("Use six letters and digits, such as FFFFFF.")
        };
        rows.push(ui.words("Background colour", "", &set.window_color, "FFFFFF", color, |s, v| {
            change(s, |shot| shot.window_color = v.trim_start_matches('#').to_uppercase());
        }));
    }
    rows.push(toggle(ui, "Show magnifier while selecting", "", set.lens, |s, on| s.lens = on));
    rows.push(ui.slider(
        "Scrolling speed",
        "Slow is safer on pages that load as you go.",
        f32::from(set.scroll_speed),
        1.0..=3.0,
        1.0,
        ["Slow", "Medium", "Fast"][usize::from(set.scroll_speed.clamp(1, 3)) - 1].into(),
        |s, v| change(s, |shot| shot.scroll_speed = v as u8),
    ));
    rows.push(ui.slider(
        "Maximum height",
        "",
        set.scroll_max as f32,
        5_000.0..=60_000.0,
        5_000.0,
        format!("{} px", set.scroll_max),
        |s, v| change(s, |shot| shot.scroll_max = v as u32),
    ));
    rows
}

fn reading(ui: &mut Ui) -> Vec<El> {
    let on = ui.s.settings.shot.join_lines;
    vec![toggle(ui, "Join wrapped lines", "Puts sentences that a column broke back together.", on, |s, on| s.join_lines = on)]
}

fn measuring(ui: &mut Ui) -> Vec<El> {
    let set = ui.s.settings.shot.clone();
    let units = vec![("points".to_string(), "Points".to_string()), ("pixels".to_string(), "Pixels".to_string())];
    vec![
        choice(
            ui,
            "Colour format",
            "",
            &set.color_format,
            &[("hex", "#FF8000"), ("plain", "FF8000"), ("rgb", "RGB"), ("hsl", "HSL"), ("oklch", "OKLCH")],
            |s, v| s.color_format = v,
        ),
        choice(ui, "Contrast method", "", &set.contrast, &[("wcag", "WCAG 2"), ("apca", "APCA")], |s, v| s.contrast = v),
        ui.choice_with("Measurement units", "", if set.pixels { "pixels" } else { "points" }, units, |s, id| {
            let pixels = id == "pixels";
            change(s, |shot| shot.pixels = pixels);
        }),
    ]
}
