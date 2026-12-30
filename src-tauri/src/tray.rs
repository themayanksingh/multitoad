//! System tray icon and menu.
//!
//! The tray is driven by a single *desired state* snapshot ([`TrayDesired`])
//! that callers update through [`set_tray_state`], [`refresh_tray_icon`] and
//! [`update_tray_menu`]. Every such call just records intent and schedules a
//! single applier on the main thread, which diffs the desired snapshot against
//! what is currently displayed and touches the native tray only for the parts
//! that actually changed. Requests that arrive while an apply is pending are
//! coalesced into it, so bursts of state changes never queue up native work.
//!
//! Why: native tray updates are the lever we control for the macOS tray
//! disappearance bug (tauri-apps/tauri#12060, Handy #1948). Before this, every
//! recording cycle rebuilt the full menu 3-6 times from several threads, and
//! concurrent rebuilds could interleave and leave a stale menu behind.
//!
//! Exception: [`set_tray_visibility`] and [`recreate_tray_icon`] call the tray
//! directly. Visibility is a separate attribute that never participates in the
//! icon/menu diff, both are rare and user-initiated, and Tauri marshals them
//! onto the main thread so they serialize with the applier anyway. Re-showing
//! a hidden tray relies on tray-icon recreating it from the last applied
//! icon/menu/tooltip, so those must only ever be set through the applier.

use crate::managers::history::{HistoryEntry, HistoryManager};
use crate::managers::model::{ModelInfo, ModelManager};
use crate::managers::transcription::TranscriptionManager;
use crate::notices::{self, NoticeCode};
use crate::settings;
use crate::tray_i18n::get_tray_translations;
use log::{debug, error, info, trace, warn};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use crate::host::AppHandle;
use rune::{Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayIconState {
    Idle,
    Recording,
    Transcribing,
}

impl TrayIconState {
    /// Recording and Transcribing share the same menu ("Cancel" instead of the
    /// model submenu), so only the idle/busy distinction matters for the menu.
    fn is_busy(self) -> bool {
        self != TrayIconState::Idle
    }
}

/// Everything the tray *menu* (and tooltip) depends on. When two snapshots
/// compare equal the menu is not rebuilt.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MenuInputs {
    busy: bool,
    /// A background transcription holds the model, so it can't be switched
    /// or unloaded.
    models_locked: bool,
    /// macOS Secure Input is blocking keyboard shortcuts.
    secure_input: bool,
    /// The notice to show as a menu line.
    notice: Option<NoticeCode>,
    model_loaded: bool,
    selected_model: String,
    /// `(id, name)` of downloaded models, sorted by name.
    downloaded_models: Vec<(String, String)>,
    locale: String,
    update_checks_enabled: bool,
    /// The language submenu, when the selected model has languages to pick.
    language: Option<LanguageMenu>,
}

/// What the language submenu shows: `(code, name)` entries, with codes as
/// language identities, the spelling `selected_language` is saved in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LanguageMenu {
    /// The checked entry: `auto` or a code.
    active: String,
    /// Auto works for this model and these languages. When it doesn't, or
    /// needs the detector download, it's shown greyed out, as in settings.
    auto_enabled: bool,
    /// The person's spoken languages the model hears, in their order, plus
    /// the active language when it isn't one of them.
    main: Vec<(String, String)>,
    /// The model's other languages, by name, in an "Other Languages" submenu.
    others: Vec<(String, String)>,
}

/// Complete description of what the tray should look like.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TrayDesired {
    icon_path: &'static str,
    menu: MenuInputs,
}

struct TrayInner {
    /// Intent set by [`set_tray_state`].
    icon_state: TrayIconState,
    /// Latest computed snapshot, waiting to be (or just) applied.
    desired: Option<TrayDesired>,
    /// Icon the native tray currently shows. Only updated when `set_icon`
    /// succeeds, so a failed update is retried on the next sync.
    applied_icon: Option<&'static str>,
    /// Inputs the native menu was last successfully built from. The tooltip
    /// is derived from the same inputs and set best-effort alongside the menu;
    /// it is not tracked separately.
    applied_menu: Option<MenuInputs>,
    /// An apply is scheduled on the main thread.
    pending: bool,
    /// Decoded icons by resource path so the main thread never touches disk.
    icons: HashMap<&'static str, TrayIcon>,
    /// Handed out to each sync request in trigger order, so a slow request
    /// can't overwrite the snapshot of one that was triggered after it.
    next_seq: u64,
    /// Sequence number of the request that produced `desired`.
    desired_seq: u64,
}

/// Tauri managed state owning the tray's desired/applied snapshots.
pub struct TrayState(Mutex<TrayInner>);

impl TrayState {
    pub fn new() -> Self {
        Self(Mutex::new(TrayInner {
            icon_state: TrayIconState::Idle,
            desired: None,
            applied_icon: None,
            applied_menu: None,
            pending: false,
            icons: HashMap::new(),
            next_seq: 0,
            desired_seq: 0,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, TrayInner> {
        self.0.lock().unwrap_or_else(|poisoned| {
            warn!("Tray state mutex was poisoned, recovering");
            poisoned.into_inner()
        })
    }
}

impl Default for TrayState {
    fn default() -> Self {
        Self::new()
    }
}

/// The icon for `state`. macOS tints these for light and dark menu bars.
///
/// `badge` marks the idle icon while something needs attention (a notice, or
/// macOS Secure Input). Busy states keep their normal icons. The menu line says
/// what's wrong, so the badge doesn't vary by level.
fn get_icon_path(state: TrayIconState, badge: bool) -> &'static str {
    match state {
        TrayIconState::Idle if badge => "resources/tray_idle_warning.png",
        TrayIconState::Idle => "resources/tray_idle.png",
        TrayIconState::Recording => "resources/tray_recording.png",
        TrayIconState::Transcribing => "resources/tray_transcribing.png",
    }
}

/// Sets the recording state shown by the tray (icon + Cancel/model menu).
pub fn set_tray_state(app: &AppHandle, state: TrayIconState) {
    sync_tray_with(app, |inner| inner.icon_state = state);
}

/// Whether a dictation is recording, transcribing or delivering. Every start,
/// finish and cancel sets the tray state, so it's the record of that.
pub fn dictation_in_progress(app: &AppHandle) -> bool {
    app.try_state::<TrayState>()
        .is_some_and(|state| state.lock().icon_state.is_busy())
}

/// Re-syncs the tray after something other than the recording state changed
/// (theme, Secure Input warning, notices). The recording state itself is
/// preserved.
pub fn refresh_tray_icon(app: &AppHandle) {
    sync_tray(app);
}

/// Re-syncs the tray after something the menu depends on changed (model
/// list/selection/loaded state, language, settings).
pub fn update_tray_menu(app: &AppHandle) {
    sync_tray(app);
}

/// Rebuild the menu even if nothing it shows changed: clicking a check item
/// toggles it natively, so re-picking the active one would leave it unchecked.
pub fn rebuild_tray_menu(app: &AppHandle) {
    sync_tray_with(app, |inner| inner.applied_menu = None);
}

/// Records the current desired tray state and schedules one apply on the main
/// thread (or lets an already-pending apply pick it up). Never blocks on the
/// main thread.
///
/// The snapshot (settings, model list, loaded state) is computed on the
/// *calling* thread on purpose: the main-thread applier must not take manager
/// locks that a worker may hold across slow work (see #1716).
pub fn sync_tray(app: &AppHandle) {
    sync_tray_with(app, |_| {});
}

fn sync_tray_with(app: &AppHandle, update: impl FnOnce(&mut TrayInner)) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };

    // Record intent and claim a sequence number in one critical section, so
    // sequence order == the order in which state changes were requested.
    let (seq, icon_state) = {
        let mut inner = state.lock();
        update(&mut inner);
        inner.next_seq += 1;
        (inner.next_seq, inner.icon_state)
    };

    // Tray not built yet (early secure-input monitor callbacks). The intent
    // is kept and picked up by the first sync after the tray exists.
    if app.try_state::<MenuBar>().is_none() {
        return;
    }

    let desired = compute_desired(app, icon_state);

    // Decode the icon off the main thread, once per path, outside the lock.
    let needs_icon = !state.lock().icons.contains_key(desired.icon_path);
    let loaded_icon = if needs_icon {
        match load_tray_icon(
            app.path()
                .resolve(desired.icon_path, crate::host::BaseDirectory::Resource),
        ) {
            Ok(image) => Some(image),
            Err(err) => {
                error!("Failed to load tray icon '{}': {err}", desired.icon_path);
                None
            }
        }
    } else {
        None
    };

    let schedule = {
        let mut inner = state.lock();
        if let Some(image) = loaded_icon {
            inner.icons.insert(desired.icon_path, image);
        }
        if seq < inner.desired_seq {
            // A request triggered after this one already stored its snapshot
            // (and scheduled an apply). Ours is stale; drop it.
            trace!(
                "tray sync: request {seq} superseded by {}",
                inner.desired_seq
            );
            return;
        }
        inner.desired = Some(desired);
        inner.desired_seq = seq;
        // If an apply is already pending it will read the snapshot we just
        // stored; otherwise schedule one.
        !std::mem::replace(&mut inner.pending, true)
    };

    if schedule {
        post_apply(app);
    } else {
        trace!("tray sync: apply already pending");
    }
}

fn compute_desired(app: &AppHandle, icon_state: TrayIconState) -> TrayDesired {
    let settings = settings::get_settings(app);
    let secure_input = crate::secure_input::tray_warning_active(app);
    let notice = notices::tray_headline(app);
    let badge = secure_input || notice.is_some();
    let tm = app.state::<Arc<TranscriptionManager>>();
    let model_loaded = tm.is_model_loaded();
    let models_locked = tm.job_active();

    let mut downloaded_models: Vec<(String, String)> = app
        .state::<Arc<ModelManager>>()
        .get_available_models()
        .into_iter()
        .filter(|m| m.is_downloaded)
        .map(|m| (m.id, m.name))
        .collect();
    downloaded_models.sort_by(|a, b| a.1.cmp(&b.1));
    // The busy menu has no language submenu, so skip the detector lookup (a
    // disk probe) on the dictation path. Going idle rebuilds it fresh.
    let model_manager = app.state::<Arc<ModelManager>>();
    let language = if icon_state.is_busy() {
        None
    } else {
        model_manager
            .get_model_info(&settings.selected_model)
            .and_then(|model| {
                language_menu(
                    &settings,
                    &model,
                    model_manager.language_detector_path().is_some(),
                )
            })
    };

    TrayDesired {
        icon_path: get_icon_path(icon_state, badge),
        menu: MenuInputs {
            busy: icon_state.is_busy(),
            models_locked,
            secure_input,
            notice: notice.map(|notice| notice.code),
            model_loaded,
            selected_model: settings.selected_model,
            downloaded_models,
            locale: settings.app_language,
            update_checks_enabled: settings.update_checks_enabled,
            language,
        },
    }
}

/// The language submenu for `model`, mirroring the settings window's picker:
/// what's checked is what transcription will use. `None` when there's
/// nothing to choose between.
fn language_menu(
    settings: &settings::AppSettings,
    model: &ModelInfo,
    detector_ready: bool,
) -> Option<LanguageMenu> {
    use crate::catalog::language_identity;
    use crate::language_detection::LanguageStatus;

    if !model.supports_language_selection {
        return None;
    }

    let (active, auto_enabled) =
        match crate::language_detection::status_for(settings, Some(model), detector_ready) {
            LanguageStatus::Auto => ("auto".to_string(), true),
            LanguageStatus::Selected { language } => (language_identity(&language), true),
            LanguageStatus::DetectorMissing { fallback: language }
            | LanguageStatus::AutoUnavailable { language, .. } => {
                (language_identity(&language), false)
            }
        };

    let mut codes: Vec<String> = Vec::new();
    for code in model
        .supported_languages
        .iter()
        .map(|c| language_identity(c))
    {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }

    let mut main: Vec<String> = Vec::new();
    let spoken = settings
        .spoken_languages
        .iter()
        .map(|c| language_identity(c));
    for code in spoken.chain((active != "auto").then(|| active.clone())) {
        if codes.contains(&code) && !main.contains(&code) {
            main.push(code);
        }
    }

    let named = |code: &String| (code.clone(), crate::languages::language_name(code));
    let mut others: Vec<(String, String)> = codes
        .iter()
        .filter(|code| !main.contains(code))
        .map(named)
        .collect();
    others.sort_by(|a, b| a.1.cmp(&b.1));

    if usize::from(auto_enabled) + main.len() + others.len() < 2 {
        return None;
    }
    Some(LanguageMenu {
        active,
        auto_enabled,
        main: main.iter().map(named).collect(),
        others,
    })
}

fn language_submenu(strings: &crate::tray_i18n::TrayStrings, menu: &LanguageMenu) -> TrayItem {
    let active_label = if menu.active == "auto" {
        strings.auto_language.clone()
    } else {
        crate::languages::language_name(&menu.active)
    };
    let item = |code: &str, label: &str| {
        TrayItem::check(
            format!("language_select:{code}"),
            label,
            menu.active == code,
        )
    };

    let mut items = vec![item("auto", &strings.auto_language).enabled(menu.auto_enabled)];
    if !menu.main.is_empty() {
        items.push(TrayItem::Separator);
        items.extend(menu.main.iter().map(|(code, name)| item(code, name)));
    }
    if !menu.others.is_empty() {
        items.push(TrayItem::Separator);
        let others = menu.others.iter().map(|(code, name)| item(code, name));
        items.push(TrayItem::submenu(&strings.other_languages, others.collect::<Vec<_>>()));
    }
    TrayItem::submenu(format!("{} ({})", strings.language, active_label), items)
}

fn post_apply(app: &AppHandle) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || apply_on_main(&handle)) {
        // Event loop is gone (shutdown). Clear `pending` so a later call, if
        // any, doesn't wait forever for an apply that will never run.
        error!("Failed to dispatch tray update to the main thread: {err}");
        if let Some(state) = app.try_state::<TrayState>() {
            state.lock().pending = false;
        }
    }
}

/// The single writer to the native tray. Runs on the main thread.
fn apply_on_main(app: &AppHandle) {
    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };
    let Some(bar) = app.try_state::<MenuBar>() else {
        return;
    };
    let bar = bar.0.lock().unwrap_or_else(|e| e.into_inner());
    // Hidden: showing it again builds it from the current state.
    let Some(tray) = bar.as_ref() else {
        return;
    };

    let started = Instant::now();
    let (desired, icon, icon_changed, menu_changed) = {
        let mut inner = state.lock();
        inner.pending = false;
        let Some(desired) = inner.desired.clone() else {
            return;
        };
        let icon_changed = inner.applied_icon != Some(desired.icon_path);
        let menu_changed = inner.applied_menu.as_ref() != Some(&desired.menu);
        if !icon_changed && !menu_changed {
            trace!("tray apply: nothing changed");
            return;
        }
        let icon = inner.icons.get(desired.icon_path).cloned();
        (desired, icon, icon_changed, menu_changed)
    };

    // Each part is recorded as applied only if its native call succeeded, so a
    // transient failure is retried on the next sync instead of being
    // remembered as displayed.
    let mut icon_ok = false;
    if icon_changed {
        match icon {
            Some(image) => match tray.set_icon(image) {
                Ok(()) => icon_ok = true,
                Err(err) => error!("Failed to update tray icon '{}': {err}", desired.icon_path),
            },
            None => error!("Tray icon '{}' is not loaded", desired.icon_path),
        }
    }

    if menu_changed {
        let (menu, tooltip) = build_menu(&desired.menu);
        tray.set_menu(menu);
        tray.set_tooltip(tooltip);
    }

    {
        let mut inner = state.lock();
        if icon_ok {
            inner.applied_icon = Some(desired.icon_path);
        }
        if menu_changed {
            inner.applied_menu = Some(desired.menu.clone());
        }
    }

    debug!(
        "tray apply: icon={} menu={} busy={} took={:?}",
        if icon_changed {
            desired.icon_path
        } else {
            "unchanged"
        },
        if menu_changed { "rebuilt" } else { "unchanged" },
        desired.menu.busy,
        started.elapsed()
    );
}

fn load_tray_icon(path: crate::host::Result<PathBuf>) -> Result<TrayIcon, String> {
    let bytes = std::fs::read(path.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    // 36 pixels at 18 points: the menu bar's usual glyph size on a Retina screen.
    TrayIcon::from_png_resized(&bytes, 36)
        // A template: macOS draws it dark on a light menu bar and light on a dark one.
        .map(|icon| icon.point_size(18.0, 18.0).template(cfg!(target_os = "macos")))
        .map_err(|e| e.to_string())
}

fn version_label() -> String {
    if cfg!(debug_assertions) {
        format!("Multitoad v{} (Dev)", env!("CARGO_PKG_VERSION"))
    } else {
        format!("Multitoad v{}", env!("CARGO_PKG_VERSION"))
    }
}

/// Builds the menu and tooltip. Everything they depend on is in `inputs`.
fn build_menu(inputs: &MenuInputs) -> (Vec<TrayItem>, String) {
    let strings = get_tray_translations(Some(inputs.locale.clone()));
    let mut tooltip = version_label();
    let mut menu = vec![
        TrayItem::action("version", version_label()).enabled(false),
        TrayItem::Separator,
    ];

    // Clicking a warning opens the window, which has the details.
    if inputs.secure_input {
        // Locales without the string yet get the English one.
        let label = if strings.secure_input_warning.is_empty() {
            get_tray_translations(Some("en".to_string())).secure_input_warning
        } else {
            strings.secure_input_warning.clone()
        };
        tooltip = format!("{tooltip} — {label}");
        menu.push(TrayItem::action("secure_input_warning", label));
    }
    if let Some(code) = inputs.notice {
        menu.push(TrayItem::action("notice", code.tray_title(&strings)));
    }
    if menu.len() > 2 {
        menu.push(TrayItem::Separator);
    }

    let copy_last = TrayItem::action("copy_last_transcript", &strings.copy_last_transcript);
    if inputs.busy {
        menu.extend([
            TrayItem::action("cancel", &strings.cancel),
            TrayItem::Separator,
            copy_last,
        ]);
    } else {
        // The model submenu is labelled with the active model.
        let label = inputs
            .downloaded_models
            .iter()
            .find(|(id, _)| *id == inputs.selected_model)
            .map_or(&strings.model, |(_, name)| name);
        let models = inputs.downloaded_models.iter().map(|(id, name)| {
            TrayItem::check(
                format!("model_select:{id}"),
                name,
                *id == inputs.selected_model,
            )
        });
        menu.extend([
            TrayItem::action("fix_text", &strings.fix_text),
            copy_last,
            TrayItem::Separator,
            TrayItem::submenu(label, models.collect::<Vec<_>>()).enabled(!inputs.models_locked),
        ]);
        if let Some(language) = &inputs.language {
            menu.push(language_submenu(&strings, language));
        }
        menu.push(
            TrayItem::action("unload_model", &strings.unload_model)
                .enabled(inputs.model_loaded && !inputs.models_locked),
        );
    }
    #[cfg(target_os = "macos")]
    menu.extend([
        TrayItem::Separator,
        TrayItem::submenu(
            "Screenshot",
            crate::shot::shortcut_groups()
                .iter()
                .enumerate()
                .flat_map(|(index, (_, list))| {
                    let line = (index > 0).then_some(TrayItem::Separator);
                    line.into_iter().chain(list.iter().map(|(id, name, _)| {
                        TrayItem::action(*id, if *id == "screenshot" { "Area" } else { *name })
                    }))
                })
                .collect::<Vec<_>>(),
        ),
    ]);
    menu.extend([
        TrayItem::Separator,
        TrayItem::action("settings", &strings.settings),
        TrayItem::Separator,
        TrayItem::action("quit", &strings.quit),
    ]);
    (menu, tooltip)
}

fn last_transcript_text(entry: &HistoryEntry) -> &str {
    entry
        .post_processed_text
        .as_deref()
        .unwrap_or(&entry.transcription_text)
}

/// Whether Handy shows a tray (menu bar) icon: the setting is on and `--no-tray`
/// wasn't passed. See AGENTS.md "Window and tray behavior".
pub fn tray_enabled(settings: &settings::AppSettings, cli: &crate::cli::CliArgs) -> bool {
    settings.show_tray_icon && !cli.no_tray
}

/// [`tray_enabled`] for the running app.
pub fn tray_enabled_for(app: &AppHandle) -> bool {
    let cli = app
        .try_state::<crate::cli::CliArgs>()
        .map(|args| args.inner().clone())
        .unwrap_or_default();
    tray_enabled(&settings::get_settings(app), &cli)
}

/// Whether this launch starts as if the window had been closed. The setting needs
/// somewhere to live (tray, or macOS Dock); `--start-hidden` always applies.
pub fn starts_hidden(settings: &settings::AppSettings, cli: &crate::cli::CliArgs) -> bool {
    if cli.start_hidden {
        return true;
    }
    settings.start_hidden && (cfg!(target_os = "macos") || tray_enabled(settings, cli))
}

/// The menu bar icon; empty while the setting is off.
pub struct MenuBar(Mutex<Option<Tray>>);

/// Builds the icon, or keeps the menu bar clear when the setting is off.
/// Runs on the main thread, once the app has launched.
pub fn create(app: &AppHandle) {
    app.manage(MenuBar(Mutex::new(None)));
    set_tray_visibility(app, tray_enabled_for(app));
}

pub fn set_tray_visibility(app: &AppHandle, visible: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(bar) = handle.try_state::<MenuBar>() else {
            return;
        };
        let tray = if visible { build_tray(&handle) } else { None };
        // Dropping the old one removes its icon.
        *bar.0.lock().unwrap_or_else(|e| e.into_inner()) = tray;
        sync_tray_with(&handle, |inner| {
            inner.applied_icon = None;
            inner.applied_menu = None;
        });
    });
}

/// Brings back an icon macOS dropped without telling the app (#1948). Called
/// when the person opens Multitoad again while it is already running.
pub fn recreate_tray_icon(app: &AppHandle) {
    if tray_enabled_for(app) {
        info!("Recreating tray icon on relaunch");
        set_tray_visibility(app, true);
    }
}

fn build_tray(app: &AppHandle) -> Option<Tray> {
    let path = app.path().resolve(
        get_icon_path(TrayIconState::Idle, false),
        crate::host::BaseDirectory::Resource,
    );
    let icon = load_tray_icon(path)
        .inspect_err(|e| error!("Failed to load the menu bar icon: {e}"))
        .ok()?;
    let spec = TraySpec::new(crate::host::APP_ID, crate::host::APP_NAME, icon)
        .tooltip(version_label())
        // Windows opens the app on a click; elsewhere a click opens the menu.
        .menu_on_primary_click(!cfg!(target_os = "windows"))
        .menu(vec![TrayItem::action("quit", "Quit")]);
    let app = app.clone();
    Tray::new(spec, move |event| match event {
        TrayEvent::Activate { .. } => crate::show_main_window(&app),
        TrayEvent::Menu(id) => {
            // Off the main thread: some picks wait for work that needs it.
            let app = app.clone();
            std::thread::spawn(move || on_menu(&app, &id));
        }
        _ => {}
    })
    .inspect_err(|e| error!("Failed to create the menu bar icon: {e}"))
    .ok()
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "settings" | "secure_input_warning" | "notice" => crate::show_main_window(app),
        "fix_text" => crate::rewrite::open_panel(app, Default::default()),
        "copy_last_transcript" => copy_last_transcript(app),
        "unload_model" => {
            let tm = app.state::<Arc<TranscriptionManager>>();
            if !tm.is_model_loaded() {
                warn!("No model is currently loaded.");
            } else if let Err(e) = tm.ensure_model_unlocked() {
                warn!("{e}");
            } else {
                tm.request_unload();
                info!("Model unloaded via tray.");
            }
        }
        "cancel" => crate::utils::cancel_current_operation(app),
        "quit" => {
            let _ = app.emit("quit", ());
        }
        id => {
            #[cfg(target_os = "macos")]
            if let Some(what) = crate::shot::What::from_id(id) {
                return crate::shot::take(app, what);
            }
            if let Some(model) = id.strip_prefix("model_select:") {
                if model == settings::get_settings(app).selected_model {
                    return;
                }
                match crate::commands::models::switch_active_model(app, model) {
                    Ok(()) => info!("Model switched to {model} via tray."),
                    Err(e) => error!("Failed to switch model via tray: {e}"),
                }
                rebuild_tray_menu(app);
            } else if let Some(language) = id.strip_prefix("language_select:") {
                if let Err(e) = crate::shortcut::change_selected_language_setting(
                    app.clone(),
                    language.to_string(),
                ) {
                    error!("Failed to switch language via tray: {e}");
                    return;
                }
                info!("Language switched to {language} via tray.");
                rebuild_tray_menu(app);
            }
        }
    }
}

pub fn copy_last_transcript(app: &AppHandle) {
    let history_manager = app.state::<Arc<HistoryManager>>();
    let entry = match history_manager.get_latest_completed_entry() {
        Ok(Some(entry)) => entry,
        Ok(None) => {
            warn!("No completed transcription history entries available for tray copy.");
            return;
        }
        Err(err) => {
            error!(
                "Failed to fetch last completed transcription entry: {}",
                err
            );
            return;
        }
    };

    let text = last_transcript_text(&entry);
    if text.trim().is_empty() {
        warn!("Last completed transcription is empty; skipping tray copy.");
        return;
    }

    if let Err(err) = app.clipboard().write_text(text) {
        error!("Failed to copy last transcript to clipboard: {}", err);
        return;
    }

    info!("Copied last transcript to clipboard via tray.");
}

#[cfg(test)]
mod startup_tests {
    use super::{starts_hidden, tray_enabled};
    use crate::cli::CliArgs;
    use crate::settings::get_default_settings;

    fn case(tray_setting: bool, hidden_setting: bool, no_tray: bool, start_hidden: bool) -> bool {
        let mut settings = get_default_settings();
        settings.show_tray_icon = tray_setting;
        settings.start_hidden = hidden_setting;
        let cli = CliArgs {
            no_tray,
            start_hidden,
            ..Default::default()
        };
        starts_hidden(&settings, &cli)
    }

    #[test]
    fn no_tray_flag_turns_the_tray_off() {
        let settings = get_default_settings();
        assert!(tray_enabled(&settings, &CliArgs::default()));
        let cli = CliArgs {
            no_tray: true,
            ..Default::default()
        };
        assert!(!tray_enabled(&settings, &cli));
    }

    #[test]
    fn start_hidden_with_tray() {
        assert!(!case(true, false, false, false));
        assert!(case(true, true, false, false));
        assert!(case(true, false, false, true));
    }

    #[test]
    fn start_hidden_flag_is_honored_without_tray() {
        assert!(case(false, false, false, true));
        assert!(case(true, false, true, true));
    }

    #[test]
    fn start_hidden_setting_without_tray_depends_on_platform() {
        let expected = cfg!(target_os = "macos");
        assert_eq!(case(false, true, false, false), expected);
        assert_eq!(case(true, true, true, false), expected);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        get_icon_path, language_menu, last_transcript_text, load_tray_icon, MenuInputs,
        TrayDesired, TrayIconState,
    };
    use crate::managers::history::HistoryEntry;
    use crate::managers::model::{ModelInfo, ModelSource};
    use crate::settings::{get_default_settings, AppSettings};

    fn codes(list: &str) -> Vec<String> {
        list.split_whitespace().map(String::from).collect()
    }

    fn model(languages: &str, detects: bool) -> ModelInfo {
        let supported_languages = codes(languages);
        ModelInfo {
            id: "test".to_string(),
            name: "Test".to_string(),
            description: String::new(),
            filename: String::new(),
            source: ModelSource::Url {
                url: String::new(),
                sha256: None,
            },
            size_mb: 0,
            is_downloaded: true,
            is_downloading: false,
            partial_size: 0,
            accuracy_score: 0.0,
            speed_score: 0.0,
            supports_translation: false,
            is_recommended: false,
            supports_language_selection: supported_languages.len() > 1,
            supported_languages,
            is_custom: false,
            supports_streaming: false,
            supports_language_detection: detects,
        }
    }

    fn settings(intent: &str, spoken: &str) -> AppSettings {
        let mut settings = get_default_settings();
        settings.selected_language = intent.to_string();
        settings.spoken_languages = codes(spoken);
        settings
    }

    fn entries(list: &[(String, String)]) -> Vec<&str> {
        list.iter().map(|(code, _)| code.as_str()).collect()
    }

    #[test]
    fn language_menu_leads_with_spoken_languages() {
        let menu = language_menu(
            &settings("auto", "fr en"),
            &model("en de fr ja", true),
            true,
        )
        .expect("menu");
        assert_eq!(menu.active, "auto");
        assert!(menu.auto_enabled);
        assert_eq!(entries(&menu.main), ["fr", "en"]);
        // Others by English name: German, Japanese.
        assert_eq!(entries(&menu.others), ["de", "ja"]);
    }

    #[test]
    fn language_menu_shows_the_active_language_outside_spoken_ones() {
        let menu =
            language_menu(&settings("ja", "en"), &model("en de ja", true), true).expect("menu");
        assert_eq!(menu.active, "ja");
        assert_eq!(entries(&menu.main), ["en", "ja"]);
        assert_eq!(entries(&menu.others), ["de"]);
    }

    #[test]
    fn language_menu_collapses_spellings() {
        let menu = language_menu(&settings("auto", "no"), &model("en-US nb no", true), true)
            .expect("menu");
        assert_eq!(entries(&menu.main), ["nb"]);
        assert_eq!(entries(&menu.others), ["en"]);
    }

    #[test]
    fn language_menu_checks_the_fallback_without_the_detector() {
        let menu = language_menu(&settings("auto", "en fr"), &model("en fr de", false), false)
            .expect("menu");
        assert_eq!(menu.active, "en");
        assert!(!menu.auto_enabled);
    }

    #[test]
    fn language_menu_hidden_without_a_choice() {
        assert_eq!(
            language_menu(&settings("auto", "en"), &model("en", false), true),
            None
        );
    }

    fn build_entry(transcription: &str, post_processed: Option<&str>) -> HistoryEntry {
        HistoryEntry {
            id: 1,
            file_name: "handy-1.wav".to_string(),
            timestamp: 0,
            saved: false,
            title: "Recording".to_string(),
            transcription_text: transcription.to_string(),
            post_processed_text: post_processed.map(|text| text.to_string()),
            post_process_prompt: None,
            post_process_requested: false,
            source_name: None,
            language: None,
            language_source: None,
        }
    }

    fn inputs(busy: bool) -> MenuInputs {
        MenuInputs {
            busy,
            models_locked: false,
            secure_input: false,
            notice: None,
            model_loaded: true,
            selected_model: "small".to_string(),
            downloaded_models: vec![("small".to_string(), "Small".to_string())],
            locale: "en".to_string(),
            update_checks_enabled: true,
            language: None,
        }
    }

    #[test]
    fn uses_post_processed_text_when_available() {
        let entry = build_entry("raw", Some("processed"));
        assert_eq!(last_transcript_text(&entry), "processed");
    }

    #[test]
    fn falls_back_to_raw_transcription() {
        let entry = build_entry("raw", None);
        assert_eq!(last_transcript_text(&entry), "raw");
    }

    #[test]
    fn tray_icon_resolution_failure_is_returned_instead_of_panicking() {
        assert!(load_tray_icon(Err(crate::host::Error::new("no folder"))).is_err());
    }

    #[test]
    fn tray_icon_returns_err_when_file_does_not_exist() {
        let dir = tempfile::tempdir().expect("failed to create tempdir");
        let missing = dir.path().join("does_not_exist.png");
        assert!(load_tray_icon(Ok(missing)).is_err());
    }

    #[test]
    fn recording_and_transcribing_share_a_menu() {
        // The icon differs but the menu inputs are identical, so a
        // Recording -> Transcribing transition must not rebuild the menu.
        let recording = TrayDesired {
            icon_path: "resources/tray_recording.png",
            menu: inputs(TrayIconState::Recording.is_busy()),
        };
        let transcribing = TrayDesired {
            icon_path: "resources/tray_transcribing.png",
            menu: inputs(TrayIconState::Transcribing.is_busy()),
        };
        assert_ne!(recording.icon_path, transcribing.icon_path);
        assert_eq!(recording.menu, transcribing.menu);
    }

    #[test]
    fn the_badge_shows_at_idle_only_and_exists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let badged = get_icon_path(TrayIconState::Idle, true);
        assert_ne!(badged, get_icon_path(TrayIconState::Idle, false));
        assert!(root.join(badged).is_file(), "{badged} is missing");
        assert_eq!(
            get_icon_path(TrayIconState::Recording, true),
            get_icon_path(TrayIconState::Recording, false)
        );
    }

    #[test]
    fn idle_and_busy_menus_differ() {
        assert_ne!(inputs(false), inputs(true));
    }
}
