//! Draws one screen with made-up data, for checking it without the engine:
//! `MULTITOAD_PREVIEW=1 multitoad --snap out.png --scene bar-live`.

use rune::{App, AppSpec, Color, Cx, El};

use rune::privacy::PermissionStatus;

use super::bar::{self, Bar};
use super::setup::Allowed;
use super::window::{self, Confirm, KeyState, Page, Window};
use crate::commands::audio::AudioDevice;
use crate::host::AppHandle;
use crate::managers::history::HistoryEntry;
use crate::managers::model::{DownloadProgress, ModelInfo, ModelSource};
use crate::notices::{Notice, NoticeCode, NoticeSource};
use crate::settings::Theme;

fn bar_view(s: &Bar, cx: &mut Cx<Bar>) -> El {
    bar::view(s, cx).fill(Color::srgb(0xc9d2c0)).padding(8.0)
}

/// Set to `window` for the settings window, and to anything else for the bar.
const WHICH: &str = "MULTITOAD_PREVIEW";

fn theme() -> Option<Theme> {
    let theme = std::env::var("MULTITOAD_PREVIEW_THEME").ok()?;
    Some(if theme == "light" { Theme::Light } else { Theme::Dark })
}

pub fn run() {
    // Never the real settings.
    std::env::set_var(
        "MULTITOAD_DATA_DIR",
        std::env::temp_dir().join(format!("multitoad-preview-{}", std::process::id())),
    );
    if let Some(theme) = theme() {
        let app = AppHandle::default();
        let mut settings = crate::settings::get_settings(&app);
        settings.theme = theme;
        crate::settings::write_settings(&app, settings);
    }
    if std::env::var(WHICH).is_ok_and(|which| which == "window") {
        let spec = AppSpec {
            scenes: PAGES,
            ..AppSpec::new("Preview", (820.0, 640.0), made_up, window::view)
        };
        return App::new(spec).run();
    }
    if std::env::var(WHICH).is_ok_and(|which| which == "panel") {
        let state = || super::panel::Panel::new(AppHandle::default());
        let spec = AppSpec {
            scenes: super::panel::SCENES,
            ..AppSpec::new("Preview", (600.0, 440.0), state, super::panel::view)
        };
        return App::new(spec).run();
    }
    #[cfg(target_os = "macos")]
    if std::env::var(WHICH).is_ok_and(|which| which.starts_with("shot")) {
        return crate::shot::preview::run();
    }
    let spec = AppSpec {
        scenes: bar::SCENES,
        ..AppSpec::new("Preview", (420.0, 150.0), || Bar::new(AppHandle::default()), bar_view)
    };
    App::new(spec).run();
}

const PAGES: &[(&str, fn(&mut Window))] = &[
    ("general", |s| s.page = Page::General),
    ("general-new", |s| {
        s.page = Page::General;
        new_mac(s);
    }),
    ("talk", |s| s.page = Page::Talk),
    ("talk-new", |s| {
        s.page = Page::Talk;
        new_mac(s);
    }),
    ("talk-choose", |s| {
        s.page = Page::Talk;
        new_mac(s);
        s.allowed.microphone = PermissionStatus::Granted;
        s.all_models = true;
    }),
    ("talk-languages", |s| {
        s.page = Page::Talk;
        new_mac(s);
        s.settings.spoken_languages.clear();
    }),
    ("talk-loading", |s| {
        s.page = Page::Talk;
        new_mac(s);
        s.downloads = download();
    }),
    ("talk-ready", |s| {
        s.page = Page::Talk;
        s.setting_up = true;
    }),
    ("talk-more", |s| {
        s.page = Page::Talk;
        s.more = ["talk-recording", "talk-recognition", "talk-insertion"].into();
    }),
    ("talk-models", |s| {
        s.page = Page::Talk;
        s.more = ["talk-models"].into();
        s.downloads = download();
    }),
    ("talk-ai", |s| {
        s.page = Page::Talk;
        s.settings.post_process_enabled = true;
        s.more = ["prompt"].into();
    }),
    ("fix", |s| s.page = Page::FixText),
    ("fix-new", |s| {
        s.page = Page::FixText;
        new_mac(s);
    }),
    ("fix-tool", |s| {
        s.page = Page::FixText;
        s.tool = s.settings.rewrite_tools.first().map(|tool| tool.id.clone());
    }),
    ("fix-added", |s| key_state(s, None)),
    ("fix-checking", |s| key_state(s, Some(KeyState::Checking(1)))),
    ("fix-works", |s| {
        key_state(s, Some(KeyState::Works));
        s.ai_models.insert("deepseek".into(), Ok(vec!["deepseek-v4-flash".into(), "deepseek-v4-pro".into()]));
    }),
    ("fix-refused", |s| key_state(s, Some(KeyState::Refused("DeepSeek didn't accept your API key.".into())))),
    ("fix-plain", |s| {
        key_state(s, None);
        s.settings.post_process_api_keys.insert("deepseek".into(), "made-up".into());
    }),
    ("fix-server", |s| {
        s.page = Page::FixText;
        for tool in &mut s.settings.rewrite_tools {
            tool.provider_id = "custom".into();
        }
        s.settings.post_process_api_keys.insert("custom".into(), crate::secrets::SAVED.into());
        s.settings.post_process_key_servers.insert("custom".into(), "https://ai.example.com".into());
    }),
    ("fix-change", |s| {
        key_state(s, None);
        s.changing.insert("deepseek".into());
    }),
    ("fix-saving", |s| {
        key_state(s, None);
        s.saving.insert("deepseek".into());
    }),
    #[cfg(target_os = "macos")]
    ("shots", |s| s.page = Page::Screenshots),
    #[cfg(target_os = "macos")]
    ("shots-new", |s| {
        s.page = Page::Screenshots;
        new_mac(s);
    }),
    #[cfg(target_os = "macos")]
    ("shots-more", |s| {
        s.page = Page::Screenshots;
        s.more = ["shot-keys", "shot-files", "shot-taking", "shot-text", "shot-measuring"].into();
    }),
    ("history", |s| s.page = Page::History),
    ("history-storage", |s| {
        s.page = Page::History;
        s.more = ["history-storage"].into();
    }),
    ("history-empty", |s| {
        s.page = Page::History;
        s.history = Some(Vec::new());
    }),
    #[cfg(target_os = "macos")]
    ("history-shots", |s| {
        s.page = Page::History;
        s.shots.open = true;
    }),
    ("advanced", |s| s.page = Page::Advanced),
    ("about", |s| s.page = Page::About),
    ("trouble", |s| {
        s.notices = vec![Notice::new(
            NoticeCode::MicPermissionDenied,
            NoticeSource::Dictation,
        )];
        s.message = Some("Couldn't reach the AI provider: the connection timed out.".to_string());
    }),
    ("confirm", |s| {
        s.page = Page::History;
        s.confirm = Some(Confirm {
            title: "Delete this recording?".to_string(),
            body: "Its text and sound are removed from this computer.".to_string(),
            action: "Delete",
            run: std::rc::Rc::new(|_| {}),
        });
    }),
];

fn key_state(s: &mut Window, state: Option<KeyState>) {
    s.page = Page::FixText;
    s.settings.post_process_api_keys.insert("deepseek".into(), crate::secrets::SAVED.into());
    if let Some(state) = state {
        s.keys.insert("deepseek".into(), state);
    }
}

/// Nothing allowed and nothing downloaded yet.
fn new_mac(s: &mut Window) {
    s.allowed = Allowed {
        microphone: PermissionStatus::NotDetermined,
        accessibility: PermissionStatus::Denied,
        screen: PermissionStatus::Denied,
    };
    s.setting_up = true;
    s.settings.selected_model.clear();
    for model in &mut s.models {
        model.is_downloaded = false;
    }
}

fn download() -> std::collections::HashMap<String, DownloadProgress> {
    let progress = DownloadProgress {
        model_id: "tinyasr-hi".to_string(),
        downloaded: 12_000_000,
        total: 29_000_000,
        percentage: 41.8,
        bytes_per_sec: Some(9_500_000.0),
    };
    [(progress.model_id.clone(), progress)].into()
}

fn made_up() -> Window {
    let mut s = Window::new(AppHandle::default());
    if let Some(theme) = theme() {
        s.settings.theme = theme;
    }
    s.settings.spoken_languages = vec!["en".to_string(), "hi".to_string()];
    let names = ["Multitoad", "TinyASR", "Postgres", "GraphQL", "OpenRouter", "Cloudflare", "Raspberry Pi", "Figma", "Kubernetes"];
    s.settings.custom_words = names.map(String::from).to_vec();
    s.settings.selected_model = "tinyasr-en-ru-uk".to_string();
    let granted = PermissionStatus::Granted;
    s.allowed = Allowed { microphone: granted, accessibility: granted, screen: granted };
    let model = |id: &str, name: &str, about: &str, size_mb, is_downloaded, languages: &[&str]| ModelInfo {
        id: id.to_string(),
        name: name.to_string(),
        description: about.to_string(),
        filename: format!("{id}.bin"),
        source: ModelSource::Local,
        size_mb,
        is_downloaded,
        is_downloading: false,
        partial_size: 0,
        accuracy_score: 0.8,
        speed_score: 0.9,
        supports_translation: false,
        is_recommended: is_downloaded,
        supported_languages: languages.iter().map(|l| l.to_string()).collect(),
        supports_language_selection: true,
        is_custom: false,
        supports_streaming: is_downloaded,
        supports_language_detection: true,
    };
    s.models = vec![
        model("tinyasr-en-ru-uk", "TinyASR English", "Small and quick, with live words.", 31, true, &["en", "ru", "uk"]),
        model("tinyasr-hi", "TinyASR Hindi", "Small and quick, with live words.", 29, true, &["hi", "en"]),
        model("parakeet", "Parakeet V3", "Very accurate for European languages.", 478, false, &["en", "de", "fr"]),
        model("whisper-large", "Whisper Large", "The widest choice of languages, and the slowest.", 1100, false, &["en", "hi", "de"]),
    ];
    let entry = |id: i64, words: &str, saved, source: Option<&str>| HistoryEntry {
        id,
        file_name: format!("{id}.wav"),
        timestamp: 1_798_600_000 + id * 5_000,
        saved,
        title: String::new(),
        transcription_text: words.to_string(),
        post_processed_text: None,
        post_process_prompt: None,
        post_process_requested: false,
        source_name: source.map(str::to_string),
        language: Some("en".to_string()),
        language_source: None,
    };
    s.history = Some(vec![
        entry(4, "Move the meeting to four and tell everyone I'll bring the slides.", true, None),
        entry(3, "The first thing people notice is how quickly the words appear. They don't wait for the end of the sentence, and they don't need to look at the keyboard, so the note is finished before the thought is.", false, None),
        entry(2, "", false, None),
        entry(1, "Welcome back to the show.", false, Some("interview-with-a-really-long-file-name-from-the-recorder.m4a")),
    ]);
    s.microphones = Some(vec![AudioDevice {
        index: "0".to_string(),
        name: "MacBook Pro Microphone".to_string(),
        is_default: true,
    }]);
    s
}
