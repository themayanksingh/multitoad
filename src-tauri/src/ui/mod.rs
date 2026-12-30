//! Everything on screen, drawn with Rune.

mod bar;
mod fix_text;
mod history;
mod keys;
mod models;
mod pages;
mod panel;
#[cfg(debug_assertions)]
pub mod preview;
mod setup;
#[cfg(target_os = "macos")]
mod shots;
mod talk;
pub mod theme;
pub mod window;

use rune::{App, AppSpec, Chrome};

use crate::host::AppHandle;
use window::Window;

pub type Handle = rune::AppHandle<Window>;

/// Brings the window to the front, with its Dock icon.
fn show(window: &Handle) {
    window.open();
    come_forward(window);
}

/// Shows the Dock icon and makes this the app in front. macOS only lets an app do that by itself
/// after a press it saw, and our shortcuts are heard through Accessibility, so Rune's own request
/// is refused and the window would open behind the app in use.
pub fn come_forward(window: &Handle) {
    window.set_dock_icon(true);
    #[cfg(target_os = "macos")]
    window.update(|_, _| {
        if let Some(main) = objc2::MainThreadMarker::new() {
            #[allow(deprecated)] // `activate` is the call that is refused.
            objc2_app_kit::NSApplication::sharedApplication(main).activateIgnoringOtherApps(true);
        }
    });
}

/// With every window closed, the menu bar icon is enough.
pub fn leave_dock(app: &AppHandle, window: &Handle) {
    #[cfg(target_os = "macos")]
    if crate::shot::editor_is_open() {
        return;
    }
    #[cfg(target_os = "macos")]
    if crate::rewrite::PANEL_OPEN.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if crate::tray::tray_enabled_for(app) {
        window.set_dock_icon(false);
    }
}

/// Runs the app until it quits.
pub fn run(app: AppHandle, show_window: bool) {
    let spec = AppSpec {
        min_size: Some((680.0, 480.0)),
        ..AppSpec::without_init(crate::host::APP_NAME, (820.0, 640.0), window::view)
    };
    let state = app.clone();
    let mut ui = App::new_with(spec, move || Window::new(state))
        .args([])
        .keep_running()
        .standard_menus()
        .chrome(Chrome {
            full_size_content: true,
            traffic_lights: Some((16.0, 17.0)),
            drag_regions: true,
        })
        .on_close(|s, _| {
            s.stop_capture();
            s.playing = None;
            if let Some(window) = &s.handle {
                leave_dock(&s.app, window);
            }
        })
        .on_reopen(|s, _, _| {
            crate::tray::recreate_tray_icon(&s.app);
            if let Some(window) = &s.handle {
                show(window);
            }
            true
        })
        .on_open_args(|s, launch, _| {
            let args = launch.args.iter().map(|arg| arg.to_string_lossy().into_owned());
            if crate::run_remote_flags(&s.app, &args.collect::<Vec<_>>()) {
                return;
            }
            crate::tray::recreate_tray_icon(&s.app);
            if let Some(window) = &s.handle {
                show(window);
            }
        });
    if !show_window {
        ui = ui.windowless();
    }
    let bar = ui.overlay(bar::spec(), bar::Bar::new(app.clone()));
    #[cfg(target_os = "macos")]
    let thumb = {
        let (spec, state) = crate::shot::overlay(app.clone());
        ui.overlay(spec, state)
    };
    let events = app.clone();
    let window = ui.handle();
    #[cfg(target_os = "macos")]
    {
        let id = bar.clone();
        crate::shot::hide_from_pictures(move || id.window_number());
        crate::shot::connect(&app, window.clone(), thumb);
    }
    let main = window.clone();
    app.listen(move |event, payload| {
        bar::on_event(&bar, &events, event, payload);
        match event {
            "show-main-window" => show(&window),
            "quit" => window.quit(),
            "open-rewrite-panel" => panel::open(&events, &window),
            "close-rewrite-panel" => panel::close(),
            // These come many times a second and only the bar shows them.
            "mic-level" | "stream-text-event" => {}
            _ => {
                let (event, payload) = (event.to_string(), payload.clone());
                window.update(move |s, _| s.on_event(&event, &payload));
            }
        }
    });
    // Queued from another thread, so it runs once the app has launched.
    std::thread::spawn(move || {
        let engine = app.clone();
        let _ = app.run_on_main_thread(move || {
            crate::start_engine(&engine);
            if !show_window {
                leave_dock(&engine, &main);
            }
            let window = main.clone();
            main.update(move |s, _| {
                s.handle = Some(window.clone());
                if s.start() {
                    show(&window);
                }
            });
        });
    });
    ui.run();
}
