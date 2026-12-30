mod actions;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod apple_intelligence;
mod audio_feedback;
pub mod audio_toolkit;
mod autostart;
mod catalog;
mod chinese_script;
pub mod cli;
mod clipboard;
mod commands;
pub mod engine_supervisor;
mod helpers;
mod host;
mod input;
mod language_detection;
mod languages;
mod llm_client;
mod managers;
mod memory;
mod notices;
mod overlay;
mod paste_tx;
pub mod portable;
#[cfg(target_os = "linux")]
mod primary_selection;
mod rewrite;
mod secrets;
mod secure_input;
#[cfg(target_os = "macos")]
mod selected_text;
mod settings;
mod shortcut;
#[cfg(target_os = "macos")]
mod shot;
mod signal_handle;
mod system_languages;
mod transcription_coordinator;
mod transcription_hook;
mod tray;
mod tray_i18n;
mod ui;
mod utils;

pub use cli::CliArgs;
#[cfg(target_os = "linux")]
pub use utils::apply_handy_gdk_backend;
pub use utils::env_flag_enabled;
#[cfg(target_os = "linux")]
pub use utils::{disable_gamescope_wsi_layer, gamescope_wsi_disabled_by_handy};

use env_filter::Builder as EnvFilterBuilder;
use managers::audio::AudioRecordingManager;
use managers::history::HistoryManager;
use managers::model::ModelManager;
use managers::transcription::TranscriptionManager;
use managers::transcription_jobs::TranscriptionJobManager;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
pub use transcription_coordinator::TranscriptionCoordinator;

use crate::host::AppHandle;

use crate::settings::get_settings;

// Global atomic to store the file log level filter
// We use u8 to store the log::LevelFilter as a number
pub static FILE_LOG_LEVEL: AtomicU8 = AtomicU8::new(log::LevelFilter::Info as u8);

fn level_filter_from_u8(value: u8) -> log::LevelFilter {
    match value {
        0 => log::LevelFilter::Off,
        1 => log::LevelFilter::Error,
        2 => log::LevelFilter::Warn,
        3 => log::LevelFilter::Info,
        4 => log::LevelFilter::Debug,
        5 => log::LevelFilter::Trace,
        _ => log::LevelFilter::Trace,
    }
}

fn build_console_filter() -> env_filter::Filter {
    let mut builder = EnvFilterBuilder::new();

    match std::env::var("RUST_LOG") {
        Ok(spec) if !spec.trim().is_empty() => {
            if let Err(err) = builder.try_parse(&spec) {
                log::warn!(
                    "Ignoring invalid RUST_LOG value '{}': {}. Falling back to info-level console logging",
                    spec,
                    err
                );
                builder.filter_level(log::LevelFilter::Info);
            }
        }
        _ => {
            builder.filter_level(log::LevelFilter::Info);
        }
    }

    builder.build()
}

fn should_force_show_permissions_window(_app: &AppHandle) -> bool {
    #[cfg(target_os = "windows")]
    {
        let model_manager = _app.state::<Arc<ModelManager>>();
        let has_downloaded_models = model_manager
            .get_available_models()
            .iter()
            .any(|model| model.is_downloaded);

        if !has_downloaded_models {
            return false;
        }

        let status = commands::audio::get_windows_microphone_permission_status();
        if status.supported && status.overall_access == commands::audio::PermissionAccess::Denied {
            log::info!(
                "Windows microphone permissions are denied; forcing main window visible for onboarding"
            );
            return true;
        }
    }

    false
}

fn initialize_core_logic(app_handle: &AppHandle) {
    // Note: Enigo (keyboard/mouse simulation) is NOT initialized here.
    // The frontend is responsible for calling the `initialize_enigo` command
    // after onboarding completes. This avoids triggering permission dialogs
    // on macOS before the user is ready.

    // Initialize the managers. The audio recorder receives the streaming router
    // explicitly, so always-on microphone startup can wire live-preview frames
    // even before Tauri state is populated.
    let model_manager =
        Arc::new(ModelManager::new(app_handle).expect("Failed to initialize model manager"));
    let transcription_manager = Arc::new(
        TranscriptionManager::new(app_handle, model_manager.clone())
            .expect("Failed to initialize transcription manager"),
    );
    let recording_manager = Arc::new(
        AudioRecordingManager::new(app_handle, transcription_manager.stream_router())
            .expect("Failed to initialize recording manager"),
    );
    let history_manager =
        Arc::new(HistoryManager::new(app_handle).expect("Failed to initialize history manager"));

    // Add managers to Tauri's managed state
    app_handle.manage(recording_manager.clone());
    app_handle.manage(model_manager.clone());
    app_handle.manage(transcription_manager.clone());
    app_handle.manage(history_manager.clone());
    app_handle.manage(tray::TrayState::new());
    app_handle.manage(TranscriptionJobManager::new(app_handle));

    // Note: Shortcuts are NOT initialized here.
    // The frontend is responsible for calling the `initialize_shortcuts` command
    // after permissions are confirmed (on macOS) or after onboarding completes.
    // This matches the pattern used for Enigo initialization.

    // Set up signal handlers for toggling transcription. On Linux, SIGUSR1 is
    // deliberately not handled — it belongs to WebKitGTK's garbage collector
    // (#1660) — see signal_handle.rs.
    #[cfg(unix)]
    signal_handle::setup_signal_handler(app_handle.clone());

    // A download or delete can change what the language submenu offers (the
    // language detector arriving makes Auto usable).
    let app = app_handle.clone();
    app_handle.listen(move |event, _| {
        if matches!(
            event,
            "model-state-changed" | "model-download-complete" | "model-deleted"
        ) {
            tray::update_tray_menu(&app);
        }
    });

    autostart::apply_autostart(
        app_handle,
        settings::get_settings(app_handle).autostart_enabled,
    );
}

/// Opens the settings window.
pub fn show_main_window(app: &AppHandle) {
    let _ = app.emit("show-main-window", ());
}

/// Convert an unexpected panic on the headless worker into a normal CLI
/// failure. Without this guard the Tauri event loop remains alive after the
/// worker exits, leaving `--transcribe-file` hung indefinitely.
fn run_headless_guarded<F>(operation: F) -> i32
where
    F: FnOnce() -> i32,
{
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(operation)) {
        Ok(code) => code,
        Err(payload) => {
            let message = if let Some(message) = payload.downcast_ref::<&str>() {
                (*message).to_string()
            } else if let Some(message) = payload.downcast_ref::<String>() {
                message.clone()
            } else {
                "unknown panic".to_string()
            };
            eprintln!("error: headless transcription panicked: {message}");
            1
        }
    }
}

#[cfg(test)]
mod headless_guard_tests {
    use super::run_headless_guarded;

    #[test]
    fn preserves_normal_exit_codes() {
        assert_eq!(run_headless_guarded(|| 2), 2);
    }

    #[test]
    fn converts_worker_panics_to_runtime_failures() {
        assert_eq!(run_headless_guarded(|| panic!("simulated failure")), 1);
    }
}

/// Headless one-shot transcription for the `--transcribe-file` / `--list-devices`
/// path. Drives the same `TranscriptionManager::transcribe` the app uses; no
/// mic, no VAD, no download. Returns a process exit code (0 ok, 1 runtime
/// failure, 2 bad input/usage).
fn run_headless_transcription(app: &AppHandle, args: &CliArgs) -> i32 {
    use std::time::Instant;

    // --list-devices: print registered compute devices (with indices) and exit.
    // Useful on multi-GPU machines to discover the index for --device-index.
    if args.list_devices {
        let tm = app.state::<Arc<TranscriptionManager>>();
        let devices = match crate::managers::transcription::describe_compute_devices(&tm) {
            Ok(devices) => devices,
            Err(e) => {
                eprintln!("error: {}", e);
                return 1;
            }
        };
        if devices.is_empty() {
            println!("No transcribe-cpp compute devices registered.");
        } else {
            println!("transcribe-cpp compute devices:");
            for d in &devices {
                println!("  {}", d);
            }
        }
        if args.transcribe_file.is_none() {
            return 0;
        }
    }

    // --list-models: print the model registry (catalog + on-disk + custom) with
    // their ids — the same ids `--model` accepts — then exit. `--json` emits the
    // full ModelInfo array for scripting.
    if args.list_models {
        let model_manager = app.state::<Arc<ModelManager>>();
        let models = model_manager.get_available_models();
        if args.json {
            match serde_json::to_string_pretty(&models) {
                Ok(s) => println!("{}", s),
                Err(e) => {
                    eprintln!("error: failed to serialize models: {}", e);
                    return 1;
                }
            }
        } else if models.is_empty() {
            println!("No models available.");
        } else {
            println!("Available models (✓ = installed):");
            let width = models.iter().map(|m| m.id.len()).max().unwrap_or(0);
            for m in &models {
                let mark = if m.is_downloaded { "✓" } else { " " };
                let rec = if m.is_recommended {
                    "  [recommended]"
                } else {
                    ""
                };
                println!(
                    "  {}  {:<width$}  {}{}",
                    mark,
                    m.id,
                    m.name,
                    rec,
                    width = width
                );
            }
        }
        if args.transcribe_file.is_none() {
            return 0;
        }
    }

    let Some(wav) = args.transcribe_file.clone() else {
        return 0;
    };

    // read_wav_samples reads 16-bit int samples and does no validation; the app
    // only ever saves 16 kHz mono 16-bit PCM, so reject anything else rather than
    // transcribe garbage / mis-time / mis-decode.
    match hound::WavReader::open(&wav) {
        Ok(reader) => {
            let spec = reader.spec();
            if spec.sample_rate != 16_000
                || spec.channels != 1
                || spec.bits_per_sample != 16
                || spec.sample_format != hound::SampleFormat::Int
            {
                eprintln!(
                    "error: expected 16 kHz mono 16-bit PCM WAV, got {} Hz / {} ch / {}-bit {:?}",
                    spec.sample_rate, spec.channels, spec.bits_per_sample, spec.sample_format
                );
                return 2;
            }
        }
        Err(e) => {
            eprintln!("error: cannot open {}: {}", wav.display(), e);
            return 2;
        }
    }

    let samples = match crate::audio_toolkit::read_wav_samples(&wav) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: failed to read {}: {}", wav.display(), e);
            return 2;
        }
    };
    let audio_secs = samples.len() as f64 / 16_000.0;

    let tm = app.state::<Arc<TranscriptionManager>>();

    let model_id = args
        .model
        .clone()
        .unwrap_or_else(|| get_settings(app).selected_model);
    if model_id.is_empty() {
        eprintln!("error: no model selected (pass --model or pick one in the app)");
        return 2;
    }

    // --device-index hard-selects a compute device by its --list-devices registry
    // index (transcribe-cpp / whisper-family models only; not persisted). Omit it
    // to use the persisted accelerator setting.
    let device_index = args.device_index;
    let requested_device = match device_index {
        Some(idx) => format!("index {}", idx),
        None => "settings".to_string(),
    };

    // Cold load (timed).
    let load_start = Instant::now();
    if let Err(e) = tm.load_model_with_device(&model_id, device_index) {
        eprintln!("error: load_model('{}') failed: {}", model_id, e);
        return 1;
    }
    let load_ms = load_start.elapsed().as_millis() as u64;
    let bound_backend = tm.current_backend();

    let runs = args.repeat.unwrap_or(1).max(1);
    let mut times_ms: Vec<u64> = Vec::new();
    let mut text = String::new();
    for i in 0..runs {
        // If the model's unload-timeout is "Immediately", transcribe() unloads
        // the engine after each run; reload (untimed) so repeats keep working
        // and the inference timing below stays clean.
        if !tm.is_model_loaded() {
            if let Err(e) = tm.load_model_with_device(&model_id, device_index) {
                eprintln!("error: reload before run {} failed: {}", i + 1, e);
                return 1;
            }
        }
        let t = Instant::now();
        match tm.transcribe(samples.clone()) {
            Ok(out) => text = out,
            Err(e) => {
                eprintln!("error: transcribe failed: {}", e);
                return 1;
            }
        }
        times_ms.push(t.elapsed().as_millis() as u64);
    }
    let best_ms = times_ms.iter().copied().min().unwrap_or(0);
    let rtf = if best_ms > 0 {
        audio_secs / (best_ms as f64 / 1000.0)
    } else {
        0.0
    };

    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "model": model_id,
                "requested_device": requested_device,
                "bound_backend": bound_backend,
                "audio_secs": audio_secs,
                "load_ms": load_ms,
                "transcribe_ms": times_ms,
                "best_ms": best_ms,
                "rtf": rtf,
                "text": text,
            })
        );
    } else {
        println!(
            "model={} device={} backend={} audio={:.2}s load={}ms best={}ms rtf={:.2}x",
            model_id,
            requested_device,
            bound_backend.as_deref().unwrap_or("?"),
            audio_secs,
            load_ms,
            best_ms,
            rtf,
        );
        println!("text: {}", text);
    }
    0
}

/// Console output respects `RUST_LOG`; the file respects the Log Level setting.
/// A headless run's stdout carries only its result, so its logs go to stderr.
fn init_logging(app: &AppHandle, headless: bool) {
    let console_filter = build_console_filter();
    let home = dirs::home_dir().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
    let format = move |out: fern::FormatCallback, message: &std::fmt::Arguments, record: &log::Record| {
        out.finish(format_args!(
            "[{}][{}][{}] {}",
            chrono::Local::now().format("%Y-%m-%d][%H:%M:%S"),
            record.target(),
            record.level(),
            without_home(&message.to_string(), &home)
        ))
    };
    let console = fern::Dispatch::new().filter(move |metadata| console_filter.enabled(metadata));
    let console = if headless {
        console.chain(std::io::stderr())
    } else {
        console.chain(std::io::stdout())
    };
    let mut dispatch = fern::Dispatch::new()
        .format(format)
        // Other crates can log requests, headers or typed text at their finer levels.
        .level(log::LevelFilter::Warn)
        .level_for("handy_app_lib", log::LevelFilter::Trace)
        .chain(console);
    match open_log_file(app) {
        Ok(file) => {
            dispatch = dispatch.chain(
                fern::Dispatch::new()
                    .filter(|metadata| {
                        metadata.level()
                            <= level_filter_from_u8(FILE_LOG_LEVEL.load(Ordering::Relaxed))
                    })
                    .chain(file),
            );
        }
        Err(e) => eprintln!("Couldn't open the log file: {e}"),
    }
    if let Err(e) = dispatch.apply() {
        eprintln!("Couldn't start logging: {e}");
    }
}

/// The home folder's path has the person's name in it.
fn without_home(message: &str, home: &str) -> String {
    if home.len() > 1 { message.replace(home, "~") } else { message.to_string() }
}

/// Opens `multitoad.log`, starting a new one once it passes 500 KB.
// shortcut: checked only at launch, so one long run can grow past it; rotate while running if that happens.
fn open_log_file(app: &AppHandle) -> std::io::Result<std::fs::File> {
    let dir = portable::app_log_dir(app).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("multitoad.log");
    if std::fs::metadata(&path).is_ok_and(|file| file.len() > 500_000) {
        std::fs::rename(&path, dir.join("multitoad.old.log"))?;
    }
    fern::log_file(path)
}

/// Runs what a second launch asked for in the app that is already open.
/// Returns false when it asked for nothing in particular.
fn run_remote_flags(app: &AppHandle, args: &[String]) -> bool {
    let has = |flag: &str| args.iter().any(|arg| arg == flag);
    if has("--toggle-transcription") {
        signal_handle::send_transcription_input(app, "transcribe", "CLI");
    } else if has("--toggle-post-process") {
        signal_handle::send_transcription_input(app, "transcribe_with_post_process", "CLI");
    } else if has("--cancel") {
        utils::cancel_current_operation(app);
    } else if let Some(kind) = args.iter().skip_while(|arg| *arg != "--screenshot").nth(1) {
        take_screenshot(app, kind);
    } else if let Some(path) = args.iter().skip_while(|arg| *arg != "--edit-picture").nth(1) {
        edit_picture(app, path.as_ref());
    } else {
        return false;
    }
    true
}

/// Takes a screenshot by the end of its shortcut's id: "area", "screen", "scroll_up".
fn take_screenshot(app: &AppHandle, kind: &str) {
    #[cfg(target_os = "macos")]
    {
        let id = if kind == "area" { "screenshot".to_string() } else { format!("screenshot_{kind}") };
        match shot::What::from_id(&id) {
            Some(what) => shot::take(app, what),
            None => log::warn!("No screenshot is called that"),
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, kind);
}

fn edit_picture(app: &AppHandle, path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    if let Err(e) = shot::edit_file(app, path) {
        log::warn!("The picture could not be opened: {e:#}");
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, path);
}

/// The one-shot path (`--transcribe-file`, `--list-devices`, `--list-models`).
/// Sets up only what transcription needs: no window, menu bar icon or microphone.
fn run_headless(app: &AppHandle, args: &CliArgs) -> i32 {
    let model_manager =
        Arc::new(ModelManager::new(app).expect("Failed to initialize model manager"));
    let transcription_manager = Arc::new(
        TranscriptionManager::new(app, model_manager.clone())
            .expect("Failed to initialize transcription manager"),
    );
    managers::transcription::report_compute_devices(&transcription_manager);
    app.manage(model_manager);
    app.manage(transcription_manager.clone());
    let code = run_headless_guarded(|| run_headless_transcription(app, args));
    // Unload before exit so the transcription worker shuts down cleanly.
    let _ = transcription_manager.unload_model();
    code
}

/// Draws a screen with made-up data when asked to. See `ui::preview`.
#[cfg(debug_assertions)]
pub fn run_preview() -> bool {
    let asked = std::env::var_os("MULTITOAD_PREVIEW").is_some();
    if asked {
        ui::preview::run();
    }
    asked
}

pub fn run(cli_args: CliArgs) {
    // Avoid ggml-metal residency-set teardown assertions when a native engine
    // outlives the app's shutdown (#1902). This must happen before
    // transcribe-cpp initializes its Metal device. Advanced users can restore
    // upstream residency behavior with HANDY_METAL_RESIDENCY=1.
    #[cfg(target_os = "macos")]
    if std::env::var("HANDY_METAL_RESIDENCY").as_deref() == Ok("1") {
        // ggml treats GGML_METAL_NO_RESIDENCY as presence-based, so remove an
        // inherited value as well when explicitly opting back in.
        std::env::remove_var("GGML_METAL_NO_RESIDENCY");
    } else {
        std::env::set_var("GGML_METAL_NO_RESIDENCY", "1");
    }

    // Pin glibc's dynamic mmap threshold before the first large allocation,
    // so per-dictation transient buffers are returned to the OS on free
    // instead of accumulating in malloc arenas (#1792). No-op off Linux/glibc.
    memory::init_allocator();

    // Detect portable mode before anything else
    portable::init();

    let app = AppHandle::default();
    let headless =
        cli_args.transcribe_file.is_some() || cli_args.list_devices || cli_args.list_models;

    // Hands this launch to the app that is already open. A headless run is
    // always its own process, or it would do nothing while the app is open.
    if !headless
        && !rune::single_instance_with(
            host::APP_ID,
            rune::SingleInstanceOptions::new().macos_bundled(true),
        )
    {
        return;
    }

    init_logging(&app, headless);
    system_languages::log_system_languages();
    app.manage(cli_args.clone());
    app.manage(notices::NoticeStore::default());

    if headless {
        let code = run_headless(&app, &cli_args);
        use std::io::Write;
        let _ = std::io::stdout().flush();
        std::process::exit(code);
    }

    let mut settings = get_settings(&app);
    // --debug lasts for this run only and isn't saved.
    if cli_args.debug {
        settings.debug_mode = true;
        settings.log_level = settings::LogLevel::Trace;
    }
    FILE_LOG_LEVEL.store(
        log::LevelFilter::from(settings.log_level) as u8,
        Ordering::Relaxed,
    );

    let show_window = should_force_show_permissions_window(&app)
        || !tray::starts_hidden(&settings, &cli_args);
    ui::run(app, show_window);
}

/// Starts the engine. Runs on the main thread once the app has launched and
/// the screens are listening.
fn start_engine(app: &AppHandle) {
    let settings = get_settings(app);
    app.manage(TranscriptionCoordinator::new(app.clone()));

    #[cfg(target_os = "macos")]
    secrets::move_plain_keys(app);

    initialize_core_logic(app);
    tray::create(app);

    #[cfg(target_os = "macos")]
    {
        let app = app.clone();
        std::thread::spawn(move || shot::tidy(&app));
    }

    // Secure Input monitor (macOS): detects stuck secure input that silently
    // blocks keyed shortcuts, warns the user, and activates the Carbon
    // fallback. See secure_input.rs and issue #1578.
    secure_input::init(app);

    overlay::update_overlay_enabled_cache(settings.overlay_style != settings::OverlayStyle::None);

    // Pre-warm GPU enumeration in the background: the first listing compiles
    // ggml's Metal library, which would otherwise freeze the first visit to
    // Advanced settings.
    let handle = app.clone();
    std::thread::spawn(move || {
        let tm = handle.state::<Arc<TranscriptionManager>>();
        managers::transcription::report_compute_devices(&tm);
        let _ = managers::transcription::get_available_accelerators(&tm);
    });

    // A first launch with a flag has no running app to hand it to (#2554).
    // Last: recording starts at once and needs everything above.
    let args = app.state::<CliArgs>();
    if args.toggle_transcription {
        signal_handle::send_transcription_input(app, "transcribe", "CLI");
    } else if args.toggle_post_process {
        signal_handle::send_transcription_input(app, "transcribe_with_post_process", "CLI");
    } else if let Some(kind) = &args.screenshot {
        take_screenshot(app, kind);
    } else if let Some(path) = &args.edit_picture {
        edit_picture(app, path);
    }
}

#[cfg(test)]
mod log_tests {
    #[test]
    fn logs_leave_out_the_home_folder() {
        assert_eq!(super::without_home("Saved /Users/sam/a.wav in /Users/sam", "/Users/sam"), "Saved ~/a.wav in ~");
        assert_eq!(super::without_home("Saved /a.wav", ""), "Saved /a.wav");
    }
}
