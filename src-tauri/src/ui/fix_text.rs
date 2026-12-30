//! Settings for fixing text: the tools, and the AI each one uses.

use rune::privacy::PermissionStatus;
use rune::{col, el, row, El};
use rune_kit::ButtonVariant;

use super::window::{Confirm, Ui, Window};
use super::{keys, setup};
use crate::rewrite::{self, RewriteTool};
use crate::settings::APPLE_INTELLIGENCE_PROVIDER_ID;

fn change(s: &mut Window, edit: impl FnOnce(&mut Vec<RewriteTool>)) -> bool {
    let mut tools = s.settings.rewrite_tools.clone();
    edit(&mut tools);
    let result = rewrite::change_rewrite_tools(s.app.clone(), tools);
    let saved = result.is_ok();
    s.done(result);
    saved
}

fn change_tool(s: &mut Window, id: &str, edit: impl FnOnce(&mut RewriteTool)) -> bool {
    change(s, |tools| {
        if let Some(tool) = tools.iter_mut().find(|tool| tool.id == id) {
            edit(tool);
        }
    })
}

/// A new tool that uses the same AI as `like`.
fn new_tool(tools: &[RewriteTool], like: &RewriteTool) -> RewriteTool {
    let id = (1..)
        .map(|n| format!("custom-{n}"))
        .find(|id| !tools.iter().any(|tool| tool.id == *id))
        .unwrap_or_default();
    RewriteTool {
        id,
        name: "New tool".to_string(),
        provider_id: like.provider_id.clone(),
        model: like.model.clone(),
        prompt: "Rewrite the text. Return only the rewritten text.".to_string(),
    }
}

pub fn view(ui: &mut Ui) -> El {
    let open = ui.button_as("Open Fix Text", ButtonVariant::Ghost, |s, _| rewrite::open_panel(&s.app, Default::default()));
    let right = row().gap(6.0).center_y().child(open).child(ui.keys("rewrite", "Fix Text"));
    let header = ui.header(
        "Fix Text",
        "Select text and press the shortcut to fix it. With nothing selected, the Fix Text window opens.",
        Some(right),
    );
    let header = ui.with_trouble("rewrite", header);
    let mut page = col().w_full().gap(22.0).child(header);
    if ui.s.allowed.accessibility != PermissionStatus::Granted {
        page = page.child(ui.boxed(vec![setup::accessibility(ui)]));
    }
    if let Some(used) = ui.s.settings.rewrite_tools.first().cloned() {
        let rows = provider(ui, &used);
        page = page.child(ui.group("Provider", rows));
    }
    page.child(tools(ui))
}

/// The one AI every tool uses.
fn provider(ui: &mut Ui, used: &RewriteTool) -> Vec<El> {
    let id = &used.provider_id;
    let about = format!("Selected text is sent to {}.", keys::label(ui.s, id));
    let options = ui.s.settings.post_process_providers.iter();
    let options = options
        .filter(|provider| provider.id != APPLE_INTELLIGENCE_PROVIDER_ID)
        .map(|provider| (provider.id.clone(), provider.label.clone()))
        .collect();
    let mut rows = vec![ui.choice_with("Provider for all tools", &about, id, options, |s, provider| {
        let result = rewrite::change_rewrite_provider(s.app.clone(), provider.to_string());
        s.done(result);
    })];
    rows.extend(keys::server_rows(ui, id));
    rows.extend(keys::key_rows(ui, id, "API key"));
    let saved = keys::has_key(ui.s, id);
    if saved || id == "custom" {
        rows.push(keys::model_row(ui, id, &used.model, |s, model| {
            change(s, |tools| tools.iter_mut().for_each(|tool| tool.model = model.clone()));
        }));
    }
    rows
}

/// What each tool tells the AI. A tool's form shows once it is opened.
fn tools(ui: &mut Ui) -> El {
    let all = ui.s.settings.rewrite_tools.clone();
    let mut rows = Vec::new();
    if all.len() > 1 {
        let options = all.iter().map(|tool| (tool.id.clone(), tool.name.clone())).collect();
        let used = all.iter().find(|tool| tool.id == ui.s.settings.rewrite_tool_id).unwrap_or(&all[0]);
        rows.push(ui.choice_with("Default tool", "", &used.id, options, |s, id| {
            let result = rewrite::change_rewrite_tool(s.app.clone(), id.to_string());
            s.done(result);
        }));
    }
    for tool in &all {
        if ui.s.tool.as_ref() == Some(&tool.id) {
            rows.push(el().w_full().padding(14.0).child(editor(ui, tool)));
            continue;
        }
        let id = tool.id.clone();
        rows.push(ui.row(
            &tool.name,
            "",
            ui.button_as("Edit…", ButtonVariant::Ghost, move |s, _| {
                let id = id.clone();
                leave(s, move |s| s.tool = Some(id.clone()));
            }),
        ));
    }
    if let Some(like) = all.first().cloned() {
        let add = ui.button("Add Tool", move |s, _| {
            let like = like.clone();
            leave(s, move |s| {
                let made = new_tool(&s.settings.rewrite_tools, &like);
                let id = made.id.clone();
                if change(s, |tools| tools.push(made)) {
                    s.tool = Some(id);
                }
            });
        });
        rows.push(row().w_full().px(14.0).py(8.0).child(add));
    }
    ui.group("Tools", rows)
}

/// Does `then`, after asking when a tool was changed and not saved.
fn leave(s: &mut Window, then: impl Fn(&mut Window) + 'static) {
    let open = s.settings.rewrite_tools.iter().find(|tool| s.tool.as_ref() == Some(&tool.id));
    let (name, prompt) = open.map(|tool| (tool.name.clone(), tool.prompt.clone())).unwrap_or_default();
    s.leave_form("tool", &name, &prompt, then);
}

fn editor(ui: &mut Ui, tool: &RewriteTool) -> El {
    let close = |s: &mut Window| {
        s.edits.remove("tool-name");
        s.edits.remove("tool-body");
        s.tool = None;
    };
    let id = tool.id.clone();
    let (name, prompt) = (tool.name.clone(), tool.prompt.clone());
    let save = ui.button_as("Save", ButtonVariant::Contrast, move |s, _| {
        let name = s.edit("tool-name", &name).text.trim().to_string();
        let prompt = s.edit("tool-body", &prompt).text.clone();
        if change_tool(s, &id, |tool| {
            tool.name = name;
            tool.prompt = prompt;
        }) {
            close(s);
        }
    });
    let cancel = ui.button_as("Cancel", ButtonVariant::Ghost, move |s, _| close(s));
    let built_in = rewrite::built_in_tools().into_iter().find(|built_in| built_in.id == tool.id);
    let last = match built_in {
        Some(built_in) if built_in.prompt == tool.prompt && built_in.name == tool.name => None,
        Some(built_in) => {
            let id = tool.id.clone();
            Some(ui.button_as("Restore default", ButtonVariant::Ghost, move |s, _| {
                let (name, prompt) = (built_in.name.clone(), built_in.prompt.clone());
                if change_tool(s, &id, |tool| {
                    tool.name = name;
                    tool.prompt = prompt;
                }) {
                    close(s);
                }
            }))
        }
        None => {
            let id = tool.id.clone();
            let title = format!("Delete {}?", tool.name);
            Some(ui.button_as("Delete Tool…", ButtonVariant::Ghost, move |s, _| {
                let id = id.clone();
                s.confirm = Some(Confirm {
                    title: title.clone(),
                    body: "Its instructions are deleted. You can't undo this.".into(),
                    action: "Delete",
                    run: std::rc::Rc::new(move |s| {
                        if change(s, |tools| tools.retain(|tool| tool.id != id)) {
                            close(s);
                        }
                    }),
                });
            }))
        }
    };
    keys::text_form(ui, "tool", &tool.name, &tool.prompt)
        .child(row().gap(8.0).pt(4.0).child(save).child(cancel).children(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_tool_never_reuses_an_id() {
        let settings = crate::settings::get_default_settings();
        let mut tools = settings.rewrite_tools;
        for _ in 0..3 {
            let made = new_tool(&tools, &tools[0]);
            assert!(!tools.iter().any(|tool| tool.id == made.id));
            tools.push(made);
        }
        tools.remove(tools.len() - 2);
        assert_eq!(new_tool(&tools, &tools[0]).id, "custom-2");
    }
}
