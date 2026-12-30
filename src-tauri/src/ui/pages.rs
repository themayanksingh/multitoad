//! General, Advanced and About.

use rune::{col, el, row, text, El};
use rune_kit::ButtonVariant;

use super::setup;
use super::window::{stored, Page, Ui};
use crate::settings::KeyboardImplementation;
use crate::{commands, shortcut};

/// A job: its shortcut, or the way to finish setting it up.
fn job(ui: &Ui, id: &'static str, title: &str, page: Page, ready: bool) -> El {
    let set_up = (!ready).then(|| ui.button_as("Set Up", ButtonVariant::Contrast, move |s, _| s.go(page)));
    let line = ui.row(title, "", row().gap(8.0).center_y().children(set_up).child(ui.keys(id, title)));
    ui.with_trouble(id, line)
}

pub fn general(ui: &mut Ui) -> El {
    let set = &ui.s.settings;
    let jobs = vec![
        job(ui, "transcribe", "Talk", Page::Talk, setup::talk_ready(ui.s)),
        job(ui, "rewrite", "Fix Text", Page::FixText, setup::fix_ready(ui.s)),
        #[cfg(target_os = "macos")]
        job(ui, "screenshot", "Screenshot", Page::Screenshots, setup::shots_ready(ui.s)),
    ];
    let app = vec![
        ui.toggle("Open at login", "", set.autostart_enabled, shortcut::change_autostart_setting),
        ui.toggle_with("Show settings at launch", "", !set.start_hidden, |s| {
            let result = shortcut::change_start_hidden_setting(s.app.clone(), !s.settings.start_hidden);
            s.done(result);
        }),
        ui.toggle(
            "Show menu bar icon",
            if set.show_tray_icon { "" } else { "Multitoad stays in the Dock." },
            set.show_tray_icon,
            shortcut::change_show_tray_icon_setting,
        ),
        ui.choice(
            "Appearance",
            "",
            &set.theme,
            &[("system", "System"), ("light", "Light"), ("dark", "Dark")],
            shortcut::change_theme_setting,
        ),
    ];
    col()
        .w_full()
        .gap(22.0)
        .child(ui.header("General", "", None))
        .child(ui.group("Shortcuts", jobs))
        .child(ui.group("App", app))
}

/// What helps to find out why something doesn't work.
pub fn advanced(ui: &mut Ui) -> El {
    let s = ui.s;
    let set = &s.settings;
    let mut rows = Vec::new();
    if set.keyboard_implementation == KeyboardImplementation::HandyKeys {
        rows.push(ui.row(
            "Test shortcuts",
            "Counts key presses for 10 seconds. It never records which keys.",
            ui.button("Start", |s, _| {
                s.diagnostic = Some("Press your shortcut a few times…".to_string());
                s.task(
                    |_| crate::secure_input::run_keyboard_diagnostic(Some(10)),
                    |s, result| {
                        s.diagnostic = Some(match result {
                            Err(error) => format!("The check failed: {error}"),
                            Ok(seen) if seen.secure_input_enabled => format!(
                                "Secure Input is on ({}), so shortcuts can't work.",
                                seen.culprit_name.as_deref().unwrap_or("unknown app")
                            ),
                            Ok(seen) if seen.key_down > 0 => {
                                format!("Working: {} key presses reached Multitoad.", seen.key_down)
                            }
                            Ok(seen) if seen.flags_changed > 0 => {
                                "Only Ctrl, Option, Cmd or Shift arrived. Another app may be blocking the other keys.".to_string()
                            }
                            Ok(_) => "No key presses arrived.".to_string(),
                        });
                    },
                );
            }),
        ));
        if let Some(result) = &s.diagnostic {
            rows.push(el().w_full().padding(14.0).child(ui.note(result.clone())));
        }
    }
    rows.push(ui.choice_with(
        "Log level",
        "",
        &stored(&set.log_level),
        [("error", "Errors"), ("warn", "Warnings"), ("info", "Normal"), ("debug", "Detailed"), ("trace", "Everything")]
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .to_vec(),
        |s, id| {
            if let Ok(level) = serde_json::from_value(id.into()) {
                let result = commands::set_log_level(s.app.clone(), level);
                s.done(result);
            }
        },
    ));
    rows.push(ui.row(
        "Logs",
        "",
        ui.button("Open Logs", |s, _| {
            let result = commands::open_log_dir(s.app.clone());
            s.done(result);
        }),
    ));
    col().w_full().gap(22.0).child(ui.header("Advanced", "", None)).child(ui.group("Diagnostics", rows))
}

const CODE: &str = "https://github.com/themayanksingh/multitoad";

pub fn about(ui: &mut Ui) -> El {
    let quiet = |words: &'static str| text(words).font(ui.k.ty.ui).color(ui.k.c.text_muted);
    let page = |label: &str, address: &'static str| {
        ui.button(label, move |s, tx| {
            if tx.open_url(address).is_err() {
                s.message = Some("Couldn't open the web page.".into());
            }
        })
    };
    let notices = ui.button("Open", |s, _| {
        let result = s
            .app
            .path()
            .resolve("THIRD_PARTY_NOTICES.html", crate::host::BaseDirectory::Resource)
            .and_then(crate::host::open);
        s.done(result.map_err(|_| "Couldn't open the notices.".to_string()));
    });
    let rows = vec![
        ui.row("Version", "", quiet(env!("CARGO_PKG_VERSION"))),
        ui.row("Created by", "", quiet("Mayank Singh")),
        ui.row("Source code", "Free and open source, under the MIT licence.", page("View on GitHub", CODE)),
        ui.row("Privacy", "What stays on this Mac, and what is sent when you choose it.", page("Read", concat!("https://github.com/themayanksingh/multitoad", "/blob/main/PRIVACY.md"))),
        ui.row("Open source licences", "The software and speech models Multitoad uses, with their notices.", notices),
    ];
    col().w_full().gap(22.0).child(ui.header("About", "", None)).child(ui.group("Multitoad", rows))
}
