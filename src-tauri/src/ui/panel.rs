//! The Fix Text panel: paste or type text, pick a tool, and take the result.

use std::sync::atomic::Ordering;
use std::sync::Mutex;

use rune::{col, el, row, text, App, AppSpec, Chrome, Cx, El, Key, KeyEvent, Span, TextEdit, TextStyle, Tx, WindowSpec};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, TextArea, TextInput};

use super::theme;
use crate::host::AppHandle;
use crate::rewrite::{self, RewriteInput, RewriteNotice, PANEL_OPEN};

pub struct Panel {
    app: AppHandle,
    me: Option<rune::AppHandle<Panel>>,
    edit: TextEdit,
    extra: TextEdit,
    /// The text before and after each fix; `at` is the one shown.
    versions: Vec<String>,
    at: usize,
    /// What the last fix changed, worked out once when the person asks for it.
    changes: Option<Changes>,
    busy: bool,
    /// The answer is taking long.
    slow: bool,
    /// The text went to the clipboard, so the next time starts empty.
    copied: bool,
    notice: Option<String>,
    /// Counts requests, so an answer that comes after the text was replaced is dropped.
    turn: u64,
}

static OPEN: Mutex<Option<rune::AppHandle<Panel>>> = Mutex::new(None);

fn current() -> Option<rune::AppHandle<Panel>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Opens the panel, or brings the open one to the front. Call on the main thread's window.
pub fn open(app: &AppHandle, main: &super::Handle) {
    let input = rewrite::take_rewrite_input().unwrap_or_default();
    if let Some(panel) = current() {
        panel.update(move |s, _| s.take(input));
        panel.focus();
        return super::come_forward(main);
    }
    let (app, window) = (app.clone(), main.clone());
    main.update(move |_, _| {
        let mut state = Panel::new(app);
        state.edit.focused = true;
        if let Some(draft) = DRAFT.lock().unwrap_or_else(|e| e.into_inner()).take() {
            state.versions = vec![draft];
            state.show(0);
        }
        state.take(input);
        let spec = AppSpec {
            min_size: Some((460.0, 320.0)),
            ..AppSpec::without_init("Fix Text", (600.0, 440.0), view)
        };
        let ui = App::new_with(spec, move || state)
            .chrome(Chrome { full_size_content: true, traffic_lights: Some((16.0, 16.0)), drag_regions: true })
            // Before the field, which takes the first Esc for itself.
            .on_key_capture(key)
            .on_close(|s, _| {
                *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
                let draft = (!s.copied && !s.edit.text.trim().is_empty()).then(|| s.edit.text.clone());
                *DRAFT.lock().unwrap_or_else(|e| e.into_inner()) = draft;
                PANEL_OPEN.store(false, Ordering::SeqCst);
                if let Some(main) = MAIN.get() {
                    if !main.is_visible() {
                        super::leave_dock(&s.app, main);
                    }
                }
            });
        let me = ui.handle();
        *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(me.clone());
        PANEL_OPEN.store(true, Ordering::SeqCst);
        let _ = MAIN.set(window.clone());
        rune::open_window(WindowSpec::from_app("fix-text", ui)).focus();
        super::come_forward(&window);
        me.clone().update(move |s, _| s.me = Some(me));
    });
}

/// Text that was typed but not taken when the window closed.
static DRAFT: Mutex<Option<String>> = Mutex::new(None);

static MAIN: std::sync::OnceLock<super::Handle> = std::sync::OnceLock::new();

pub fn close() {
    if let Some(panel) = current() {
        panel.close();
    }
}

fn key(s: &mut Panel, event: &KeyEvent, tx: &mut Tx) -> bool {
    match &event.key {
        // Esc first ends a word being composed (Hindi, Japanese).
        Key::Escape if s.edit.preedit().is_some() || s.extra.preedit().is_some() => return false,
        Key::Escape if s.busy => s.stop(),
        Key::Escape => tx.close_window(),
        Key::Command('w') => tx.close_window(),
        Key::Enter if event.mods.cmd => s.fix(),
        Key::Command(c) if c.is_ascii_digit() => {
            let tools = crate::settings::get_settings(&s.app).rewrite_tools;
            let picked = (*c as usize).checked_sub('1' as usize).and_then(|i| tools.get(i));
            let Some(tool) = picked else { return false };
            s.pick(tool.id.clone());
        }
        _ => return false,
    }
    true
}

impl Panel {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            me: None,
            edit: TextEdit::new(""),
            extra: TextEdit::new(""),
            versions: Vec::new(),
            at: 0,
            changes: None,
            busy: false,
            slow: false,
            copied: false,
            notice: None,
            turn: 0,
        }
    }

    /// Shows what the shortcut found. Nothing new keeps what is there.
    pub fn take(&mut self, input: RewriteInput) {
        self.notice = input.notice.map(|n| match n {
            RewriteNotice::NotRead => "Couldn't read the selection. Paste your text here.".to_string(),
            RewriteNotice::NotReplaced => "Your selection changed. The corrected text is here.".to_string(),
            RewriteNotice::Failed(why) => why,
        });
        if input.text.is_empty() {
            if self.copied && !self.busy {
                *self = Self { me: self.me.take(), notice: self.notice.take(), ..Self::new(self.app.clone()) };
                self.edit.focused = true;
            }
            return;
        }
        self.turn += 1;
        self.busy = false;
        self.copied = false;
        self.changes = None;
        self.versions = vec![input.text.clone()];
        self.versions.extend(input.result);
        self.show(self.versions.len() - 1);
    }

    fn show(&mut self, at: usize) {
        self.at = at;
        self.edit = TextEdit::new(self.versions[at].clone());
        self.edit.focused = true;
    }

    fn pick(&mut self, id: String) {
        if let Err(e) = rewrite::change_rewrite_tool(self.app.clone(), id) {
            self.notice = Some(e);
        }
    }

    fn fix(&mut self) {
        let Some(me) = self.me.clone().filter(|_| !self.busy) else { return };
        let (app, text, extra) = (self.app.clone(), self.edit.text.clone(), self.extra.text.clone());
        self.busy = true;
        self.slow = false;
        self.copied = false;
        self.notice = None;
        self.changes = None;
        self.turn += 1;
        let turn = self.turn;
        let late = me.clone();
        crate::host::async_runtime::spawn(async move {
            tokio::time::sleep(rewrite::SLOW).await;
            late.update(move |s, _| s.slow = s.turn == turn);
        });
        crate::host::async_runtime::spawn(async move {
            let result = rewrite::rewrite_text(app, text.clone(), extra).await;
            me.update(move |s, _| s.fixed(turn, text, result));
        });
    }

    fn stop(&mut self) {
        self.turn += 1;
        self.busy = false;
        self.notice = Some("Stopped.".into());
    }

    fn fixed(&mut self, turn: u64, before: String, result: Result<String, String>) {
        if turn != self.turn {
            return;
        }
        self.busy = false;
        match result {
            Err(e) => self.notice = Some(e),
            Ok(after) if after == before => self.notice = Some(rewrite::NO_CHANGES.into()),
            // Typed on while waiting: the answer is for an older text.
            Ok(_) if self.edit.text != before => {
                self.notice = Some("You changed the text, so the result was left out. Run it again.".into());
            }
            Ok(after) => {
                self.versions.truncate(self.at + 1);
                if self.versions.last() != Some(&before) {
                    self.versions.push(before);
                }
                self.versions.push(after);
                self.show(self.versions.len() - 1);
            }
        }
    }

    fn toggle_changes(&mut self) {
        self.changes = match (self.changes.take(), self.at) {
            (None, 1..) => {
                let (before, after) = (&self.versions[self.at - 1], &self.versions[self.at]);
                Some(match compare(before, after) {
                    Some(parts) => Changes::Words(parts),
                    None => Changes::Whole(before.clone(), after.clone()),
                })
            }
            _ => None,
        };
    }

    fn step(&mut self, back: bool) {
        let to = if back { self.at.checked_sub(1) } else { Some(self.at + 1) };
        if let Some(to) = to.filter(|to| *to < self.versions.len()) {
            self.changes = None;
            self.show(to);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Same,
    Gone,
    New,
}

enum Changes {
    /// The new text with the removed words left in.
    Words(Vec<(Part, String)>),
    /// Too long to compare: both texts, before and after.
    Whole(String, String),
}

/// `after` with the removed words of `before` left in, or `None` for texts too long to compare.
fn compare(before: &str, after: &str) -> Option<Vec<(Part, String)>> {
    let split = |s: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in s.chars() {
            let space = c.is_whitespace();
            match out.last_mut() {
                Some(word) if word.ends_with(char::is_whitespace) == space => word.push(c),
                _ => out.push(c.to_string()),
            }
        }
        out
    };
    let (a, b) = (split(before), split(after));
    // A fix leaves most of a text alone, so only the part between the first and last change
    // needs the table.
    let head = a.iter().zip(&b).take_while(|(a, b)| a == b).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(a, b)| a == b).count();
    let (start, end) = (&a[..head], &a[a.len() - tail..]);
    let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<(Part, String)> = Vec::new();
    let mut add = |part, word: &str| match out.last_mut() {
        Some((p, text)) if *p == part => text.push_str(word),
        _ => out.push((part, word.to_string())),
    };
    // shortcut: the table grows with the square of the change; a very long one shows both texts.
    if a.len() * b.len() > 1_000_000 {
        return None;
    }
    start.iter().for_each(|word| add(Part::Same, word));
    let wide = b.len() + 1;
    let mut long = vec![0u32; (a.len() + 1) * wide];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            long[i * wide + j] = if a[i] == b[j] {
                long[(i + 1) * wide + j + 1] + 1
            } else {
                long[(i + 1) * wide + j].max(long[i * wide + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            add(Part::Same, &a[i]);
            (i, j) = (i + 1, j + 1);
        } else if j == b.len() || (i < a.len() && long[(i + 1) * wide + j] >= long[i * wide + j + 1]) {
            add(Part::Gone, &a[i]);
            i += 1;
        } else {
            add(Part::New, &b[j]);
            j += 1;
        }
    }
    end.iter().for_each(|word| add(Part::Same, word));
    Some(out)
}

fn button(k: &Kit, label: &str, variant: ButtonVariant, off: bool, press: fn(&mut Panel, &mut Tx)) -> El {
    Button::new(label).variant(variant).control_size(ControlSize::Regular).disabled(off).on_press(press).build(k)
}

pub fn view(s: &Panel, cx: &mut Cx<Panel>) -> El {
    let set = crate::settings::get_settings(&s.app);
    let dark = theme::is_dark(set.theme, cx.system_dark());
    let k = theme::kit(dark);
    let small = |words: String| text(words).font(TextStyle::new(12.0, 500.0)).color(k.c.text_muted);

    let known = set.rewrite_tools.iter().any(|t| t.id == set.rewrite_tool_id);
    let tools = set.rewrite_tools.iter().enumerate().map(|(i, tool)| {
        let on = if known { tool.id == set.rewrite_tool_id } else { i == 0 };
        let id = tool.id.clone();
        let mut pill = el()
            .key(format!("tool-{id}"))
            .role("radio")
            .label(tool.name.clone())
            .checked(on)
            .h(28.0)
            .px(11.0)
            .center()
            .radius(14.0)
            .fill(if on { k.c.layer_02 } else { rune::Color::TRANSPARENT })
            .border(1.0, if on { k.c.border_base } else { k.c.border_muted })
            .hover(k.c.hover)
            .on_press(move |s: &mut Panel| s.pick(id.clone()))
            .child(
                text(tool.name.clone())
                    .font(TextStyle::new(12.5, 500.0))
                    .color(if on { k.c.text_base } else { k.c.text_muted })
                    .single_line(),
            );
        if i < 9 {
            pill = pill.help(format!("⌘{}", i + 1));
        }
        pill
    });

    let body = if let Some(changes) = &s.changes {
        let whole = |words: String| text(words).font(TextStyle::new(14.0, 400.0).lh(21.0)).color(k.c.text_base).wrap().w_full();
        let shown = match changes {
            Changes::Whole(before, after) => col()
                .w_full()
                .gap(6.0)
                .child(small("Original".into()))
                .child(whole(before.clone()))
                .child(small("Corrected".into()).pt(8.0))
                .child(whole(after.clone())),
            Changes::Words(parts) => {
                let (mut words, mut spans, mut gone) = (String::new(), Vec::new(), Vec::new());
                for (part, piece) in parts {
                    // Keeps "teh" and "the" apart.
                    if *part == Part::New && !words.is_empty() && !words.ends_with(char::is_whitespace) {
                        words.push(' ');
                    }
                    let from = words.len();
                    words.push_str(piece);
                    // A line as well as a colour, for people who don't see these colours apart.
                    let mut span = Span::new(from, words.len());
                    match part {
                        Part::Same => continue,
                        Part::Gone => {
                            let color = theme::error(dark);
                            span.color = Some(color);
                            gone.push((from, words.len(), Some(color)));
                        }
                        Part::New => {
                            let color = rune::Color::srgb(if dark { 0x5fd08a } else { 0x13803f });
                            (span.color, span.underline) = (Some(color), Some(color));
                        }
                    }
                    spans.push(span);
                }
                whole(words).spans(spans).strikes(gone)
            }
        };
        col().grow(1.0).shrink().w_full().scroll(rune::ScrollSpec::default()).child(shown.padding(10.0))
    } else {
        col().grow(1.0).shrink().w_full().child(
            TextArea::new(&s.edit)
                .label("Text to fix")
                .placeholder("Type or paste text here.")
                .width(None)
                .auto_grow(8, 400)
                .on_edit(|s: &mut Panel| &mut s.edit)
                .build(k)
                .grow(1.0),
        )
    };

    let tool = set.rewrite_tools.iter().find(|t| t.id == set.rewrite_tool_id).or(set.rewrite_tools.first());
    let sent = tool
        .and_then(|t| set.post_process_provider(&t.provider_id))
        .map(|p| format!("Sends this text to {}.", p.label))
        .unwrap_or_default();
    let line = match (&s.notice, s.busy) {
        (_, true) if s.slow => small(rewrite::waiting_for(&set)).role("status"),
        (_, true) => small("Fixing text…".into()).role("status"),
        (Some(notice), _) => small(notice.clone()).color(k.c.text_base).role("status"),
        _ => small(sent),
    };

    let mut actions = row().gap(6.0).center_y();
    let no_key = s.notice.as_ref().is_some_and(|notice| notice.starts_with(rewrite::NO_KEY));
    if no_key {
        actions = actions.child(button(k, "Add key", ButtonVariant::Contrast, false, |_, tx| {
            if let Some(main) = MAIN.get() {
                main.update(|s, _| s.go(super::window::Page::FixText));
                super::show(main);
            }
            tx.close_window();
        }));
    }
    if s.versions.len() > 1 {
        actions = actions
            .child(button(k, "Undo", ButtonVariant::Ghost, s.at == 0, |s, _| s.step(true)))
            .child(button(k, "Redo", ButtonVariant::Ghost, s.at + 1 >= s.versions.len(), |s, _| s.step(false)));
        if s.at > 0 {
            let name = if s.changes.is_some() { "Hide changes" } else { "Show changes" };
            actions = actions.child(button(k, name, ButtonVariant::Ghost, false, |s, _| s.toggle_changes()));
        }
    }
    let empty = s.edit.text.trim().is_empty();
    col()
        .key("panel")
        .w_full()
        .h_full()
        .fill(k.c.page)
        .child(row().w_full().h(46.0).pl(84.0).pr(14.0).center_y().child(small("Fix Text".into()).color(k.c.text_base)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .w_full()
                .px(14.0)
                .pb(14.0)
                .gap(10.0)
                .children((set.rewrite_tools.len() > 1).then(|| {
                    // One tool leaves nothing to pick.
                    row().w_full().flex_wrap().gap(6.0).role("radiogroup").label("Tool").children(tools)
                }))
                .child(body)
                .child(
                    TextInput::new(&s.extra)
                        .label("Extra instructions")
                        .placeholder("Extra instructions for this time (optional)")
                        .width(None)
                        .on_edit(|s: &mut Panel| &mut s.extra)
                        .on_action(|s: &mut Panel, _| s.fix())
                        .build(k),
                )
                .child(
                    row()
                        .w_full()
                        .gap(6.0)
                        .center_y()
                        .child(col().grow(1.0).shrink().child(line.wrap()))
                        .child(actions)
                        .child(button(k, "Copy", ButtonVariant::Neutral, empty, |s, tx| {
                            tx.copy(s.edit.text.clone());
                            s.notice = Some("Copied".into());
                            s.copied = s.versions.len() > 1;
                        }))
                        .child(if s.busy {
                            button(k, "Stop", ButtonVariant::Neutral, false, |s, _| s.stop())
                        } else {
                            button(k, "Fix  ⌘↩", if no_key { ButtonVariant::Neutral } else { ButtonVariant::Contrast }, empty, |s, _| s.fix())
                        }),
                ),
        )
}

#[cfg(debug_assertions)]
pub const SCENES: &[(&str, fn(&mut Panel))] = &[
    ("panel", |_| {}),
    ("panel-text", |s| {
        let text = "Thanks for coming to the garden meeting yestrday. We has two new volunteer and the seeds is arriving on friday.".into();
        let result = Some("Thanks for coming to the garden meeting yesterday. We have two new volunteers, and the seeds are arriving on Friday.".into());
        s.take(RewriteInput { text, result, notice: None });
    }),
    ("panel-changes", |s| {
        SCENES[1].1(s);
        s.toggle_changes();
    }),
    ("panel-failed", |s| {
        let notice = Some(RewriteNotice::Failed("Add an API key for DeepSeek in Settings > Fix Text.".into()));
        s.take(RewriteInput { text: "teh cat".into(), result: None, notice });
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(text: &str) -> Panel {
        let mut p = Panel::new(AppHandle::default());
        p.take(RewriteInput { text: text.into(), ..Default::default() });
        p
    }

    #[test]
    fn changes_are_found_word_by_word() {
        let parts = compare("teh cat sat", "the cat sat down").unwrap();
        let shown: String = parts.iter().map(|(p, t)| match p {
            Part::Same => t.clone(),
            Part::Gone => format!("[-{t}]"),
            Part::New => format!("[+{t}]"),
        }).collect();
        assert_eq!(shown, "[-teh][+the] cat sat[+ down]");
        assert!(compare("", "").unwrap().is_empty());
    }

    #[test]
    fn fixes_can_be_undone_and_done_again() {
        let mut p = panel("teh cat");
        p.fixed(p.turn, "teh cat".into(), Ok("the cat".into()));
        assert_eq!(p.edit.text, "the cat");
        p.step(true);
        assert_eq!(p.edit.text, "teh cat");
        p.step(true);
        p.step(false);
        assert_eq!(p.edit.text, "the cat");
        // Typing before the next fix is kept as its own step.
        p.edit = TextEdit::new("the cat sat");
        p.fixed(p.turn, "the cat sat".into(), Ok("The cat sat.".into()));
        p.step(true);
        assert_eq!(p.edit.text, "the cat sat");
        p.step(true);
        assert_eq!(p.edit.text, "the cat");
    }

    #[test]
    fn an_answer_for_older_text_is_left_out() {
        let mut p = panel("teh cat");
        let old = p.turn;
        p.take(RewriteInput { text: "new".into(), ..Default::default() });
        p.fixed(old, "teh cat".into(), Ok("the cat".into()));
        assert_eq!(p.edit.text, "new");
        p.fixed(p.turn, "older".into(), Ok("Older".into()));
        assert_eq!(p.edit.text, "new");
        assert!(p.notice.is_some());
        p.take(RewriteInput::default());
        assert_eq!(p.edit.text, "new", "opening it again keeps a draft");
        p.copied = true;
        p.take(RewriteInput::default());
        assert_eq!(p.edit.text, "", "a copied result is done with");
    }
}
