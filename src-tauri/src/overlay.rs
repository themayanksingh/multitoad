//! What the live-words bar should show. The bar itself is drawn in
//! `ui::bar`; this decides when it shows and tells it through events.

use crate::host::AppHandle;
use crate::notices::Notice;
use crate::settings::{self, OverlayStyle};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a notice holds before the bar fades it.
const NOTICE_HOLD: Duration = Duration::from_secs(4);

/// The bar redraws at most this often from the microphone level.
const EMIT_THROTTLE_MS: u64 = 33;
static LAST_MIC_LEVEL_EMIT: AtomicU64 = AtomicU64::new(0);

/// Bumped every time the bar is shown, so a notice's delayed hide can't take
/// down a session that started in the meantime.
static OVERLAY_SHOW_GENERATION: AtomicU64 = AtomicU64::new(0);

/// The show generation of the latest notice; it's on screen while this matches
/// `OVERLAY_SHOW_GENERATION`.
static OVERLAY_NOTICE_GENERATION: AtomicU64 = AtomicU64::new(u64::MAX);

/// Set while the bar shows a recording or transcribing session.
static OVERLAY_SESSION_SHOWING: AtomicBool = AtomicBool::new(false);

/// Kept in sync with `overlay_style`, so the audio path (about 30 times a
/// second) doesn't read settings.
static OVERLAY_ENABLED: AtomicBool = AtomicBool::new(false);

fn show_overlay_state(app: &AppHandle, state: &str) {
    if settings::get_settings(app).overlay_style == OverlayStyle::None {
        return;
    }
    OVERLAY_SESSION_SHOWING.store(true, Ordering::SeqCst);
    OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst);
    let _ = app.emit("show-overlay", state);
}

/// The microphone has delivered its first sound.
pub fn emit_recording_ready(app: &AppHandle) {
    if OVERLAY_ENABLED.load(Ordering::Relaxed) {
        let _ = app.emit("recording-ready", ());
    }
}

pub fn show_recording_overlay(app: &AppHandle) {
    show_overlay_state(app, "recording");
}

/// Shows the larger bar with live words.
pub fn show_streaming_overlay(app: &AppHandle) {
    show_overlay_state(app, "streaming");
}

pub fn show_transcribing_overlay(app: &AppHandle) {
    show_overlay_state(app, "transcribing");
}

pub fn show_processing_overlay(app: &AppHandle) {
    show_overlay_state(app, "processing");
}

/// Says how a text fix is going. It shows even when the dictation bar is off: nothing else
/// tells the person that their text is being worked on.
pub fn show_fixing(app: &AppHandle, words: &str) {
    OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst);
    let _ = app.emit("fixing-text", words);
}

/// A result of a text fix, for a moment.
pub fn show_fixed(app: &AppHandle, words: &str) {
    let generation = OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = app.emit("fixed-text", words);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        if OVERLAY_SHOW_GENERATION.load(Ordering::SeqCst) == generation {
            hide_recording_overlay(&app);
        }
    });
}

/// Shows `notice` in place of the session's bar and fades it after
/// [`NOTICE_HOLD`] unless something newer has shown. With the bar off, it
/// still hides the session's bar in case the setting changed mid-session.
pub fn show_overlay_notice(app: &AppHandle, notice: &Notice) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        hide_recording_overlay(app);
        return;
    }
    OVERLAY_SESSION_SHOWING.store(false, Ordering::SeqCst);
    let generation = OVERLAY_SHOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    OVERLAY_NOTICE_GENERATION.store(generation, Ordering::SeqCst);
    let _ = app.emit("overlay-notice", notice);

    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(NOTICE_HOLD);
        if OVERLAY_SHOW_GENERATION.load(Ordering::SeqCst) == generation {
            hide_recording_overlay(&app);
        }
    });
}

/// Hides the notice early, unless a new session has replaced it.
pub fn dismiss_overlay_notice(app: &AppHandle) {
    let shown = OVERLAY_SHOW_GENERATION.load(Ordering::SeqCst);
    if OVERLAY_NOTICE_GENERATION.load(Ordering::SeqCst) == shown {
        hide_recording_overlay(app);
    }
}

pub fn is_session_showing() -> bool {
    OVERLAY_SESSION_SHOWING.load(Ordering::SeqCst)
}

pub fn update_overlay_position(app: &AppHandle) {
    let _ = app.emit("overlay-position", ());
}

/// Fades the bar out, whatever the settings: they may have changed mid-session.
pub fn hide_recording_overlay(app: &AppHandle) {
    OVERLAY_SESSION_SHOWING.store(false, Ordering::SeqCst);
    let _ = app.emit("hide-overlay", ());
}

pub fn update_overlay_enabled_cache(enabled: bool) {
    OVERLAY_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn emit_levels(app: &AppHandle, levels: &[f32]) {
    if !OVERLAY_ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if now.saturating_sub(LAST_MIC_LEVEL_EMIT.load(Ordering::Relaxed)) < EMIT_THROTTLE_MS {
        return;
    }
    LAST_MIC_LEVEL_EMIT.store(now, Ordering::Relaxed);
    let _ = app.emit("mic-level", levels);
}
