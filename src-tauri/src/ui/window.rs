//! The settings window: its state, frame, and the pieces every page uses.

use std::collections::{HashMap, HashSet};
use std::future::Future;

use rune::{col, el, icon, row, text, Cx, El, Icon, TextEdit, Tx};
use rune_kit::shell::{Sidebar, SidebarRow, SidebarSection};
use rune_kit::{
    Button, ButtonVariant, Combobox, ComboboxOption, ComboboxState, ControlSize, Dialog,
    IconButton, IconButtonVariant, Kit, Select, SelectAppearance, SelectOption, SelectState, Slider, Switch,
    TextInput,
};
use serde::Serialize;
use serde_json::Value;

use super::theme;
use crate::commands::audio::AudioDevice;
use crate::host::AppHandle;
use crate::managers::history::HistoryEntry;
use crate::managers::model::{DownloadProgress, ModelInfo};
use crate::managers::transcription::AvailableAccelerators;
use crate::managers::transcription_jobs::TranscriptionJobStatus;
use crate::notices::{Notice, NoticeCode, NoticeLevel};
use crate::secure_input::SecureInputStatus;
use crate::settings::{self, AppSettings};
use crate::shortcut;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Talk,
    FixText,
    #[cfg(target_os = "macos")]
    Screenshots,
    History,
    Advanced,
    About,
}

/// A question to answer before something can't be undone.
pub struct Confirm {
    pub title: String,
    pub body: String,
    pub action: &'static str,
    pub run: std::rc::Rc<dyn Fn(&mut Window)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum KeyState {
    /// Which check this is, so the answer to an older one is ignored.
    Checking(u64),
    Works,
    Refused(String),
}

pub struct Window {
    pub app: AppHandle,
    pub handle: Option<rune::AppHandle<Window>>,
    pub settings: AppSettings,
    pub page: Page,
    pub allowed: super::setup::Allowed,
    /// Permissions macOS was asked for since the launch.
    pub asked: HashSet<rune::privacy::Permission>,
    /// Talk wasn't ready at launch, so its page says when it is.
    pub setting_up: bool,
    pub menus: HashMap<String, SelectState>,
    pub searches: HashMap<String, ComboboxState>,
    pub edits: HashMap<String, TextEdit>,
    pub capture: Option<Capture>,
    pub confirm: Option<Confirm>,
    pub message: Option<String>,
    pub notices: Vec<Notice>,
    pub secure_input: Option<SecureInputStatus>,
    /// `None` until the devices were looked up.
    pub microphones: Option<Vec<AudioDevice>>,
    pub outputs: Vec<AudioDevice>,
    pub channels: u16,
    pub accelerators: Option<AvailableAccelerators>,
    pub models: Vec<ModelInfo>,
    pub models_failed: bool,
    pub all_models: bool,
    pub downloads: HashMap<String, DownloadProgress>,
    pub model_loading: bool,
    pub history: Option<Vec<HistoryEntry>>,
    pub history_more: bool,
    pub jobs: HashMap<i64, TranscriptionJobStatus>,
    pub playing: Option<super::history::Playing>,
    pub reading_file: bool,
    pub ai_models: HashMap<String, Result<Vec<String>, String>>,
    pub loading_models: HashSet<String>,
    /// What each provider said about its key since the launch.
    pub keys: HashMap<String, KeyState>,
    pub checks: u64,
    /// Keys being typed over a saved one, and keys on their way to the Keychain.
    pub changing: HashSet<String>,
    pub saving: HashSet<String>,
    /// Why a text field can't be saved as it is.
    pub invalid: HashMap<&'static str, &'static str>,
    /// Lists that start short and were opened.
    pub more: HashSet<&'static str>,
    pub tool: Option<String>,
    pub diagnostic: Option<String>,
    #[cfg(target_os = "macos")]
    pub shots: super::history::Kept,
}

impl Window {
    pub fn new(app: AppHandle) -> Self {
        Self {
            settings: settings::get_settings(&app),
            app,
            handle: None,
            page: Page::General,
            allowed: super::setup::Allowed::now(),
            asked: HashSet::new(),
            setting_up: false,
            menus: HashMap::new(),
            searches: HashMap::new(),
            edits: HashMap::new(),
            capture: None,
            confirm: None,
            message: None,
            notices: Vec::new(),
            secure_input: None,
            microphones: None,
            outputs: Vec::new(),
            channels: 1,
            accelerators: None,
            models: Vec::new(),
            models_failed: false,
            all_models: false,
            downloads: HashMap::new(),
            model_loading: false,
            history: None,
            history_more: false,
            jobs: HashMap::new(),
            playing: None,
            reading_file: false,
            ai_models: HashMap::new(),
            loading_models: HashSet::new(),
            keys: HashMap::new(),
            checks: 0,
            changing: HashSet::new(),
            saving: HashSet::new(),
            invalid: HashMap::new(),
            more: HashSet::new(),
            tool: None,
            diagnostic: None,
            #[cfg(target_os = "macos")]
            shots: Default::default(),
        }
    }

    pub fn refresh(&mut self) {
        self.settings = settings::get_settings(&self.app);
    }

    /// Shows what went wrong, if anything did, and the settings as saved.
    pub fn done<T>(&mut self, result: Result<T, String>) {
        self.message = result.err().inspect(|error| log::error!("{error}"));
        self.refresh();
    }

    /// Runs `work` in the background, then `then` with its answer.
    pub fn task<F, T>(
        &self,
        work: impl FnOnce(AppHandle) -> F,
        then: impl FnOnce(&mut Window, T) + Send + 'static,
    ) where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let future = work(self.app.clone());
        crate::host::async_runtime::spawn(async move {
            let value = future.await;
            handle.update(move |s, _| then(s, value));
        });
    }

    /// The text being typed in a field that starts out as `saved`.
    pub fn edit(&self, key: &str, saved: &str) -> TextEdit {
        self.edits
            .get(key)
            .cloned()
            .unwrap_or_else(|| TextEdit::new(saved))
    }

    pub fn go(&mut self, page: Page) {
        self.stop_capture();
        // What was being typed stays, so looking at another page never loses it.
        self.page = page;
        self.load_page();
    }

    /// Fetches what the page shows that isn't in the settings.
    pub fn load_page(&mut self) {
        match self.page {
            Page::Talk => {
                self.load_audio_devices();
                if self.accelerators.is_none() {
                    self.task(shortcut::get_available_accelerators, |s, found| s.accelerators = Some(found));
                }
            }
            Page::History => super::history::load(self),
            #[cfg(target_os = "macos")]
            Page::Screenshots => {}
            Page::General | Page::FixText | Page::Advanced | Page::About => {}
        }
    }

    pub fn load_audio_devices(&mut self) {
        use crate::commands::audio;
        let microphone = self
            .settings
            .selected_microphone
            .clone()
            .filter(|name| name != "Default")
            .unwrap_or_else(|| "default".to_string());
        self.task(
            |_| async move {
                (
                    audio::get_available_microphones().await.unwrap_or_default(),
                    audio::get_available_output_devices().await.unwrap_or_default(),
                    audio::get_microphone_channels(microphone).await.unwrap_or(1),
                )
            },
            |s, (microphones, outputs, channels)| {
                s.microphones = Some(microphones);
                s.outputs = outputs;
                s.channels = channels;
            },
        );
    }

    pub fn load_models(&mut self) {
        self.task(
            |app| async move { crate::commands::models::get_available_models(app.state()).await },
            |s, found| match found {
                Ok(models) => {
                    s.models_failed = false;
                    s.models = models;
                }
                Err(error) => {
                    log::error!("Couldn't load the speech models: {error}");
                    s.models_failed = true;
                }
            },
        );
    }

    /// Runs once the engine is up. Whether the window is needed for setup.
    pub fn start(&mut self) -> bool {
        self.load_models();
        self.on_event("notices-changed", &Value::Null);
        self.on_event("secure-input-changed", &Value::Null);
        let setup = super::setup::start(self);
        self.load_page();
        setup
    }

    /// Applies an engine event.
    pub fn on_event(&mut self, event: &str, payload: &Value) {
        fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Option<T> {
            serde_json::from_value(value.clone()).ok()
        }
        match event {
            "settings-changed" | "theme-changed" => self.refresh(),
            "settings-not-saved" => {
                self.message = payload.as_str().map(str::to_string);
                self.refresh();
            }
            "notices-changed" => {
                self.notices = crate::notices::get_active_notices(self.app.state());
            }
            "secure-input-changed" => {
                self.secure_input = Some(crate::secure_input::get_secure_input_status(
                    self.app.clone(),
                ));
            }
            "models-updated" | "model-deleted" => {
                self.load_models();
                self.refresh();
            }
            "model-state-changed" => {
                self.model_loading = payload["event_type"] == "loading_started";
                self.refresh();
            }
            "model-download-progress" => {
                if let Some(progress) = read::<DownloadProgress>(payload) {
                    self.downloads.insert(progress.model_id.clone(), progress);
                }
            }
            "model-download-complete" | "model-download-failed" | "model-download-cancelled" => {
                let id = payload
                    .as_str()
                    .or_else(|| payload["model_id"].as_str())
                    .unwrap_or_default();
                self.downloads.remove(id);
                self.load_models();
            }
            "history-update-payload" => {
                if let Some(update) = read(payload) {
                    super::history::on_update(self, update);
                }
            }
            "transcription-job" => {
                if let (Some(id), Some(status)) =
                    (payload["entry_id"].as_i64(), read(&payload["status"]))
                {
                    self.jobs.insert(id, status);
                }
            }
            "handy-keys-event" => {
                let Some(capture) = &mut self.capture else {
                    return;
                };
                if let Some(binding) = capture.on_key(payload) {
                    let id = capture.id.clone();
                    self.stop_capture();
                    let result = shortcut::change_binding(self.app.clone(), id, binding.clone());
                    self.done(result.and_then(|answer| match answer.success {
                        true => Ok(()),
                        false => Err(format!(
                            "{} can't be used. Another app may be using it. Choose another shortcut.",
                            shortcut_label(&binding)
                        )),
                    }));
                }
            }
            _ => {}
        }
    }

    pub fn start_capture(&mut self, id: &str) {
        self.stop_capture();
        if shortcut::standing_in() {
            self.message = Some("Allow Accessibility access first, so Multitoad can see the keys you press.".to_string());
            return;
        }
        // Only this one can record keys such as "left Ctrl".
        if self.settings.keyboard_implementation != settings::KeyboardImplementation::HandyKeys {
            let changed = shortcut::change_keyboard_implementation_setting(
                self.app.clone(),
                "handy_keys".to_string(),
            );
            self.done(changed);
        }
        match shortcut::handy_keys::start_handy_keys_recording(self.app.clone(), id.to_string()) {
            Ok(()) => self.capture = Some(Capture::new(id)),
            Err(error) if error.contains("secure-input-active") => {
                self.message = Some("macOS Secure Input is blocking key presses. Close the password field or app that uses it, then try again.".to_string());
            }
            Err(error) => self.message = Some(error),
        }
    }

    /// Does `then` once a name and instructions being edited may be dropped: at once when nothing
    /// was typed, and otherwise after asking.
    pub fn leave_form(&mut self, key: &str, name: &str, body: &str, then: impl Fn(&mut Window) + 'static) {
        let keys = [format!("{key}-name"), format!("{key}-body")];
        let typed = keys.iter().zip([name, body]).any(|(key, was)| self.edits.get(key).is_some_and(|edit| edit.text != was));
        let go = move |s: &mut Window| {
            for key in &keys {
                s.edits.remove(key);
            }
            then(s);
        };
        if !typed {
            return go(self);
        }
        self.confirm = Some(Confirm {
            title: "Discard your changes?".into(),
            body: "What you typed isn't saved.".into(),
            action: "Discard",
            run: std::rc::Rc::new(go),
        });
    }

    pub fn stop_capture(&mut self) {
        if self.capture.take().is_some() {
            let _ = shortcut::handy_keys::stop_handy_keys_recording(self.app.clone());
        }
    }
}

/// Listens for the keys of a new shortcut.
pub struct Capture {
    pub id: String,
    /// The keys held so far, as they're shown.
    pub keys: String,
    keyed: String,
    modifiers: String,
}

impl Capture {
    fn new(id: &str) -> Self {
        Self {
            id: id.to_string(),
            keys: String::new(),
            keyed: String::new(),
            modifiers: String::new(),
        }
    }

    /// The finished shortcut, once its keys are let go. Modifiers alone only
    /// count when no other key was pressed with them.
    fn on_key(&mut self, event: &Value) -> Option<String> {
        let keys = event["hotkey_string"].as_str().unwrap_or_default();
        let has_key = event["key"].is_string();
        if event["is_key_down"] == true {
            if keys.is_empty() {
                return None;
            }
            if has_key {
                self.keyed = keys.to_string();
            } else {
                self.modifiers = keys.to_string();
            }
            self.keys = keys.to_string();
            return None;
        }
        let none_held = event["modifiers"].as_array().is_none_or(Vec::is_empty);
        let finished = if has_key {
            if self.keyed.is_empty() {
                keys.to_string()
            } else {
                self.keyed.clone()
            }
        } else if none_held && self.keyed.is_empty() {
            self.modifiers.clone()
        } else {
            return None;
        };
        (!finished.is_empty()).then_some(finished)
    }
}

/// `ctrl_left+space` as people read it.
pub fn shortcut_label(binding: &str) -> String {
    let mac = cfg!(target_os = "macos");
    binding
        .split('+')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (side, name) = match part.rsplit_once('_') {
                Some((name, "left")) => ("Left ", name),
                Some((name, "right")) => ("Right ", name),
                _ => ("", part),
            };
            let name = match name {
                "ctrl" | "control" => "Ctrl".to_string(),
                "alt" | "option" | "opt" if mac => "Option".to_string(),
                "cmd" | "command" | "super" | "meta" if mac => "Cmd".to_string(),
                "escape" | "esc" => "Esc".to_string(),
                _ => {
                    let mut letters = name.replace('_', " ").chars().collect::<Vec<_>>();
                    if let Some(first) = letters.first_mut() {
                        first.make_ascii_uppercase();
                    }
                    letters.into_iter().collect()
                }
            };
            format!("{side}{name}")
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// How a setting is written in the settings file, to match it to its option.
pub fn stored(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(text)) => text,
        Ok(value) => value.to_string(),
        Err(_) => String::new(),
    }
}

type Setter<T> = fn(AppHandle, T) -> Result<(), String>;

/// What a page draws with: the theme, and the layer for menus and dialogs.
pub struct Ui<'a> {
    pub s: &'a Window,
    pub k: &'static Kit,
    pub dark: bool,
    pub layer: Vec<El>,
}

impl Ui<'_> {
    pub fn group(&self, title: &str, rows: Vec<El>) -> El {
        let c = &self.k.c;
        col()
            .w_full()
            .gap(8.0)
            .child(
                text(title)
                    .role("heading")
                    .font(self.k.ty.small_medium)
                    .color(c.text_muted)
                    .px(4.0),
            )
            .child(self.boxed(rows))
    }

    /// Rows in one frame, with a line between them.
    pub fn boxed(&self, rows: Vec<El>) -> El {
        let c = &self.k.c;
        let last = rows.len().saturating_sub(1);
        col()
            .w_full()
            .radius(10.0)
            .fill(c.layer_01)
            .border(1.0, c.border_muted)
            .children(rows.into_iter().enumerate().map(|(index, item)| {
                let line = if index == last { 0.0 } else { 1.0 };
                el().w_full().border_sides([0.0, 0.0, line, 0.0], c.border_muted).child(item)
            }))
    }

    /// The page's name and what its shortcut does.
    pub fn header(&self, title: &str, about: &str, right: Option<El>) -> El {
        let c = &self.k.c;
        let name = text(title).role("heading").font(rune::TextStyle::new(20.0, 600.0)).color(c.text_base);
        let top = row().w_full().gap(16.0).center_y().child(name.grow(1.0).shrink()).children(right);
        let page = col().w_full().gap(6.0).px(4.0).child(top);
        if about.is_empty() { page } else { page.child(self.note(about)) }
    }

    /// Settings few people need. They open right under the line that was pressed, and are only
    /// built then.
    pub fn disclosure(&mut self, id: &'static str, title: &str, rows: impl FnOnce(&mut Self) -> Vec<El>) -> El {
        let c = self.k.c.clone();
        let open = self.s.more.contains(id);
        let line = row()
            .key(format!("more-{id}"))
            .role("button")
            .label(title)
            .expanded(open)
            .focusable(true)
            .h(32.0)
            .px(4.0)
            .gap(6.0)
            .center_y()
            .radius(7.0)
            .hover(c.hover)
            .on_press(move |s: &mut Window| {
                if !s.more.remove(id) {
                    s.more.insert(id);
                }
            })
            .child(icon(if open { &theme::OPENED } else { &theme::CHEVRON }, 14.0).color(c.text_muted))
            .child(text(title).font(self.k.ty.ui_medium).color(c.text_base));
        let part = col().w_full().gap(6.0).child(line);
        if open {
            let rows = rows(self);
            part.child(self.boxed(rows))
        } else {
            part
        }
    }

    pub fn row(&self, title: &str, about: &str, control: El) -> El {
        let c = &self.k.c;
        let mut name = col()
            .grow(1.0)
            .shrink()
            .gap(2.0)
            .child(text(title).font(self.k.ty.ui).color(c.text_base).wrap());
        if !about.is_empty() {
            name = name.child(self.note(about));
        }
        row()
            .w_full()
            .min_h(44.0)
            .px(14.0)
            .py(7.0)
            .gap(16.0)
            .center_y()
            .child(name)
            .child(control)
    }

    /// A row whose control needs the whole width, under its title.
    pub fn tall_row(&self, title: &str, about: &str, control: El) -> El {
        col()
            .w_full()
            .child(self.row(title, about, el()))
            .child(el().w_full().px(14.0).pb(12.0).pt(2.0).child(control))
    }

    pub fn toggle(&self, title: &str, about: &str, on: bool, set: Setter<bool>) -> El {
        self.toggle_with(title, about, on, move |s| {
            let result = set(s.app.clone(), !on);
            s.done(result);
        })
    }

    pub fn toggle_with(
        &self,
        title: &str,
        about: &str,
        on: bool,
        change: impl Fn(&mut Window) + 'static,
    ) -> El {
        let switch = Switch::new(on)
            .key(format!("switch-{title}"))
            .label(title)
            .hide_label()
            .on_toggle(change)
            .build(self.k);
        self.row(title, about, switch)
    }

    pub fn choice(
        &mut self,
        title: &str,
        about: &str,
        value: &impl Serialize,
        options: &[(&str, &str)],
        set: Setter<String>,
    ) -> El {
        let options = options
            .iter()
            .map(|(id, label)| (id.to_string(), label.to_string()))
            .collect();
        self.choice_with(title, about, &stored(value), options, move |s, id| {
            let result = set(s.app.clone(), id.to_string());
            s.done(result);
        })
    }

    pub fn choice_with(
        &mut self,
        title: &str,
        about: &str,
        current: &str,
        options: Vec<(String, String)>,
        change: impl Fn(&mut Window, &str) + Clone + 'static,
    ) -> El {
        let menu = self.menu(title, current, options, change);
        self.row(title, about, menu)
    }

    pub fn menu(
        &mut self,
        key: &str,
        current: &str,
        options: Vec<(String, String)>,
        change: impl Fn(&mut Window, &str) + Clone + 'static,
    ) -> El {
        let closed = SelectState::default();
        let state = self.s.menus.get(key).unwrap_or(&closed);
        let owned = key.to_string();
        Select::options(
            format!("menu-{key}"),
            options
                .into_iter()
                .map(|(id, label)| SelectOption::new(id, label)),
        )
        .appearance(SelectAppearance::Field)
        .label(key)
        .width(210.0)
        .current(Some(current))
        .open_state(state, move |s: &mut Window| {
            s.menus.entry(owned.clone()).or_default()
        })
        .on_choose(move |s: &mut Window, id: &str, _| change(s, id))
        .build(self.k, &mut self.layer)
    }

    /// A list with a search field, for many options.
    pub fn search(
        &mut self,
        key: &str,
        current: Option<&str>,
        placeholder: &str,
        options: &[ComboboxOption],
        change: impl Fn(&mut Window, &str) + Clone + 'static,
    ) -> El {
        let closed = ComboboxState::default();
        let state = self.s.searches.get(key).unwrap_or(&closed);
        let owned = key.to_string();
        Combobox::new(
            format!("search-{key}"),
            state,
            options,
            move |s: &mut Window| s.searches.entry(owned.clone()).or_default(),
        )
        .label(key)
        .placeholder(placeholder)
        .search_placeholder("Search...")
        .empty_message("Nothing found")
        .width(210.0)
        .current(current)
        .on_choose(move |s, id, _| change(s, id))
        .build(self.k, &mut self.layer)
    }

    pub fn slider(
        &self,
        title: &str,
        about: &str,
        value: f32,
        range: std::ops::RangeInclusive<f32>,
        step: f32,
        shown: String,
        change: impl Fn(&mut Window, f32) + 'static,
    ) -> El {
        let slider = Slider::new(format!("slider-{title}"), value)
            .range(range)
            .step(step)
            .label(title)
            .hide_label()
            .width(150.0)
            .value_text(shown.clone())
            .on_change(move |s: &mut Window, value, _| change(s, value))
            .build(self.k);
        let control = row().gap(10.0).center_y().child(slider).child(
            row().w(56.0).justify_end().child(
                text(shown)
                    .font(self.k.ty.small)
                    .color(self.k.c.text_muted),
            ),
        );
        self.row(title, about, control)
    }

    pub fn field(&self, key: &str, saved: &str, label: &str, width: Option<f32>) -> TextInput {
        let edit = self.s.edit(key, saved);
        let (owned, start) = (key.to_string(), saved.to_string());
        TextInput::new(&edit)
            .label(label)
            .width(width)
            .on_edit(move |s: &mut Window| {
                s.edits
                    .entry(owned.clone())
                    .or_insert_with(|| TextEdit::new(start.clone()))
            })
    }

    /// A text setting. Return, or leaving the field, saves it; `check` says why it can't be.
    pub fn words(
        &self,
        title: &'static str,
        about: &str,
        now: &str,
        empty: &str,
        check: fn(&str) -> Option<&'static str>,
        set: impl Fn(&mut Window, String) + 'static,
    ) -> El {
        let set = std::rc::Rc::new(set);
        let save = move |s: &mut Window, was: &str| {
            let Some(typed) = s.edits.get(title).map(|edit| edit.text.trim().to_string()) else { return };
            s.invalid.remove(title);
            if typed != was {
                if let Some(why) = check(&typed) {
                    s.invalid.insert(title, why);
                    return;
                }
                set(s, typed);
            }
            s.edits.remove(title);
        };
        let (was, before, leave) = (now.to_string(), now.to_string(), save.clone());
        let field = self
            .field(title, now, title, Some(210.0))
            .placeholder(empty)
            .on_action(move |s: &mut Window, _| save(s, &was))
            .build(self.k);
        let field = el().child(field).on_focus_within_change(move |s: &mut Window, inside, _| {
            if !inside {
                leave(s, &before);
            }
        });
        let line = self.row(title, about, field);
        let Some(why) = self.s.invalid.get(title) else { return line };
        let why = self.note(*why).color(theme::error(self.dark)).role("alert");
        col().w_full().child(line).child(el().w_full().px(14.0).pb(10.0).child(why))
    }

    pub fn button(&self, label: &str, press: impl Fn(&mut Window, &mut Tx) + 'static) -> El {
        self.button_as(label, ButtonVariant::Neutral, press)
    }

    pub fn button_as(
        &self,
        label: &str,
        variant: ButtonVariant,
        press: impl Fn(&mut Window, &mut Tx) + 'static,
    ) -> El {
        Button::new(label)
            .variant(variant)
            .control_size(ControlSize::Regular)
            .on_press(press)
            .build(self.k)
    }

    pub fn icon_button(
        &self,
        glyph: &'static Icon,
        help: &str,
        press: impl Fn(&mut Window, &mut Tx) + 'static,
    ) -> El {
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .help(help)
            .on_press(press)
            .build(self.k)
    }

    pub fn note(&self, words: impl Into<String>) -> El {
        text(words.into())
            .font(self.k.ty.small)
            .color(self.k.c.text_muted)
            .wrap()
            .w_full()
    }

    pub fn shortcut(&self, id: &'static str, title: &str, about: &str) -> El {
        let line = self.row(title, about, self.keys(id, title));
        self.with_trouble(id, line)
    }

    /// `line`, and under it why the shortcut `id` doesn't work, if it doesn't.
    pub fn with_trouble(&self, id: &str, line: El) -> El {
        let keys = self.s.settings.bindings.get(id).map(|b| b.current_binding.clone()).unwrap_or_default();
        // Without Accessibility access the page already says what to do.
        if keys.is_empty() || shortcut::standing_in() || !shortcut::is_unavailable(id) {
            return line;
        }
        let why = format!(
            "Shortcut unavailable. Another app may be using {}. Quit that app or choose another shortcut.",
            shortcut_label(&keys)
        );
        let why = row()
            .w_full()
            .px(14.0)
            .pb(10.0)
            .gap(6.0)
            .role("status")
            .child(icon(&theme::NOTICE, 14.0).color(theme::warning(self.dark)))
            .child(self.note(why).grow(1.0).shrink());
        col().w_full().child(line).child(why)
    }

    /// Shows a shortcut; pressing it records a new one.
    pub fn keys(&self, id: &'static str, title: &str) -> El {
        let c = &self.k.c;
        let capture = self.s.capture.as_ref().filter(|capture| capture.id == id);
        let binding = self.s.settings.bindings.get(id);
        let label = match (capture, binding) {
            (Some(capture), _) if capture.keys.is_empty() => "Press keys…".to_string(),
            (Some(capture), _) => shortcut_label(&capture.keys),
            (None, Some(binding)) if !binding.current_binding.is_empty() => {
                shortcut_label(&binding.current_binding)
            }
            _ => "None".to_string(),
        };
        let recording = capture.is_some();
        let keys = row()
            .key(format!("shortcut-{id}"))
            .role("button")
            .label(format!("{title} shortcut: {label}. Press to change."))
            .focusable(true)
            .h(28.0)
            .px(10.0)
            .center()
            .radius(7.0)
            .fill(c.layer_02)
            .border(1.0, if recording { c.bg_accent } else { c.border_base })
            .hover(c.hover)
            .on_press(move |s: &mut Window| {
                if s.capture.is_some() {
                    s.stop_capture();
                } else {
                    s.start_capture(id);
                }
            })
            .child(
                text(label)
                    .font(self.k.ty.ui_medium)
                    .color(if recording { c.text_muted } else { c.text_base }),
            );
        let mut control = row().gap(4.0).center_y().child(keys);
        if binding.is_some_and(|b| b.current_binding != b.default_binding) && !recording {
            control = control.child(self.icon_button(&theme::UNDO, "Reset to default", move |s, _| {
                let result = shortcut::reset_binding(s.app.clone(), id.to_string());
                s.done(result);
            }));
        }
        control
    }
}

pub fn view(s: &Window, cx: &mut Cx<Window>) -> El {
    let dark = theme::is_dark(s.settings.theme, cx.system_dark());
    let k = theme::kit(dark);
    let mut ui = Ui {
        s,
        k,
        dark,
        layer: Vec::new(),
    };
    cx.focus_ring(2.0, 2.0, k.c.bg_accent);
    let root = row().key("window").w_full().h_full().fill(k.c.page);

    let page = match s.page {
        Page::General => super::pages::general(&mut ui),
        Page::Talk => super::talk::view(&mut ui),
        Page::FixText => super::fix_text::view(&mut ui),
        #[cfg(target_os = "macos")]
        Page::Screenshots => super::shots::view(&mut ui),
        Page::History => super::history::view(&mut ui),
        Page::Advanced => super::pages::advanced(&mut ui),
        Page::About => super::pages::about(&mut ui),
    };
    let main = col()
        .grow(1.0)
        .shrink()
        .h_full()
        .child(
            col()
                .key(format!("page-{:?}", s.page))
                .grow(1.0)
                .shrink()
                .w_full()
                .scroll(rune::ScrollSpec::default())
                .child(
                    col()
                        .w_full()
                        // In a wide window the labels stay near their controls.
                        .max_w(760.0)
                        .self_center()
                        .px(24.0)
                        .pt(24.0)
                        .pb(28.0)
                        .gap(22.0)
                        .children(warnings(&ui))
                        .child(page),
                ),
        );
    if let Some(confirm) = &s.confirm {
        let run = confirm.run.clone();
        let buttons = row()
            .gap(8.0)
            .justify_end()
            .w_full()
            .child(ui.button("Cancel", |s, _| s.confirm = None))
            .child(ui.button_as(confirm.action, ButtonVariant::Danger, move |s, _| {
                s.confirm = None;
                run(s);
            }));
        Dialog::alert("confirm", confirm.title.clone())
            .open(true)
            .fit()
            .width(400.0)
            .description(confirm.body.clone())
            .on_close(|s: &mut Window| s.confirm = None)
            .footer(buttons)
            .build(k, &mut ui.layer);
    }
    root.child(sidebar(&ui))
        .child(main)
        .children(toast(&ui))
        .children(ui.layer)
}

fn sidebar(ui: &Ui) -> El {
    let item = |(page, label, glyph): (Page, &str, &'static Icon)| {
        SidebarRow::new(label)
            .icon(glyph)
            .height(32.0)
            .selected(ui.s.page == page)
            .on_select(move |s: &mut Window, _| s.go(page))
            .build(ui.k)
    };
    let tools = [
        (Page::Talk, "Talk", &theme::TALK),
        (Page::FixText, "Fix Text", &theme::FIX),
        #[cfg(target_os = "macos")]
        (Page::Screenshots, "Screenshots", &theme::SHOT),
    ];
    let list = Sidebar::new()
        .child(item((Page::General, "General", &theme::GENERAL)))
        .child(el().h(8.0))
        .child(SidebarSection::new("Tools").rows(tools.map(item)).build(ui.k))
        .child(el().h(8.0))
        .child(item((Page::History, "History", &theme::HISTORY)))
        .child(item((Page::Advanced, "Advanced", &theme::ADVANCED)))
        .child(item((Page::About, "About", &theme::ABOUT)));
    // The space above the list belongs to the window's buttons.
    let name = text(crate::host::APP_NAME)
        .font(ui.k.ty.ui_medium)
        .color(ui.k.c.text_base)
        .px(8.0);
    col()
        .w(172.0)
        .h_full()
        .fill(ui.k.c.layer_01)
        .border_sides([0.0, 1.0, 0.0, 0.0], ui.k.c.border_muted)
        .child(el().grow(1.0).shrink().w_full().child(list.header(name).header_padding(48.0, 10.0).build(ui.k)))
        .children(working(ui))
}

/// A download or a model that is starting, for as long as it takes.
fn working(ui: &Ui) -> Option<El> {
    let name = |id: &str| ui.s.models.iter().find(|m| m.id == id).map_or("speech model".to_string(), |m| m.name.clone());
    let words = match ui.s.downloads.values().next() {
        Some(part) => format!("Downloading {} · {:.0}%", name(&part.model_id), part.percentage),
        None if ui.s.model_loading => "Loading speech model…".to_string(),
        None => return None,
    };
    Some(el().w_full().px(14.0).py(12.0).role("status").child(ui.note(words)))
}

/// Problems that are still going on, at the top of every page.
fn warnings(ui: &Ui) -> Vec<El> {
    let c = &ui.k.c;
    let card = |key: String, color, title: String, body: String, close: Option<El>| {
        row()
            .key(key)
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(10.0)
            .radius(10.0)
            .border(1.0, c.border_base)
            .fill(c.layer_01)
            .child(icon(&theme::NOTICE, 16.0).color(color))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .gap(2.0)
                    .child(text(title).font(ui.k.ty.ui_medium).color(c.text_base))
                    .child(ui.note(body).selectable(true)),
            )
            .children(close)
    };
    let mut cards = Vec::new();
    if let Some(state) = ui.s.secure_input.as_ref().filter(|state| {
        // This app's own key field says so by being open.
        state.culprit_pid != Some(std::process::id() as i32)
            && state.sustained && (!state.uncovered_bindings.is_empty() || state.recorder_blocked)
    }) {
        let who = state.culprit_name.as_deref().unwrap_or("macOS");
        cards.push(card(
            "secure-input".to_string(),
            theme::warning(ui.dark),
            format!("{who} is blocking your shortcuts"),
            "Secure Input is on, so other apps can't see key presses. Close the password field, or quit that app, to use your shortcuts again.".to_string(),
            None,
        ));
    }
    cards.extend(ui.s.notices.iter().map(|notice| {
        let (source, code) = (notice.source, notice.code);
        let close = ui.icon_button(&theme::CLOSE, "Dismiss", move |s, _| {
            crate::notices::dismiss_notice(s.app.clone(), source, code);
        });
        let act = match code {
            NoticeCode::MicPermissionDenied => Some(ui.button("Open System Settings", |s, _| {
                if let Err(error) = rune::privacy::open_privacy_settings(rune::privacy::Permission::Microphone) {
                    s.message = Some(error.to_string());
                }
            })),
            NoticeCode::NoMicrophone | NoticeCode::NoModelSelected | NoticeCode::ModelLoadFailed
                if ui.s.page != Page::Talk =>
            {
                Some(ui.button("Open Talk", |s, _| s.go(Page::Talk)))
            }
            _ => None,
        };
        let close = row().gap(6.0).center_y().children(act).child(close);
        let mut body = code.explanation().unwrap_or_default().to_string();
        if let Some(detail) = &notice.detail {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(detail);
        }
        card(
            format!("notice-{code:?}"),
            match notice.level {
                NoticeLevel::Error => theme::error(ui.dark),
                NoticeLevel::Warning => theme::warning(ui.dark),
            },
            code.title().to_string(),
            body,
            Some(close),
        )
    }));
    cards
}

fn toast(ui: &Ui) -> Option<El> {
    let message = ui.s.message.as_ref()?;
    let c = &ui.k.c;
    Some(
        row()
            .key("message")
            .role("alert")
            .pin(None, None, Some(16.0), Some(56.0))
            .w(320.0)
            .px(12.0)
            .py(10.0)
            .gap(8.0)
            .radius(10.0)
            .fill(c.layer_02)
            .border(1.0, c.border_strong)
            .child(
                text(message.clone())
                    .font(ui.k.ty.small)
                    .color(c.text_base)
                    .wrap()
                    .selectable(true)
                    .grow(1.0)
                    .shrink(),
            )
            .child(ui.icon_button(&theme::CLOSE, "Close", |s, _| s.message = None)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_question_is_shown_before_something_is_deleted() {
        let mut window = Window::new(AppHandle::default());
        window.confirm = Some(Confirm {
            title: "Delete this entry?".into(),
            body: "You can't undo this.".into(),
            action: "Delete",
            run: std::rc::Rc::new(|_| {}),
        });
        let mut rt = rune::Runtime::new(window, view, (820.0, 640.0), rune::Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.elements().iter().any(|e| e.key.as_deref() == Some("confirm-dialog")));
    }

    fn key(down: bool, key: Option<&str>, modifiers: &[&str], keys: &str) -> Value {
        json!({"is_key_down": down, "key": key, "modifiers": modifiers, "hotkey_string": keys})
    }

    #[test]
    fn a_new_shortcut_is_what_was_held() {
        let mut capture = Capture::new("transcribe");
        assert_eq!(capture.on_key(&key(true, None, &["ctrl"], "ctrl_left")), None);
        let both = key(true, Some("space"), &["ctrl"], "ctrl_left+space");
        assert_eq!(capture.on_key(&both), None);
        assert_eq!(capture.keys, "ctrl_left+space");
        // Letting go of the modifier first keeps the whole shortcut.
        assert_eq!(capture.on_key(&key(false, None, &[], "")), None);
        assert_eq!(
            capture.on_key(&key(false, Some("space"), &[], "space")),
            Some("ctrl_left+space".to_string())
        );
    }

    #[test]
    fn modifiers_alone_count_once_all_are_released() {
        let mut capture = Capture::new("transcribe");
        capture.on_key(&key(true, None, &["ctrl"], "ctrl_left"));
        capture.on_key(&key(true, None, &["ctrl", "shift"], "ctrl_left+shift_left"));
        assert_eq!(capture.on_key(&key(false, None, &["ctrl"], "")), None);
        assert_eq!(
            capture.on_key(&key(false, None, &[], "")),
            Some("ctrl_left+shift_left".to_string())
        );
    }

    #[test]
    fn shortcuts_read_naturally() {
        assert_eq!(shortcut_label("ctrl_left+space"), "Left Ctrl + Space");
        assert_eq!(shortcut_label("escape"), "Esc");
        assert_eq!(shortcut_label("page_up"), "Page up");
        assert_eq!(shortcut_label(""), "");
    }
}
