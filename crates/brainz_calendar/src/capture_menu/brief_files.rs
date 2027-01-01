//! Local Markdown saves from the chat. Only the file controls can write.
use super::*;
use anyhow::ensure;
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt as _,
    path::Path,
};

pub(super) struct Picker {
    field: Entity<Editor>,
    results: Vec<String>,
    pending: bool,
    message: Option<String>,
}

pub(super) struct Draft {
    key: String,
    body: String,
    path: Entity<Editor>,
    existing: Option<(String, String)>,
    error: Option<String>,
}

#[derive(Clone, Copy)]
enum Mode {
    Create,
    Append,
    Replace,
}

fn suggested_path(request: &str, body: &str) -> String {
    let request = if meeting::save_request(request) {
        request
    } else {
        ""
    };
    for quote in ['`', '"'] {
        if let Some(path) = request
            .split(quote)
            .skip(1)
            .step_by(2)
            .find(|part| part.ends_with(".md"))
        {
            return path.to_owned();
        }
    }
    if let Some(path) = request
        .split_whitespace()
        .map(|word| word.trim_end_matches(['.', ',', '?']))
        .find(|word| word.ends_with(".md"))
    {
        return path.to_owned();
    }
    let title = body
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim_matches(|c: char| c.is_whitespace() || "#*_.-".contains(c))
        .replace(['/', ':', '\\'], "-")
        .chars()
        .filter(|c| !c.is_control())
        .take(72)
        .collect::<String>();
    format!(
        "Notes/{}.md",
        if title.is_empty() {
            "Chat note"
        } else {
            title.trim()
        }
    )
}

fn current(path: &Path) -> Result<String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "Choose a Markdown file.");
    let mut text = String::new();
    file.take(1_048_577).read_to_string(&mut text)?;
    ensure!(
        text.len() <= 1_048_576 && !text.contains('\0'),
        "Choose a text note under 1 MB."
    );
    Ok(text)
}

fn write_note(
    brain: &Path,
    name: &str,
    body: &str,
    mode: Mode,
    expected: Option<&(String, String)>,
) -> Result<Option<String>> {
    ensure!(
        !body.trim().is_empty() && body.len() <= 1_048_576 && !body.contains('\0'),
        "Choose a nonempty reply under 1 MB."
    );
    let relative = brainz_templates::relative_path(name)?;
    ensure!(
        relative.to_str() == Some(name)
            && name.ends_with(".md")
            && relative.components().count() <= 12
            && !name.chars().any(char::is_control),
        "Use a relative Markdown path like Notes/Plan.md."
    );
    let root = brain.canonicalize()?;
    let mut path = root.clone();
    let config = proactive::preferences_for(&root)?;
    for component in relative.iter() {
        let part = component.to_string_lossy();
        path.push(component);
        ensure!(
            !part.starts_with('.')
                && !matches!(
                    part.to_ascii_lowercase().as_str(),
                    "agents.md"
                        | "claude.md"
                        | "node_modules"
                        | "target"
                        | "vendor"
                        | "agent log"
                        | "agent prompts"
                )
                && !path.join(".git").exists()
                && !config
                    .exclude_prefixes
                    .iter()
                    .any(|prefix| path.starts_with(root.join(prefix.trim_end_matches('/')))),
            "Choose a regular note inside the paired Brain."
        );
        match path.symlink_metadata() {
            Ok(meta) => ensure!(!meta.is_symlink(), "Choose a path without links."),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    let contents = match mode {
        Mode::Create if path.try_exists()? => return Ok(Some(current(&path)?)),
        Mode::Create => body.to_owned(),
        Mode::Append | Mode::Replace => {
            let (old_name, old) = expected.context("Review this file first.")?;
            ensure!(
                old_name == name && current(&path)? == *old,
                "The note changed. Review the latest file before saving."
            );
            if matches!(mode, Mode::Append) {
                format!("{old}\n\n{body}")
            } else {
                body.to_owned()
            }
        }
    };
    ensure!(contents.len() <= 1_048_576, "Note would exceed 1 MB.");
    let folder = path.parent().context("Missing folder")?;
    fs::create_dir_all(folder)?;
    ensure!(folder.canonicalize()? == folder, "Brain folder changed.");
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    temp.write_all(contents.as_bytes())?;
    temp.as_file().sync_all()?;
    if let Some((_, old)) = expected.filter(|_| !matches!(mode, Mode::Create)) {
        ensure!(current(&path)? == *old, "The note changed. Reopen it.");
        temp.persist(&path)?;
    } else {
        temp.persist_noclobber(&path)?;
    }
    ensure!(
        current(&path)? == contents,
        "Could not verify the saved file."
    );
    Ok(None)
}

impl Draft {
    pub(super) fn new(part: &Section, window: &mut Window, cx: &mut App) -> Self {
        let name = part
            .saved_note
            .clone()
            .unwrap_or_else(|| suggested_path(&part.title, &part.body));
        let path = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_text(name, window, cx);
            editor
        });
        Self {
            key: part.key.clone(),
            body: part.body.clone(),
            path,
            existing: None,
            error: None,
        }
    }
}

fn check_open_edits(brain: &Path, name: &str, cx: &App) -> Result<()> {
    let relative = brainz_templates::relative_path(name)?;
    let target = brain.join(relative);
    let canonical = target.canonicalize().ok();
    for handle in cx.windows() {
        let Some(window) = handle.downcast::<workspace::MultiWorkspace>() else {
            continue;
        };
        let Ok(container) = window.read(cx) else {
            continue;
        };
        for workspace in container.workspaces() {
            let workspace = workspace.read(cx);
            let project = workspace.project().read(cx);
            for item in workspace.items(cx).filter(|item| item.is_dirty(cx)) {
                if let Some(path) = item
                    .project_path(cx)
                    .and_then(|path| project.absolute_path(&path, cx))
                {
                    ensure!(
                        path != target
                            && !(canonical.is_some() && path.canonicalize().ok() == canonical),
                        "This note has unsaved edits. Save them before writing from chat."
                    );
                }
            }
        }
    }
    Ok(())
}

impl ResultNote {
    pub(super) fn toggle_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(brief) = &mut self.brief else {
            return;
        };
        if brief.picker.take().is_none() {
            let field = cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Find a note by name or text", window, cx);
                editor
            });
            window.focus(&field.focus_handle(cx), cx);
            brief.picker = Some(Picker {
                field,
                results: Vec::new(),
                pending: false,
                message: None,
            });
            self.search_notes(None, cx);
        } else {
            window.focus(&brief.input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn search_notes(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        let brain = self
            .request_brain(cx)
            .and_then(|path| path.context("Open your paired Brain."));
        let Some(picker) = self.brief.as_mut().and_then(|b| b.picker.as_mut()) else {
            return;
        };
        if picker.pending {
            return;
        }
        let field = picker.field.clone();
        let query = field.read(cx).text(cx);
        picker.pending = true;
        picker.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let brain = brain?;
                    let mut results = Vec::new();
                    let mut file = None;
                    if let Some(name) = name {
                        let text = proactive::selected_markdown(&brain, &name)?;
                        file = Some((name, text));
                    } else {
                        results = proactive::search_picker(&brain, &query)?
                            .iter()
                            .filter_map(|item| item.lines().next().map(str::to_owned))
                            .collect();
                    }
                    Ok::<_, anyhow::Error>((brain, results, file))
                })
                .await;
            this.update(cx, |this, cx| {
                let current = this.request_brain(cx);
                let Some(brief) = &mut this.brief else {
                    return;
                };
                let Some(picker) = &mut brief.picker else {
                    return;
                };
                if picker.field != field {
                    return;
                }
                picker.pending = false;
                match result {
                    Err(error) => picker.message = Some(error.to_string()),
                    Ok((brain, _, _)) if current.ok().flatten() != Some(brain.clone()) => {
                        picker.message = Some("Switch back to this Brain.".into())
                    }
                    Ok((_, _, Some((name, text)))) => {
                        if this.images.can_add()
                            && this
                                .images
                                .files
                                .iter()
                                .map(|(_, file)| file.len())
                                .sum::<usize>()
                                + text.len()
                                <= 65536
                        {
                            this.images.files.push((name, text));
                            brief.picker = None;
                        } else {
                            picker.message =
                                Some("Attach up to four items and 64 KB of text.".into());
                        }
                    }
                    Ok((_, results, None)) => {
                        if results.is_empty() {
                            picker.message = Some("No notes found.".into());
                        }
                        picker.results = results;
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    pub(super) fn note_picker(&self, picker: &Picker, cx: &Context<Self>) -> AnyElement {
        let mut panel = v_flex().w_full().min_w_0().gap_1().child(
            h_flex()
                .gap_1()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .p_1()
                        .rounded_md()
                        .bg(cx.theme().colors().editor_background)
                        .child(picker.field.clone()),
                )
                .child(
                    Button::new("search-brain", "Search")
                        .color(ink(0x3455ae))
                        .size(ButtonSize::Compact)
                        .disabled(picker.pending)
                        .on_click(cx.listener(|this, _, _, cx| this.search_notes(None, cx))),
                ),
        );
        if picker.pending {
            panel = panel.child("Reading notes…");
        } else if let Some(message) = &picker.message {
            panel = panel.child(message.clone());
        }
        if !picker.results.is_empty() && !picker.pending {
            let mut list = v_flex()
                .id("brain-matches")
                .max_h(px(114.))
                .overflow_y_scroll();
            for (index, name) in picker.results.iter().enumerate() {
                let name = name.clone();
                list = list.child(
                    div()
                        .id(("attach-brain-note", index))
                        .cursor_pointer()
                        .p_1()
                        .rounded_md()
                        .text_size(px(12.))
                        .hover(|s| s.bg(rgb(TINT)))
                        .tooltip(Tooltip::text(format!("Attach {name}")))
                        .child(div().truncate().child(format!("+ {name}")))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.search_notes(Some(name.clone()), cx)
                        })),
                );
            }
            panel = panel.child(list);
        }
        panel.into_any_element()
    }

    pub(in crate::capture_menu::result_note) fn picker_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(brief) = self.brief.as_mut()
            && brief
                .file
                .as_ref()
                .is_some_and(|draft| draft.path.focus_handle(cx).is_focused(window))
        {
            if key == "escape" {
                cx.stop_propagation();
                brief.file = None;
                window.focus(&brief.input.focus_handle(cx), cx);
                cx.notify();
            }
            return true;
        }
        if !self
            .brief
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .is_some_and(|picker| picker.field.focus_handle(cx).is_focused(window))
        {
            return false;
        }
        if key == "enter" {
            cx.stop_propagation();
            self.search_notes(None, cx);
        }
        if key == "escape" {
            cx.stop_propagation();
            self.toggle_notes(window, cx);
        }
        true
    }

    fn save_reply(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let result = (|| -> Result<()> {
            let brain = self
                .request_brain(cx)?
                .context("Open this document’s paired Brain.")?;
            let brief = self.brief.as_mut().context("Open the document.")?;
            let draft = brief.file.as_mut().context("Choose a reply.")?;
            let name = draft.path.read(cx).text(cx).trim().to_owned();
            let key = draft.key.clone();
            check_open_edits(&brain, &name, cx)?;
            ensure!(
                brief
                    .parts
                    .iter()
                    .any(|item| item.key == key && item.body == draft.body),
                "Reply changed. Choose it again."
            );
            if let Some(previous) =
                write_note(&brain, &name, &draft.body, mode, draft.existing.as_ref())?
            {
                draft.existing = Some((name, previous));
                draft.error = None;
                return Ok(());
            }
            brief.file = None;
            if let Err(error) =
                brief.apply(&self.root, self.id, &key, Change::SavedNote(name.clone()))
            {
                brief.message = Some(format!(
                    "Saved {name}. Could not record the path in chat. {error}"
                ));
            } else {
                brief.message = None;
            }
            Ok(())
        })();
        if let Err(error) = result
            && let Some(brief) = &mut self.brief
            && let Some(draft) = &mut brief.file
        {
            draft.existing = None;
            draft.error = Some(error.to_string());
        }
        cx.notify();
    }

    pub(super) fn file_panel(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let button = |id: &'static str, label: &'static str, mode| {
            Button::new(id, label)
                .size(ButtonSize::Compact)
                .color(ink(0x3455ae))
                .on_click(cx.listener(move |this, _, _, cx| this.save_reply(mode, cx)))
        };
        let mut controls = h_flex().gap_1().flex_wrap();
        let mut panel = v_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .p_2()
            .rounded_lg()
            .bg(rgb(TINT))
            .debug_selector(|| "save-brain-panel".into())
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Save full reply to Brain"),
            )
            .child(
                div()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(draft.body.lines().next().unwrap_or_default().to_owned()),
            );
        if let Some((path, previous)) = &draft.existing {
            panel = panel
                .child(div().child(format!("{path} already exists.")))
                .child(
                    div()
                        .max_h(px(82.))
                        .id("existing-note")
                        .overflow_y_scroll()
                        .bg(gpui::white())
                        .p_1()
                        .child(previous.clone()),
                );
            controls = controls
                .child(button("append-note", "Append", Mode::Append))
                .child(button("replace-note", "Replace file", Mode::Replace))
                .child(
                    Button::new("rename-note", "Rename")
                        .size(ButtonSize::Compact)
                        .color(ink(MUTED))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(file) = this.brief.as_mut().and_then(|b| b.file.as_mut()) {
                                file.existing = None;
                            }
                            cx.notify();
                        })),
                );
        } else {
            panel = panel.child(
                div()
                    .p_1()
                    .rounded_md()
                    .bg(cx.theme().colors().editor_background)
                    .child(draft.path.clone()),
            );
            controls = controls.child(button("create-note", "Create file", Mode::Create));
        }
        if let Some(error) = &draft.error {
            panel = panel.child(div().text_color(rgb(0xab3340)).child(error.clone()));
        }
        panel
            .child(
                controls.child(
                    div().debug_selector(|| "cancel-brain-save".into()).child(
                        Button::new("cancel-note", "Cancel")
                            .color(ink(MUTED))
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(brief) = &mut this.brief {
                                    brief.file = None;
                                }
                                cx.notify();
                            })),
                    ),
                ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[gpui::test]
    async fn protect_unsaved_workspace_edits(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(db::AppDatabase::test_new());
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary Brain");
        let brain = directory.path().canonicalize().expect("test path");
        let filesystem = project::FakeFs::new(cx.executor());
        filesystem
            .insert_tree(&brain, serde_json::json!({"Agenda.md":"Meeting"}))
            .await;
        let project = project::Project::test(filesystem, [brain.as_path()], cx).await;
        let (host, cx) = cx
            .add_window_view(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = host.read_with(cx, |host, _| host.workspace().clone());
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(brain.join("Agenda.md"), Default::default(), window, cx)
            })
            .await
            .expect("open");
        let editor = workspace.read_with(cx, |workspace, cx| {
            workspace.active_item_as::<Editor>(cx).expect("editor")
        });
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("unsaved text", window, cx)
        });
        cx.cx.update(|cx| {
            assert!(check_open_edits(&brain, "Agenda.md", cx).is_err());
            assert!(check_open_edits(&brain, "Other.md", cx).is_ok());
        });
    }

    #[test]
    fn save_is_scoped_and_verified_and_never_replaces_an_unreviewed_version() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let brain = directory.path();
        let text =
            "# AI PM Interview Template\n\n|Time|Question|\n|---|---|\n|0–3|How do you use AI?|";
        let name = suggested_path("Store this in the Brain", text);
        assert_eq!(name, "Notes/AI PM Interview Template.md");
        assert_eq!(
            suggested_path("Save as `wiki/a file.md`", text),
            "wiki/a file.md"
        );
        assert!(write_note(brain, &name, text, Mode::Create, None)?.is_none());
        let path = brain.join(&name);
        assert_eq!(fs::read_to_string(&path)?, text);
        assert_eq!(proactive::selected_markdown(brain, &name)?, text);
        assert!(proactive::selected_markdown(brain, "../outside.md").is_err());
        let old =
            write_note(brain, &name, "update", Mode::Create, None)?.context("missing conflict")?;
        assert_eq!(old, text);
        let reviewed = (name.clone(), old);
        assert!(write_note(brain, &name, "update", Mode::Append, Some(&reviewed))?.is_none());
        assert!(write_note(brain, &name, "wrong", Mode::Replace, Some(&reviewed)).is_err());
        let appended = fs::read_to_string(&path)?;
        assert_eq!(appended, format!("{text}\n\nupdate"));
        write_note(
            brain,
            &name,
            "revised",
            Mode::Replace,
            Some(&(name.clone(), appended)),
        )?;
        assert_eq!(fs::read_to_string(&path)?, "revised");
        let outside = tempfile::tempdir()?;
        std::os::unix::fs::symlink(outside.path(), brain.join("linked"))?;
        for bad in [
            "../outside.md",
            "/tmp/elsewhere.md",
            ".git/notes.md",
            "linked/file.md",
            "AGENTS.md",
            "readme.html",
        ] {
            assert!(write_note(brain, bad, text, Mode::Create, None).is_err());
        }
        assert!(!outside.path().join("file.md").exists());
        Ok(())
    }
}
