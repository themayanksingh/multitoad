//! What each job still needs. Nothing here blocks another job.

use std::time::Duration;

use rune::privacy::{self, Permission, PermissionStatus};
use rune::{icon, row, text, El};
use rune_kit::ButtonVariant;

use super::window::{Ui, Window};
use super::{keys, models, theme};
use crate::commands;

const GRANTED: PermissionStatus = PermissionStatus::Granted;

/// What macOS allows now.
pub struct Allowed {
    pub microphone: PermissionStatus,
    pub accessibility: PermissionStatus,
    pub screen: PermissionStatus,
}

impl Allowed {
    pub fn now() -> Self {
        let status = |which| if cfg!(target_os = "macos") { privacy::status(which) } else { GRANTED };
        Self {
            microphone: status(Permission::Microphone),
            accessibility: status(Permission::Accessibility),
            screen: status(Permission::ScreenRecording),
        }
    }

    fn all(&self) -> bool {
        [self.microphone, self.accessibility, self.screen].iter().all(|status| *status == GRANTED)
    }

    fn status(&self, which: Permission) -> PermissionStatus {
        match which {
            Permission::Microphone => self.microphone,
            Permission::Accessibility => self.accessibility,
            _ => self.screen,
        }
    }
}

pub fn has_model(s: &Window) -> bool {
    let chosen = &s.settings.selected_model;
    // The list comes a moment later; until then the choice is believed.
    !chosen.is_empty() && (s.models.is_empty() || s.models.iter().any(|m| m.is_downloaded && m.id == *chosen))
}

pub fn talk_ready(s: &Window) -> bool {
    s.allowed.microphone == GRANTED && s.allowed.accessibility == GRANTED && has_model(s)
}

/// The provider the text tools use.
pub fn fix_provider(s: &Window) -> Option<&str> {
    s.settings.rewrite_tools.first().map(|tool| tool.provider_id.as_str())
}

pub fn fix_ready(s: &Window) -> bool {
    s.allowed.accessibility == GRANTED
        && fix_provider(s).is_some_and(|provider| provider == "custom" || keys::has_key(s, provider))
}

pub fn shots_ready(s: &Window) -> bool {
    s.allowed.screen == GRANTED
}

/// Starts the shortcuts. Whether the window should show: on the first launch, and when a Mac
/// that had Talk working no longer lets it type.
pub fn start(s: &mut Window) -> bool {
    s.allowed = Allowed::now();
    if s.settings.spoken_languages.is_empty() {
        let (languages, _) = crate::system_languages::onboarding_suggestion();
        let result = crate::shortcut::change_spoken_languages_setting(s.app.clone(), languages);
        s.done(result);
    }
    let mut result = commands::initialize_shortcuts(s.app.clone());
    if s.allowed.accessibility == GRANTED {
        result = result.and_then(|()| commands::initialize_enigo(s.app.clone()));
    }
    s.done(result);
    s.setting_up = !talk_ready(s);
    let first = !s.settings.onboarding_completed;
    if first {
        let result = commands::complete_onboarding(s.app.clone());
        s.done(result);
    }
    watch(s);
    first || (!s.settings.selected_model.is_empty() && s.allowed.accessibility != GRANTED)
}

/// macOS doesn't say when a permission is given, so this looks every second.
fn watch(s: &Window) {
    if s.allowed.all() {
        return;
    }
    s.task(
        |_| async { tokio::time::sleep(Duration::from_secs(1)).await },
        |s, ()| {
            let could_type = s.allowed.accessibility == GRANTED;
            s.allowed = Allowed::now();
            if !could_type && s.allowed.accessibility == GRANTED {
                crate::shortcut::accessibility_allowed(&s.app);
                let result = commands::initialize_enigo(s.app.clone());
                s.done(result);
            }
            watch(s);
        },
    );
}

/// The first press asks. After that macOS only takes it in System Settings.
fn ask(s: &mut Window, which: Permission) {
    // Only the microphone tells "not asked yet" from "refused".
    let first = s.asked.insert(which) && (which != Permission::Microphone || s.allowed.microphone == PermissionStatus::NotDetermined);
    if first {
        privacy::request(which, |_| {});
    } else if let Err(error) = privacy::open_privacy_settings(which) {
        s.message = Some(error.to_string());
    }
}

/// The row that asks for a permission, or says it is given.
pub fn permission(ui: &Ui, title: &str, about: &str, which: Permission) -> El {
    let c = &ui.k.c;
    let status = ui.s.allowed.status(which);
    if status == GRANTED {
        let done = row()
            .gap(5.0)
            .center_y()
            .role("status")
            .child(icon(&theme::CHECK, 15.0).color(c.bg_accent))
            .child(text("Allowed").font(ui.k.ty.ui).color(c.text_muted));
        return ui.row(title, "", done);
    }
    let refused = ui.s.asked.contains(&which)
        || (which == Permission::Microphone && status != PermissionStatus::NotDetermined);
    let label = if refused { "Open System Settings" } else { "Allow" };
    ui.row(title, about, ui.button_as(label, ButtonVariant::Contrast, move |s, _| ask(s, which)))
}

pub fn accessibility(ui: &Ui) -> El {
    permission(
        ui,
        "Allow Accessibility access",
        "Multitoad needs Accessibility access to read selected text and type into other apps.",
        Permission::Accessibility,
    )
}

/// What Talk still needs, or that it is ready. Nothing once that was seen.
pub fn talk(ui: &mut Ui) -> Option<El> {
    if talk_ready(ui.s) {
        if !ui.s.setting_up {
            return None;
        }
        let keys = ui.s.settings.bindings.get("transcribe").map(|b| super::window::shortcut_label(&b.current_binding));
        let how = format!(
            "Click where you want to type. Hold {}, speak, then release.",
            keys.filter(|keys| !keys.is_empty()).unwrap_or("your shortcut".into())
        );
        let done = ui.button("Done", |s, _| s.setting_up = false);
        return Some(ui.boxed(vec![ui.row("Talk is ready", &how, done)]));
    }
    let mut rows = vec![
        permission(
            ui,
            "Allow microphone access",
            "Multitoad needs your microphone to type what you say. Your voice stays on this Mac.",
            Permission::Microphone,
        ),
        accessibility(ui),
    ];
    if !has_model(ui.s) {
        rows.push(super::talk::languages(ui));
        rows.extend(models::first_choice(ui));
    }
    Some(ui.group("Set up Talk", rows))
}
