use super::{Engine, LoadedInfo, Response};
use crate::settings::TinyAsrSettings;
use flate2::read::GzDecoder;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use tinyasr::{lid, Event, Files, Models, Options, Session, Transcription, Word, SAMPLE_RATE};
use transcribe_cpp::{
    Capabilities, RunOptions, StreamText, StreamUpdate, TimestampKind, Transcript,
};

const VAD: &[u8] = include_bytes!("../../../tinyasr/silero_vad.onnx.gz");
const LANGUAGE_ID: &[u8] = include_bytes!("../../../tinyasr/tinylid.bin.gz");
const PARAGRAPHS: &[u8] = include_bytes!("../../../tinyasr/tinypar.tpar.gz");

/// Speech heard before a live session picks its language.
const DETECT_SPEECH: usize = SAMPLE_RATE as usize * 3 / 2;
/// New audio between two attempts to pick it.
const DETECT_EVERY: usize = SAMPLE_RATE as usize / 2;
/// Silence kept while no speech has been heard yet.
const KEEP_SILENCE: usize = SAMPLE_RATE as usize;

pub(super) struct Tiny {
    models: Models,
    /// Only for packs with several languages.
    language_id: Option<lid::Model>,
    paragraphs: bool,
}

fn unpack(input: impl Read) -> anyhow::Result<Vec<u8>> {
    // Bound expansion even for a locally replaced file.
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    GzDecoder::new(input)
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= LIMIT, "TinyASR file exceeds 64 MiB");
    Ok(bytes)
}

// TinyASR uses internal script and dialect codes such as sr_latn and no-Bokmål.
fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

pub(super) fn load(path: &Path) -> anyhow::Result<(Engine, LoadedInfo)> {
    let vad = unpack(VAD)?;
    let mut models = Models::load(Files {
        asr: &unpack(File::open(path)?)?,
        vad: &vad,
    })
    .map_err(anyhow::Error::msg)?;
    let mut languages: Vec<_> = models
        .langs()
        .into_iter()
        .map(|code| base(code).to_owned())
        .collect();
    languages.dedup();
    anyhow::ensure!(!languages.is_empty(), "TinyASR model has no languages");
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    models.set_threads(threads);
    let language_id = if languages.len() > 1 {
        let mut model =
            lid::Model::from_bytes(&unpack(LANGUAGE_ID)?).map_err(anyhow::Error::msg)?;
        model.set_vad(&vad).map_err(anyhow::Error::msg)?;
        model.set_threads(threads);
        Some(model)
    } else {
        None
    };
    let info = LoadedInfo {
        arch: "tinyasr".into(),
        variant: languages.join("-"),
        backend: "CPU".into(),
        device: "CPU".into(),
        device_uuid: None,
        on_gpu: false,
        capabilities: Capabilities {
            native_sample_rate: SAMPLE_RATE as i32,
            supports_language_detect: languages.len() > 1,
            languages,
            translate_target_languages: vec![],
            max_timestamp_kind: TimestampKind::None,
            supports_translate: false,
            supports_streaming: true,
            supports_spec_decode: false,
            max_audio_ms: 0,
        },
        supports_initial_prompt: false,
        // Transcription splits long input at pauses and supplies its own context.
        supports_long_form: true,
        supports_vocabulary: true,
    };
    let tiny = Tiny {
        models,
        language_id,
        paragraphs: false,
    };
    Ok((Engine::Tiny(Box::new(tiny)), info))
}

impl Tiny {
    /// Paragraph breaks belong to the loaded models, not to one run.
    fn set_paragraphs(&mut self, on: bool) -> Result<(), String> {
        if on != self.paragraphs {
            let bytes = if on {
                Some(unpack(PARAGRAPHS).map_err(|e| e.to_string())?)
            } else {
                None
            };
            self.models.set_para(bytes.as_deref())?;
            self.paragraphs = on;
        }
        Ok(())
    }

    /// The language to run in: the chosen one, else the one heard in `pcm`,
    /// else the pack's first.
    fn language(&self, pcm: &[f32], hint: Option<&str>) -> String {
        if let Some(language) = hint {
            return language.to_owned();
        }
        let codes = self.models.langs();
        self.language_id
            .as_ref()
            .and_then(|model| model.detect(pcm, &codes))
            .map_or_else(|| codes[0].to_owned(), |(language, _)| language)
    }

    pub(super) fn run(
        &mut self,
        pcm: &[f32],
        run: &RunOptions,
        settings: &TinyAsrSettings,
    ) -> Result<Transcript, String> {
        self.set_paragraphs(settings.paragraphs)?;
        let hint = run.language.as_deref();
        let mut pieces = Transcription::new(
            &self.models,
            &self.language(pcm, hint),
            settings.beam.into(),
        )?;
        pieces.set_context_phrases(&phrases(run), settings.word_boost);
        pieces.push(pcm);
        pieces.finish();
        let mut text = String::new();
        while let Some(words) = pieces.next() {
            append(&mut text, words, false);
        }
        let language = (hint.is_none() && !text.is_empty()).then(|| base(pieces.lang()).to_owned());
        Ok(Transcript {
            raw_text: text.clone(),
            text,
            language,
            timestamp_kind: TimestampKind::None,
            ..Default::default()
        })
    }
}

fn phrases(run: &RunOptions) -> Vec<&str> {
    run.vocabulary.iter().map(String::as_str).collect()
}

fn append(text: &mut String, words: Vec<Word>, has_prefix: bool) {
    for word in words {
        // The paragraph model writes its breaks as words of their own.
        let at_line_start = text.ends_with('\n') || word.text.starts_with('\n');
        if (has_prefix || !text.is_empty()) && !word.join && !at_line_start {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
}

pub(super) struct Live<'a> {
    tiny: &'a Tiny,
    run: RunOptions,
    settings: TinyAsrSettings,
    /// `None` until the language is known.
    session: Option<Session<'a>>,
    /// Audio waiting for the session.
    waiting: Vec<f32>,
    detected_at: usize,
    samples: usize,
    update: StreamUpdate,
    text: StreamText,
}

impl<'a> Live<'a> {
    pub(super) fn new(
        tiny: &'a mut Tiny,
        run: &RunOptions,
        settings: &TinyAsrSettings,
    ) -> Result<Self, String> {
        tiny.set_paragraphs(settings.paragraphs)?;
        let mut live = Self {
            tiny,
            run: run.clone(),
            settings: settings.clone(),
            session: None,
            waiting: Vec::new(),
            detected_at: 0,
            samples: 0,
            update: StreamUpdate::default(),
            text: StreamText::default(),
        };
        if run.language.is_some() || live.tiny.language_id.is_none() {
            live.start()?;
        }
        Ok(live)
    }

    /// Open the session in the language of the waiting audio and feed it that.
    fn start(&mut self) -> Result<Vec<Event>, String> {
        let waiting = std::mem::take(&mut self.waiting);
        let language = self.tiny.language(&waiting, self.run.language.as_deref());
        let options = Options {
            beam: self.settings.beam.into(),
            low_cpu: self.settings.battery_saver,
            ..Default::default()
        };
        let mut session = Session::new(&self.tiny.models, &language, options)?;
        session.set_context_phrases(&phrases(&self.run), self.settings.word_boost);
        let events = session.push(&waiting);
        self.session = Some(session);
        Ok(events)
    }

    fn push(&mut self, pcm: &[f32]) -> Result<Vec<Event>, String> {
        if let Some(session) = &mut self.session {
            return Ok(session.push(pcm));
        }
        self.waiting.extend_from_slice(pcm);
        if self.waiting.len() < self.detected_at + DETECT_EVERY {
            return Ok(Vec::new());
        }
        let speech = self
            .tiny
            .language_id
            .as_ref()
            .and_then(|model| model.speech(&self.waiting))
            .map_or(0, |speech| speech.len());
        if speech >= DETECT_SPEECH {
            return self.start();
        }
        if speech == 0 && self.waiting.len() > KEEP_SILENCE {
            self.waiting.drain(..self.waiting.len() - KEEP_SILENCE);
        }
        self.detected_at = self.waiting.len();
        Ok(Vec::new())
    }

    pub(super) fn feed(&mut self, pcm: &[f32]) -> Response {
        self.samples += pcm.len();
        match self.push(pcm) {
            Ok(events) => self.apply(events, false),
            Err(e) => return Response::Error(e),
        }
        Response::Fed {
            update: self.update,
            text: self.update.result_changed.then(|| self.text.clone()),
        }
    }

    pub(super) fn finish(&mut self, want_language: bool) -> Response {
        let mut events = Vec::new();
        if self.session.is_none() {
            match self.start() {
                Ok(started) => events = started,
                Err(e) => return Response::Error(e),
            }
        }
        let mut language = None;
        if let Some(session) = &mut self.session {
            events.extend(session.finish());
            language = Some(base(session.lang()).to_owned());
        }
        self.apply(events, true);
        Response::Finalized {
            update: self.update,
            language: language.filter(|_| want_language && !self.text.full.is_empty()),
            text: std::mem::take(&mut self.text),
        }
    }

    fn apply(&mut self, events: Vec<Event>, finalizing: bool) {
        let text = &mut self.text;
        let update = &mut self.update;
        update.input_received_ms = (self.samples * 1000 / SAMPLE_RATE as usize) as i64;
        update.is_final = finalizing;
        update.committed_changed = false;
        update.tentative_changed = false;
        for event in events {
            match event {
                Event::Commit(words) => {
                    if let Some(last) = words.last() {
                        update.audio_committed_ms = (last.end * 1000.0) as i64;
                    }
                    append(&mut text.committed, words, false);
                    update.committed_changed = true;
                }
                Event::Partial { mut open, tail } => {
                    open.extend(tail);
                    text.tentative.clear();
                    append(&mut text.tentative, open, !text.committed.is_empty());
                    update.tentative_changed = true;
                }
                Event::Replace(words) => {
                    text.committed.clear();
                    append(&mut text.committed, words, false);
                    update.committed_changed = true;
                }
                Event::Eou { .. } => {}
            }
        }
        if finalizing {
            update.audio_committed_ms = update.input_received_ms;
            update.tentative_changed |= !text.tentative.is_empty();
            text.tentative.clear();
        }
        update.buffered_ms = (update.input_received_ms - update.audio_committed_ms).max(0);
        update.result_changed = update.committed_changed || update.tentative_changed;
        if update.result_changed {
            update.revision += 1;
            text.full = text.display();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraph_breaks_carry_no_stray_spaces() {
        let word = |text: &str| Word {
            text: text.into(),
            start: 0.0,
            end: 0.0,
            join: false,
        };
        let mut text = String::new();
        append(
            &mut text,
            ["One", "two.", "\n\n", "Three"].map(word).into(),
            false,
        );
        assert_eq!(text, "One two.\n\nThree");
    }

    #[test]
    fn bundled_helper_models_load() {
        let mut model = lid::Model::from_bytes(&unpack(LANGUAGE_ID).unwrap()).unwrap();
        model.set_vad(&unpack(VAD).unwrap()).unwrap();
        assert!(model.languages().iter().any(|code| code == "hi"));
        assert!(!unpack(PARAGRAPHS).unwrap().is_empty());
    }
}
