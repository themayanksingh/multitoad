//! The bar that shows while you talk: a small pill, or a panel with live words.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::{
    col, el, icon, rich, row, text, Curve, Cx, DisplayTarget, Easing, El, Live, OverlayHandle,
    OverlayInput, OverlayOptions, OverlaySpec, ScreenEdge, ScrollSpec, Span,
};
use rune_kit::Spinner;
use serde_json::Value;

use super::theme;
use crate::host::AppHandle;
use crate::managers::transcription::{
    StreamPhase, StreamPhaseEvent, StreamTextEvent, StreamWorkKind,
};
use crate::notices::{Notice, NoticeLevel};
use crate::settings::{self, OverlayPosition, Theme};

const WAVE_BARS: usize = 9;
const ROW_HEIGHT: f32 = 40.0;
const TEXT_HEIGHT: f32 = 64.0;
const OPEN_WIDTH: f32 = 392.0;
const SIZE: (f32, f32) = (OPEN_WIDTH, ROW_HEIGHT + TEXT_HEIGHT + 16.0);
/// Below the menu bar, or above the bottom edge.
const TOP_MARGIN: f32 = if cfg!(target_os = "macos") { 46.0 } else { 4.0 };
const BOTTOM_MARGIN: f32 = if cfg!(target_os = "macos") { 15.0 } else { 40.0 };
/// A model load is only worth mentioning once it has run this long.
const SLOW_LOAD: Duration = Duration::from_secs(2);
const MORPH: Curve = Curve::tween(0.46, Easing::EASE_OUT);

#[derive(Clone, Copy, Default, PartialEq, Debug)]
enum Mode {
    #[default]
    Recording,
    Streaming,
    Transcribing,
    Processing,
    /// Fixing the selected text; `Bar::fixing` says how it goes.
    Fixing,
}

pub struct Bar {
    app: AppHandle,
    theme: Theme,
    top: bool,
    mode: Mode,
    notice: Option<Notice>,
    fixing: String,
    fixed: bool,
    /// The microphone is taking longer than usual to start.
    slow_mic: bool,
    /// The microphone has delivered sound; until then the bar looks inactive.
    ready: bool,
    levels: [f32; 16],
    bars: [Live<f32>; WAVE_BARS],
    words: StreamTextEvent,
    working: bool,
    work: StreamWorkKind,
    seconds: u32,
    loading: bool,
    load_slow: bool,
    /// Keeps the panel open after a slow load, so it doesn't close and reopen.
    held_open: bool,
    /// Bumped per session and per load, to stop timers of an earlier one.
    session: u64,
    load: u64,
}

impl Bar {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            theme: Theme::System,
            top: false,
            mode: Mode::default(),
            notice: None,
            fixing: String::new(),
            fixed: false,
            slow_mic: false,
            ready: false,
            levels: [0.0; 16],
            bars: std::array::from_fn(|_| Live::new(3.0)),
            words: StreamTextEvent {
                committed: String::new(),
                tentative: String::new(),
            },
            working: false,
            work: StreamWorkKind::Transcribing,
            seconds: 0,
            loading: false,
            load_slow: false,
            held_open: false,
            session: 0,
            load: 0,
        }
    }

    fn show(&mut self, mode: Mode, session: u64) {
        self.mode = mode;
        self.notice = None;
        if matches!(mode, Mode::Recording | Mode::Streaming) {
            self.session = session;
            self.ready = false;
            self.slow_mic = false;
            self.seconds = 0;
            self.set_levels(&[]);
            self.levels = [0.0; 16];
            self.bars.iter().for_each(|bar| {
                bar.set(3.0);
            });
            self.clear_words();
            self.working = false;
            self.work = StreamWorkKind::Transcribing;
            self.held_open = self.load_slow;
        }
    }

    fn clear_words(&mut self) {
        self.words.committed.clear();
        self.words.tentative.clear();
    }

    fn set_levels(&mut self, new: &[f32]) {
        for (index, level) in self.levels.iter_mut().enumerate() {
            *level = *level * 0.7 + new.get(index).copied().unwrap_or(0.0) * 0.3;
            if let Some(bar) = self.bars.get(index) {
                bar.set((3.0 + level.max(0.0).powf(0.7) * 15.0).clamp(3.0, 18.0));
            }
        }
    }

    fn has_words(&self) -> bool {
        !self.words.committed.is_empty() || !self.words.tentative.is_empty()
    }

    fn loading_note(&self) -> bool {
        self.load_slow && !self.working && !self.has_words() && self.notice.is_none()
    }

    /// Explains a notice where the words would be, when there are none.
    fn notice_note(&self) -> Option<String> {
        let notice = self.notice.as_ref()?;
        if self.mode != Mode::Streaming {
            return None;
        }
        notice
            .code
            .explanation()
            .map(str::to_string)
            .or_else(|| notice.detail.clone())
    }

    fn open(&self) -> bool {
        self.mode == Mode::Streaming
            && if self.notice.is_some() {
                self.has_words() || self.notice_note().is_some()
            } else {
                self.has_words() || self.loading_note() || (self.held_open && !self.working)
            }
    }

    /// What the spinner says, or None while listening.
    fn work_label(&self) -> Option<&str> {
        let processing = match self.mode {
            Mode::Fixing => return Some(&self.fixing),
            Mode::Recording | Mode::Streaming if !self.ready && self.slow_mic && !self.working => {
                return Some("Starting microphone…")
            }
            Mode::Recording => return None,
            Mode::Streaming if !self.working => return None,
            Mode::Streaming => self.work == StreamWorkKind::Polishing,
            Mode::Transcribing => false,
            Mode::Processing => true,
        };
        Some(match (processing, self.loading) {
            (true, _) => "Cleaning up text…",
            (false, true) => "Loading speech model…",
            (false, false) => "Typing…",
        })
    }
}

pub fn spec() -> OverlaySpec<Bar> {
    OverlaySpec::new("bar", SIZE, view)
        .edge(ScreenEdge::Bottom)
        .margin(BOTTOM_MARGIN)
        .options(OverlayOptions {
            display: DisplayTarget::UnderPointer,
            // Clicks beside the pill reach the app under it.
            input: OverlayInput::Regions,
            ..OverlayOptions::default()
        })
}

/// Applies an engine event. Runs on whichever thread sent it.
pub fn on_event(bar: &OverlayHandle<Bar>, app: &AppHandle, event: &str, payload: &Value) {
    static SESSION: AtomicU64 = AtomicU64::new(0);
    fn read<T: serde::de::DeserializeOwned>(value: &Value) -> Option<T> {
        serde_json::from_value(value.clone()).ok()
    }

    match event {
        "show-overlay" => {
            let mode = match payload.as_str() {
                Some("streaming") => Mode::Streaming,
                Some("transcribing") => Mode::Transcribing,
                Some("processing") => Mode::Processing,
                _ => Mode::Recording,
            };
            let session = SESSION.fetch_add(1, Ordering::SeqCst) + 1;
            place(bar, app);
            bar.update(move |s, _| s.show(mode, session));
            bar.fade_in(Duration::from_millis(200));
            if matches!(mode, Mode::Recording | Mode::Streaming) {
                let bar = bar.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(600));
                    bar.update(move |s, _| s.slow_mic = s.session == session);
                });
            }
        }
        "fixing-text" | "fixed-text" => {
            let words = payload.as_str().unwrap_or_default().to_string();
            let fixed = event == "fixed-text";
            place(bar, app);
            bar.update(move |s, _| {
                s.show(Mode::Fixing, 0);
                (s.fixing, s.fixed) = (words, fixed);
            });
            bar.fade_in(Duration::from_millis(200));
        }
        "overlay-notice" => {
            let Some(notice) = read::<Notice>(payload) else {
                return;
            };
            place(bar, app);
            bar.update(move |s, _| s.notice = Some(notice));
            bar.fade_in(Duration::from_millis(200));
        }
        "hide-overlay" => {
            bar.update(|s, _| s.session = 0);
            bar.fade_out(Duration::from_millis(240));
        }
        "overlay-position" => place(bar, app),
        "recording-ready" => {
            let session = SESSION.load(Ordering::SeqCst);
            bar.update(|s, _| s.ready = true);
            tick(bar.clone(), session);
        }
        "mic-level" => {
            if let Some(levels) = read::<Vec<f32>>(payload) {
                bar.update(move |s, _| s.set_levels(&levels));
            }
        }
        "stream-text-event" => {
            if let Some(words) = read(payload) {
                bar.update(move |s, _| s.words = words);
            }
        }
        "stream-phase-event" => {
            if let Some(phase) = read::<StreamPhaseEvent>(payload) {
                bar.update(move |s, _| {
                    s.working = phase.phase == StreamPhase::Working;
                    s.work = phase.kind.unwrap_or(s.work);
                });
            }
        }
        // Every load that starts ends with one of the other two.
        "model-state-changed" => match payload["event_type"].as_str() {
            Some("loading_started") => {
                static LOAD: AtomicU64 = AtomicU64::new(0);
                let load = LOAD.fetch_add(1, Ordering::SeqCst) + 1;
                bar.update(move |s, _| {
                    s.load = load;
                    s.loading = true;
                    s.load_slow = false;
                });
                let bar = bar.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(SLOW_LOAD);
                    bar.update(move |s, _| {
                        if s.loading && s.load == load {
                            s.load_slow = true;
                            s.held_open = true;
                        }
                    });
                });
            }
            Some("loading_completed" | "loading_failed") => bar.update(|s, _| {
                s.loading = false;
                s.load_slow = false;
            }),
            _ => {}
        },
        _ => {}
    }
}

fn place(bar: &OverlayHandle<Bar>, app: &AppHandle) {
    let settings = settings::get_settings(app);
    let top = settings.overlay_position == OverlayPosition::Top;
    if top {
        bar.place(ScreenEdge::Top, TOP_MARGIN);
    } else {
        bar.place(ScreenEdge::Bottom, BOTTOM_MARGIN);
    }
    bar.update(move |s, _| {
        s.top = top;
        s.theme = settings.theme;
    });
}

/// Counts seconds until another session starts or this one hides.
fn tick(bar: OverlayHandle<Bar>, session: u64) {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    let running = Arc::new(AtomicBool::new(true));
    std::thread::spawn(move || {
        while running.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(1));
            let running = running.clone();
            bar.update(move |s, _| {
                if s.session == session && !s.working {
                    s.seconds += 1;
                } else {
                    running.store(false, Ordering::SeqCst);
                }
            });
        }
    });
}

pub fn view(s: &Bar, cx: &mut Cx<Bar>) -> El {
    let dark = theme::is_dark(s.theme, cx.system_dark());
    let k = theme::kit(dark);
    let open = s.open();
    let working = s.work_label().is_some();
    let width = match (&s.notice, open) {
        (_, true) => OPEN_WIDTH,
        (Some(notice), _) => {
            // The label's own width isn't known here: about 6.6 points a letter.
            (notice.code.title().len() as f32 * 6.6 + 60.0).min(OPEN_WIDTH)
        }
        _ if s.mode == Mode::Fixing => (s.fixing.chars().count() as f32 * 6.6 + 104.0).min(OPEN_WIDTH),
        _ if working => 230.0,
        _ if s.mode == Mode::Streaming => 184.0,
        _ => 172.0,
    };

    let mut parts = vec![words(s, dark, open), control_row(s, dark, open)];
    if s.top {
        parts.reverse();
    }
    let mut card = col()
        .key("card")
        .hit()
        .animated_width(width, MORPH)
        .radius(if open { 16.0 } else { ROW_HEIGHT / 2.0 })
        .clip_rounded(if open { 16.0 } else { ROW_HEIGHT / 2.0 })
        .fill(k.c.page)
        .border(1.0, k.c.border_base)
        .children(parts);
    if s.notice.is_some() {
        card = card
            .role("button")
            .label("Dismiss")
            .on_press(|s: &mut Bar| crate::overlay::dismiss_overlay_notice(&s.app));
    }
    let stage = col().key("stage").w_full().h_full();
    let card = row().w_full().justify_center().child(card);
    if s.top {
        stage.child(card)
    } else {
        stage.justify_end().child(card)
    }
}

/// More than the bar has room for.
const SHOWN: usize = 600;

/// The last words of `text`, about `most` bytes of them.
fn end_of(text: &str, most: usize) -> &str {
    let Some(from) = text.len().checked_sub(most) else { return text };
    match text.char_indices().find(|(i, c)| *i >= from && c.is_whitespace()) {
        Some((i, _)) => text[i..].trim_start(),
        None => "",
    }
}

fn words(s: &Bar, dark: bool, open: bool) -> El {
    let k = theme::kit(dark);
    let mut style = k.ty.body;
    style.size = 15.0;
    style.line_height = 20.0;

    let content = if let Some(note) = s.notice_note() {
        text(note).font(k.ty.body).color(k.c.text_muted).w_full().wrap()
    } else if s.loading_note() {
        text("Loading speech model…").font(style).color(k.c.text_muted)
    } else {
        // Only the latest lines fit, and a long dictation would be laid out again for every word.
        let tentative = end_of(s.words.tentative.trim(), SHOWN);
        let committed = end_of(s.words.committed.trim(), SHOWN.saturating_sub(tentative.len()));
        let mut line = committed.to_string();
        if !committed.is_empty() && !tentative.is_empty() {
            line.push(' ');
        }
        let settled = line.len();
        line.push_str(tentative);
        let mut spans = vec![Span::new(settled, line.len()).color(k.c.text_muted)];
        if !s.working && s.notice.is_none() {
            let end = line.len();
            line.push_str(" ▏");
            spans.push(Span::new(end, line.len()).color(k.c.bg_accent));
        }
        rich(line, spans).font(style).color(k.c.text_base).w_full()
    };
    // Keeps its full width while the card grows, so the words don't rewrap.
    el().key("words")
        .animated_height_auto(open, MORPH)
        .child(
            col()
                .key("scroll")
                .w(OPEN_WIDTH - 2.0)
                .max_h(TEXT_HEIGHT)
                .scroll(ScrollSpec::stick_bottom())
                .scroll_edge_fade(18.0)
                .px(14.0)
                .pt(if s.top { 2.0 } else { 10.0 })
                .pb(if s.top { 10.0 } else { 0.0 })
                .child(content),
        )
}

fn control_row(s: &Bar, dark: bool, open: bool) -> El {
    let k = theme::kit(dark);
    let base = row().key("row").h(ROW_HEIGHT - 2.0).w_full().px(10.0).center_y();
    if let Some(notice) = &s.notice {
        let color = match notice.level {
            NoticeLevel::Error => theme::error(dark),
            NoticeLevel::Warning => theme::warning(dark),
        };
        return base
            .justify_center()
            .gap(7.0)
            .child(icon(&theme::NOTICE, 16.0).color(color))
            .child(
                text(notice.code.title())
                    .font(k.ty.small)
                    .color(k.c.text_base)
                    .truncate(),
            );
    }

    let side = || row().w(if open { 66.0 } else { 44.0 }).center_y();
    let label = s.work_label();
    let left = side().pl(5.0).child(match label {
        Some(_) if s.mode == Mode::Fixing && s.fixed => icon(&theme::CHECK, 14.0).color(k.c.bg_accent),
        Some(_) => Spinner::new().size(14.0).color(k.c.bg_accent).build(k),
        None => el()
            .size(7.0, 7.0)
            .radius(3.5)
            .fill(if s.ready { k.c.bg_accent } else { k.c.text_faint }),
    });
    let middle = match label {
        Some(label) => text(label.to_string()).font(k.ty.small).color(k.c.text_muted).role("status").truncate(),
        None => row().h(18.0).gap(3.0).center_y().children(s.bars.iter().map(|level| {
            el().w(3.0)
                .live_height(level)
                .radius(1.5)
                .fill(if s.ready { k.c.bg_accent } else { k.c.text_faint })
        })),
    };
    let mut right = side().justify_end().gap(8.0);
    if open && label.is_none() {
        right = right.child(
            text(format!("{}:{:02}", s.seconds / 60, s.seconds % 60))
                .font(k.ty.small)
                .color(k.c.text_muted),
        );
    }
    let cancel = el()
        .key("cancel")
        .role("button")
        .label(if s.mode == Mode::Fixing { "Stop fixing text" } else { "Cancel dictation" })
        .size(28.0, 28.0)
        .radius(14.0)
        .center()
        .hover(k.c.hover)
        .on_press(|s: &mut Bar| {
            if s.mode == Mode::Fixing {
                return crate::rewrite::cancel();
            }
            let app = s.app.clone();
            // Stopping can wait for the microphone, so not on the main thread.
            std::thread::spawn(move || {
                crate::commands::cancel_operation(app);
            });
        })
        .child(icon(&theme::CLOSE, 13.0).color(k.c.text_muted));
    base.justify_between()
        .child(left)
        .child(middle)
        .child(right.children((!s.fixed || s.mode != Mode::Fixing).then_some(cancel)))
}

#[cfg(debug_assertions)]
pub const SCENES: &[(&str, fn(&mut Bar))] = &[
    ("bar-pill", |s| {
        s.ready = true;
        s.set_levels(&[0.9, 0.6, 1.0, 0.4, 0.8, 1.0, 0.5, 0.3, 0.7]);
        s.set_levels(&[0.9, 0.6, 1.0, 0.4, 0.8, 1.0, 0.5, 0.3, 0.7]);
    }),
    ("bar-live", |s| {
        s.show(Mode::Streaming, 1);
        s.ready = true;
        s.seconds = 7;
        s.set_levels(&[0.9, 0.6, 1.0, 0.4, 0.8, 1.0, 0.5, 0.3, 0.7]);
        s.words.committed = "Can we move the garden meeting to four on".into();
        s.words.tentative = "Thursday? I'll bring the seeds.".into();
    }),
    ("bar-working", |s| s.show(Mode::Transcribing, 1)),
    ("bar-loading", |s| {
        s.load_slow = true;
        s.show(Mode::Streaming, 1);
    }),
    ("bar-fixing", |s| {
        s.show(Mode::Fixing, 0);
        s.fixing = "Waiting for DeepSeek…".into();
    }),
    ("bar-fixed", |s| {
        s.show(Mode::Fixing, 0);
        (s.fixing, s.fixed) = (crate::rewrite::NO_CHANGES.into(), true);
    }),
    ("bar-notice", |s| {
        s.notice = Some(Notice::new(
            crate::notices::NoticeCode::MicPermissionDenied,
            crate::notices::NoticeSource::Dictation,
        ));
    }),
    ("bar-live-notice", |s| {
        s.show(Mode::Streaming, 1);
        s.notice = Some(Notice::new(
            crate::notices::NoticeCode::MicrophoneSilent,
            crate::notices::NoticeSource::Dictation,
        ));
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notices::{NoticeCode, NoticeSource};

    #[test]
    fn the_bar_opens_for_words_and_says_what_it_is_doing() {
        let mut bar = Bar::new(AppHandle::default());
        bar.show(Mode::Streaming, 1);
        assert!(!bar.open());
        assert_eq!(bar.work_label(), None);

        bar.words.tentative = "hello".to_string();
        assert!(bar.open());
        bar.working = true;
        assert!(bar.open());
        assert_eq!(bar.work_label(), Some("Typing…"));
        bar.work = StreamWorkKind::Polishing;
        assert_eq!(bar.work_label(), Some("Cleaning up text…"));

        bar.show(Mode::Streaming, 2);
        assert!(!bar.has_words() && !bar.open());
        bar.load_slow = true;
        assert!(bar.open() && bar.loading_note());
    }

    #[test]
    fn a_notice_is_explained_only_where_there_is_room() {
        let mut bar = Bar::new(AppHandle::default());
        let notice = Notice::new(NoticeCode::PasteFailed, NoticeSource::Dictation);
        bar.show(Mode::Recording, 1);
        bar.notice = Some(notice.clone());
        assert!(!bar.open());
        bar.show(Mode::Streaming, 2);
        assert!(bar.notice.is_none());
        bar.notice = Some(notice);
        assert!(bar.open() && bar.notice_note().is_some());
        bar.words.committed = "hello".into();
        assert!(bar.notice_note().is_some(), "a problem shows over the words");
    }

    #[test]
    fn long_dictation_shows_its_end() {
        assert_eq!(end_of("one two", 600), "one two");
        assert_eq!(end_of("one two three", 6), "three");
        assert_eq!(end_of("नमस्ते दुनिया", 20), "दुनिया");
        assert_eq!(end_of("one", 0), "");
    }
}
