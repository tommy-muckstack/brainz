use super::*;
#[path = "brief_format.rs"]
mod brief_format;
#[path = "brief_images.rs"]
mod brief_images;
use crate::dot_work::{Status, Work};
use editor::{MultiBufferOffset, ToOffset as _};
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

#[path = "meeting_brief.rs"]
mod meeting_brief;
use meeting_brief::AgentArtifact;
#[path = "brief_canvas.rs"]
mod brief_canvas;
#[path = "brief_chart.rs"]
mod brief_chart;
#[path = "brief_tools.rs"]
mod brief_tools;
#[path = "wireframe_png.rs"]
mod wireframe_png;
use brief_tools::Insert;

impl chat_images::Chat for ResultNote {
    const ARTIFACT: bool = true;
    fn tray(&mut self) -> &mut chat_images::Tray {
        &mut self.images
    }
    fn field(&self) -> &Entity<Editor> {
        self.brief
            .as_ref()
            .map_or(&self.editor, |brief| &brief.input)
    }
}

pub(super) struct ResultNote {
    images: chat_images::Tray,
    screenshots: brief_images::Screenshots,
    approval: Option<Uuid>,
    suggestion: Option<dot_work::Suggestion>,
    brief: Option<AgentArtifact>,
    rating_key: String,
    insert: Option<Insert>,
    selection: Range<usize>,
    root: PathBuf,
    id: Uuid,
    title: String,
    project: String,
    face: worker_faces::Face,
    original: String,
    editor: Entity<Editor>,
    source: Entity<Editor>,
    viewing_original: bool,
    pinned: bool,
    local: bool,
    dirty: bool,
    error: bool,
    copied: bool,
    pending: Option<gpui::Task<()>>,
    /// The text as of the last edit, to tell an Enter from other typing.
    last_text: String,
    /// Tables drawn over their Markdown in the editable text and the original.
    editor_tables: Vec<editor::display_map::CustomBlockId>,
    source_tables: Vec<editor::display_map::CustomBlockId>,
    _edits: gpui::Subscription,
    _selections: gpui::Subscription,
    _quit: gpui::Subscription,
    _removed: gpui::Task<()>,
    _transparent: gpui::Subscription,
}

pub(super) fn after_rejection(root: &Path, outcome: codex_work::meeting::Rejection, cx: &mut App) {
    use codex_work::meeting::Rejection;
    match outcome {
        Rejection::Suggestion => {}
        Rejection::Deleted(id) => {
            close_deleted(root, id, cx);
            for handle in cx
                .windows()
                .into_iter()
                .filter_map(|window| window.downcast::<MenuView>())
            {
                handle
                    .update(cx, |menu, _, cx| {
                        if menu.dot_root == root
                            && let Some(inbox) = &mut menu.dot_inbox
                        {
                            inbox.items.retain(|item| item.id != id);
                            cx.notify();
                        }
                    })
                    .log_err();
            }
        }
        Rejection::Updated(id) => {
            for handle in cx
                .windows()
                .into_iter()
                .filter_map(|window| window.downcast::<ResultNote>())
            {
                handle
                    .update(cx, |note, window, cx| {
                        if note.root == root && note.id == id {
                            note.refresh_brief(window, cx);
                        }
                    })
                    .log_err();
            }
        }
    }
    cx.defer(sync_notice);
    cx.defer(quick_capture::refresh_avatar);
    cx.refresh_windows();
}

pub(super) fn jump_to_section(root: &Path, id: Uuid, key: &str, cx: &mut App) {
    for window in cx
        .windows()
        .into_iter()
        .filter_map(|handle| handle.downcast::<ResultNote>())
    {
        if window
            .read(cx)
            .is_ok_and(|note| note.id == id && note.root == root)
        {
            window
                .update(cx, |note, window, cx| {
                    note.select_part(key.to_owned(), window, cx);
                    note.reveal_signal(window, cx);
                })
                .log_err();
            break;
        }
    }
}

pub(super) fn close_deleted(root: &Path, id: Uuid, cx: &mut App) {
    for handle in cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<ResultNote>())
    {
        if handle
            .read(cx)
            .is_ok_and(|note| note.local && note.root == root && note.id == id)
        {
            handle
                .update(cx, |note, window, _| {
                    note.pending = None;
                    note.dirty = false;
                    window.remove_window();
                })
                .log_err();
        }
    }
    cx.default_global::<MenuState>().calls.remove_work(root, id);
    cx.defer(sync_notice);
}

impl MenuView {
    pub(super) fn result_is_open(&self, id: Uuid, cx: &App) -> bool {
        cx.windows()
            .into_iter()
            .filter_map(|handle| handle.downcast::<ResultNote>())
            .any(|handle| {
                handle
                    .read(cx)
                    .is_ok_and(|note| note.root == self.dot_root && note.id == id)
            })
    }

    pub(super) fn open_result(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_ready = None;
        let Some(inbox) = &self.dot_inbox else { return };
        let Some(work) = inbox.items.iter().find(|work| {
            work.id == id && (work.status == Status::Ready || inbox.mode == DotMode::Codex)
        }) else {
            return;
        };
        let local = inbox.mode == DotMode::Codex;
        if !local
            && let Some(url) = work
                .review_url
                .as_deref()
                .and_then(dot_work::external)
                .or_else(|| work.url.as_deref().and_then(dot_work::chatgpt_link))
        {
            cx.open_url(url.as_str());
            return;
        }
        if !self.same_brain(cx)
            || work
                .temporary_until
                .is_some_and(|until| until <= chrono::Utc::now())
        {
            self.error = Some("Result unavailable. Reopen the avatar.".into());
            cx.notify();
            return;
        }
        let root = self.dot_root.clone();
        // A live reply merges back into its parent. Keep that document open
        // so the reply and subsequent steering stay in the same conversation.
        let id = if local && work.approval.is_none() && work.status.active() {
            work.meeting
                .as_ref()
                .and_then(codex_work::meeting::task_id)
                .unwrap_or(id)
        } else {
            id
        };
        let work = if local {
            match codex_work::artifact(&root, id) {
                Ok(work) => work,
                Err(error) => {
                    self.error = Some(error.to_string());
                    cx.notify();
                    return;
                }
            }
        } else {
            work.clone()
        };
        let ready = work.status == Status::Ready;
        let version = work.updated_at;
        let signal = Self::priority_signal(&work).map(|(key, _)| key.to_owned());
        let project = self.project_name(&work);
        let face = cx
            .default_global::<MenuState>()
            .worker_faces
            .result_face(id);
        let display = window.display(cx).map(|display| display.id());
        let opened = show_result(root, work, project, face, local, display, cx);
        if let Err(error) = opened {
            self.error = Some(format!("Could not open result. {error}"));
            cx.notify();
        } else if local && ready {
            if let Some(key) = signal {
                jump_to_section(&self.dot_root, id, &key, cx);
            }
            let state = cx.default_global::<MenuState>();
            if state.work_root.as_deref() == Some(self.dot_root.as_path()) {
                state.viewed.insert((id, version));
                cx.defer(quick_capture::refresh_avatar);
            }
        }
    }
}

/// Opens a finished result in its note window, or brings it forward if it is
/// already open, catching it up with any revision that finished since.
pub(super) fn show_result(
    root: PathBuf,
    work: Work,
    project: String,
    face: worker_faces::Face,
    local: bool,
    display: Option<DisplayId>,
    cx: &mut App,
) -> Result<()> {
    let id = work.id;
    let version = work.updated_at;
    let ready = work.status == Status::Ready;
    let saved_root = root.clone();
    let approval = work.approval.as_ref().map(|(token, _)| *token);
    let size = if !local && work.sections.is_empty() {
        gpui::size(px(480.), px(540.))
    } else {
        let available = display
            .and_then(|id| cx.find_display(id))
            .or_else(|| cx.primary_display())
            .map(|display| display.bounds().size);
        let ideal = gpui::size(px(1000.), px(680.));
        available.map_or(ideal, |size| {
            gpui::size(
                ideal.width.min(size.width - px(32.)),
                ideal.height.min(size.height - px(64.)),
            )
        })
    };
    let bounds = Bounds::centered(display, size, cx);
    for handle in cx
        .windows()
        .into_iter()
        .filter_map(|handle| handle.downcast::<ResultNote>())
    {
        let note = handle.read(cx)?;
        if note.root == root && note.id == id {
            handle.update(cx, |note, window, cx| {
                if note.brief.is_some() {
                    note.refresh_brief(window, cx);
                    note.focus(window, cx);
                    return;
                }
                note.rating_key = codex_work::meeting::run_key(&work);
                note.suggestion = work.suggestion.clone();
                // A revision may have finished while this note was open.
                if let Some(latest) = work.result.as_deref()
                    && note.original != latest
                    && note.save(cx)
                {
                    let had_edits = note.editor.read(cx).text(cx) != note.original;
                    note.original = latest.to_owned();
                    note.source = note_editor(latest, true, window, cx);
                    if !had_edits {
                        note.editor.update(cx, |editor, cx| {
                            editor.set_text(latest.to_owned(), window, cx)
                        });
                    }
                    // Keep showing the user's edits; the revision stays the original.
                    note.viewing_original = false;
                    note.copied = false;
                    decorate(&note.source.clone(), false, window, cx);
                    note.refresh_tables(true, window, cx);
                    cx.notify();
                }
                note.focus(window, cx)
            })?;
            if local && ready && approval.is_none() {
                codex_work::meeting::mark_read(&root, id, version).log_err();
            }
            return Ok(());
        }
    }
    cx.open_window(
        WindowOptions {
            is_movable: true,
            ..popup(bounds, true, display)
        },
        move |window, cx| {
            let view = cx.new(|cx| ResultNote::new(root, work, project, face, local, window, cx));
            view.update(cx, |note, cx| {
                note.decorate(window, cx);
                decorate(&note.source.clone(), false, window, cx);
            });
            let note = view.read(cx);
            let input = note
                .brief
                .as_ref()
                .filter(|b| (b.open || b.running.is_some()) && approval.is_none())
                .map_or(&note.editor, |b| &b.input);
            focus_input_panel(input.focus_handle(cx), window, cx);
            view
        },
    )?;
    if local && ready && approval.is_none() {
        codex_work::meeting::mark_read(&saved_root, id, version).log_err();
    }
    Ok(())
}

pub(super) fn note_editor(
    text: &str,
    read_only: bool,
    window: &mut Window,
    cx: &mut App,
) -> Entity<Editor> {
    cx.new(|cx| {
        let buffer = cx.new(|cx| language::Buffer::local(text, cx));
        let buffer = cx.new(|cx| editor::MultiBuffer::singleton(buffer, cx));
        let mut editor = Editor::new(editor::EditorMode::full(), buffer, None, window, cx);
        editor.set_read_only(read_only);
        editor.set_note_arrows(true);
        editor.set_show_gutter(false, cx);
        editor.set_show_line_numbers(false, cx);
        editor.set_show_horizontal_scrollbar(false, cx);
        editor.set_show_indent_guides(false, cx);
        editor.set_show_git_diff_gutter(false, cx);
        editor.set_show_code_actions(false, cx);
        editor.set_show_runnables(false, cx);
        editor.set_show_breakpoints(false, cx);
        editor.set_show_wrap_guides(false, cx);
        editor.set_soft_wrap();
        editor.set_text_style_refinement(gpui::TextStyleRefinement {
            // CoreText needs distinct faces here. A single variable face can
            // resolve both the regular and bold runs to the same font ID.
            font_family: Some("Helvetica Neue".into()),
            font_size: Some(px(16.).into()),
            ..Default::default()
        });
        editor
    })
}

impl ResultNote {
    fn subscribe_editor(
        editor: &Entity<Editor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (gpui::Subscription, gpui::Subscription) {
        let edits = cx.subscribe_in(
            editor,
            window,
            |this, editor, event: &editor::EditorEvent, window, cx| {
                if matches!(event, editor::EditorEvent::BufferEdited) {
                    let text = editor.read(cx).text(cx);
                    let previous = std::mem::replace(&mut this.last_text, text.clone());
                    let cursor = editor.update(cx, |editor, cx| {
                        let snapshot = editor.display_snapshot(cx);
                        editor
                            .selections
                            .newest::<MultiBufferOffset>(&snapshot)
                            .head()
                            .0
                    });
                    let continued = brief_format::continue_list(&previous, &text, Some(cursor));
                    // Deferred: this event is still inside the editor's update.
                    cx.defer_in(window, move |this, window, cx| {
                        if !continued.is_empty() {
                            this.editor.update(cx, |editor, cx| {
                                editor.edit(
                                    continued.into_iter().rev().map(|(range, replacement)| {
                                        (
                                            MultiBufferOffset(range.start)
                                                ..MultiBufferOffset(range.end),
                                            replacement,
                                        )
                                    }),
                                    cx,
                                );
                            });
                        }
                        this.decorate(window, cx);
                    });
                    this.copied = false;
                    if this.local {
                        this.dirty = true;
                        this.pending = Some(cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(400))
                                .await;
                            this.update(cx, |note, cx| {
                                note.save(cx);
                                cx.notify();
                            })
                            .log_err();
                        }));
                    }
                    cx.notify();
                }
            },
        );
        let selections = cx.subscribe_in(
            editor,
            window,
            |this, _, event: &editor::EditorEvent, window, cx| {
                if matches!(event, editor::EditorEvent::SelectionsChanged { .. }) {
                    this.refresh_tables(false, window, cx);
                    this.selection = this.editor.update(cx, |editor, cx| {
                        let snapshot = editor.display_snapshot(cx);
                        let selection = editor
                            .selections
                            .newest::<MultiBufferOffset>(&snapshot)
                            .range();
                        selection.start.0..selection.end.0
                    });
                    cx.notify();
                }
            },
        );
        (edits, selections)
    }

    fn new(
        root: PathBuf,
        mut work: Work,
        project: String,
        face: worker_faces::Face,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = work.id;
        let approval = work.approval.as_ref().map(|(token, _)| *token);
        if local {
            codex_work::meeting::prepare_document(&mut work);
        }
        let face = if local {
            worker_faces::chosen(&work)
                .unwrap_or_else(|| worker_faces::lead(&work).map_or(face, |role| role.face()))
        } else {
            face
        };
        let brief = local
            .then(|| AgentArtifact::new(&root, &work, window, cx))
            .flatten();
        let grouped = brief.is_some();
        let mut brief = brief;
        if let Some(artifact) = &mut brief {
            artifact.load_attachments(&root, cx);
        }
        let rating_key = codex_work::meeting::run_key(&work);
        let original = brief
            .as_ref()
            .and_then(AgentArtifact::body)
            .or(work.result)
            .unwrap_or(work.milestone);
        let opening = work
            .edited_result
            .clone()
            .filter(|_| !grouped)
            .unwrap_or_else(|| original.clone());
        let editor = note_editor(
            &opening,
            approval.is_some() || work.status != Status::Ready,
            window,
            cx,
        );
        if let Some(brief) = &brief {
            brief.paper_editor(&editor, cx);
        }
        let source = note_editor(&original, true, window, cx);
        let (edits, selections) = Self::subscribe_editor(&editor, window, cx);
        #[cfg(target_os = "macos")]
        make_resizable(window);
        #[cfg(target_os = "macos")]
        chat_images::accept_text(window);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |this, cx| {
                let saved = this.save(cx);
                cx.notify();
                saved
            })
            .unwrap_or(true)
        });
        // Closes only when the brief itself is gone, never on a timer.
        let removed = {
            let root = root.clone();
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if grouped
                        && this
                            .update_in(cx, |note, window, cx| note.refresh_brief(window, cx))
                            .is_err()
                    {
                        break;
                    }
                    if !codex_work::result_available(&root, id) {
                        cx.update(|window, _| window.remove_window()).log_err();
                        break;
                    }
                }
            })
        };
        Self {
            images: Default::default(),
            screenshots: brief_images::Screenshots::new(work.id),
            approval,
            root,
            id,
            suggestion: if local && work.edited_result.is_none() {
                work.suggestion
            } else {
                None
            },
            brief,
            rating_key,
            insert: None,
            selection: 0..0,
            title: work.title,
            face,
            project,
            original,
            editor,
            source,
            viewing_original: false,
            pinned: false,
            local,
            dirty: false,
            error: false,
            copied: false,
            pending: None,
            last_text: opening,
            editor_tables: Vec::new(),
            source_tables: Vec::new(),
            _edits: edits,
            _selections: selections,
            _quit: cx.on_app_quit(|this, cx| {
                if !this.save(cx) {
                    log::warn!("Could not save a result note before quitting");
                }
                async {}
            }),
            _removed: removed,
            _transparent: keep_transparent(window, cx),
        }
    }

    fn visible(&self) -> &Entity<Editor> {
        if self.viewing_original {
            &self.source
        } else {
            &self.editor
        }
    }

    fn focus(&self, window: &mut Window, cx: &mut App) {
        focus_input_panel(self.visible().focus_handle(cx), window, cx);
    }

    fn save(&mut self, cx: &App) -> bool {
        if self.dirty {
            let text = self.editor.read(cx).text(cx);
            self.error = if let Some(brief) = &mut self.brief {
                brief.save(&self.root, self.id, text).log_err().is_none()
            } else {
                codex_work::save_result_edit(&self.root, self.id, &self.original, &text).is_err()
            };
            self.dirty = self.error;
        }
        !self.error
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.save(cx) {
            window.remove_window();
        } else {
            cx.notify();
        }
    }
}

struct BriefFold;

/// A fold that draws `range` as nothing, for formatting markers.
fn hidden_marker(
    buffer: &editor::MultiBufferSnapshot,
    range: Range<usize>,
) -> editor::display_map::Crease<editor::Anchor> {
    marker_crease(
        buffer,
        range,
        Arc::new(|_, _, _| gpui::Empty.into_any_element()),
    )
}

fn marker_crease(
    buffer: &editor::MultiBufferSnapshot,
    range: Range<usize>,
    render: Arc<
        dyn Send
            + Sync
            + Fn(editor::display_map::FoldId, Range<editor::Anchor>, &mut App) -> AnyElement,
    >,
) -> editor::display_map::Crease<editor::Anchor> {
    editor::display_map::Crease::inline(
        buffer.anchor_after(MultiBufferOffset(range.start))
            ..buffer.anchor_before(MultiBufferOffset(range.end)),
        editor::FoldPlaceholder {
            render,
            constrain_width: false,
            merge_adjacent: false,
            type_tag: Some(std::any::TypeId::of::<BriefFold>()),
            ..Default::default()
        },
        |_, _, _, _, _| gpui::Empty,
        |_, _, _, _| gpui::Empty,
    )
}

/// Draws the Markdown in `editor` as formatting: markers and heading hashes
/// fold away, bullets become dots, checkboxes become boxes you can tick, and
/// styled words are bold, italic or underlined.
fn decorate(editor: &Entity<Editor>, paper: bool, window: &mut Window, cx: &mut App) {
    let weak = editor.downgrade();
    let muted = cx.theme().colors().text_muted;
    let accent = cx.theme().colors().text_accent;
    let border = cx.theme().colors().text.opacity(0.76);
    let check_ink = cx.theme().colors().editor_background;
    let ink = cx.theme().colors().text;
    let (muted, accent, border, check_ink, ink) = if paper {
        (
            gpui::rgb(0x728195).into(),
            gpui::rgb(0x405aa3).into(),
            gpui::rgb(0x79879b).into(),
            gpui::white(),
            gpui::rgb(0x1b2733).into(),
        )
    } else {
        (muted, accent, border, check_ink, ink)
    };
    let mut wanted = Vec::new();
    editor.update(cx, |editor, cx| {
        let text = editor.text(cx);
        let buffer = editor.buffer().read(cx).snapshot(cx);
        let caret = (!editor.read_only(cx)).then(|| {
            let snapshot = editor.display_snapshot(cx);
            editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .head()
                .0
        });
        editor.remove_folds_with_type(
            &[MultiBufferOffset(0)..MultiBufferOffset(text.len())],
            std::any::TypeId::of::<BriefFold>(),
            false,
            cx,
        );
        let runs = brief_format::styled_runs(&text);
        let mut creases: Vec<_> = runs
            .iter()
            .flat_map(|run| [run.open.clone(), run.close.clone()])
            .map(|range| hidden_marker(&buffer, range))
            .collect();
        let anchor = |range: Range<usize>| {
            buffer.anchor_after(MultiBufferOffset(range.start))
                ..buffer.anchor_before(MultiBufferOffset(range.end))
        };
        let mut bold: Vec<_> = runs
            .iter()
            .filter(|run| run.mark == brief_format::Mark::Bold && !run.inner.is_empty())
            .map(|run| anchor(run.inner.clone()))
            .collect();
        let styled = |mark| {
            runs.iter()
                .filter(|run| run.mark == mark && !run.inner.is_empty())
                .map(|run| anchor(run.inner.clone()))
                .collect::<Vec<_>>()
        };
        let italic = styled(brief_format::Mark::Italic);
        let underline = styled(brief_format::Mark::Underline);
        for (index, (shade, _)) in brief_format::INKS.iter().enumerate() {
            let ranges = styled(brief_format::Mark::Color(Some(index)));
            let key = editor::HighlightKey::BrainzInk(index);
            editor.clear_highlights(key, cx);
            if !ranges.is_empty() {
                let color = if paper {
                    *shade
                } else {
                    ui::BRAINZ_TAB_COLORS[index].1
                };
                editor.highlight_text(
                    key,
                    ranges,
                    gpui::HighlightStyle {
                        color: Some(gpui::rgb(color).into()),
                        ..Default::default()
                    },
                    cx,
                );
            }
        }
        let mut checked = Vec::new();
        let mut line_start = 0;
        for line in text.split('\n') {
            if let Some((marker, _)) = brief_format::heading(line) {
                creases.push(hidden_marker(&buffer, line_start..line_start + marker));
                bold.push(anchor(line_start + marker..line_start + line.len()));
            } else if let Some(prefix) = brief_format::list_prefix(line) {
                let range = line_start + prefix.indent..line_start + prefix.len;
                match prefix.kind {
                    brief_format::List::Bullet => creases.push(marker_crease(
                        &buffer,
                        range,
                        Arc::new(move |_, _, _| {
                            div()
                                .w(px(21.))
                                .h(px(22.))
                                .flex()
                                .items_center()
                                .pl(px(3.))
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded(px(if prefix.indent >= 8 { 1. } else { 3. }))
                                        .border_1()
                                        .border_color(ink.opacity(0.8))
                                        .when(prefix.indent == 0 || prefix.indent >= 8, |dot| {
                                            dot.bg(ink.opacity(0.8))
                                        }),
                                )
                                .into_any_element()
                        }),
                    )),
                    brief_format::List::Task => {
                        if prefix.checked {
                            checked.push(anchor(line_start + prefix.len..line_start + line.len()));
                        }
                        let weak = weak.clone();
                        let done = prefix.checked;
                        creases.push(marker_crease(
                            &buffer,
                            range,
                            Arc::new(move |fold, range, _| {
                                let weak = weak.clone();
                                div()
                                    .id(fold)
                                    .w(px(24.))
                                    .h(px(22.))
                                    .flex()
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(17.))
                                            .rounded(px(4.))
                                            .border_2()
                                            .border_color(if done { accent } else { border })
                                            .bg(if done { accent } else { ink.opacity(0.08) })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(done, |check| {
                                                check.child(
                                                    Icon::new(IconName::Check)
                                                        .size(IconSize::XSmall)
                                                        .color(Color::Custom(check_ink)),
                                                )
                                            }),
                                    )
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation()
                                    })
                                    .on_click(move |_, _, cx| {
                                        cx.stop_propagation();
                                        weak.update(cx, |editor, cx| {
                                            if editor.read_only(cx) {
                                                return;
                                            }
                                            let text = editor.text(cx);
                                            let snapshot = editor.buffer().read(cx).snapshot(cx);
                                            let at = range.start.to_offset(&snapshot).0;
                                            let line_start = text[..at.min(text.len())]
                                                .rfind('\n')
                                                .map_or(0, |index| index + 1);
                                            if let Some((range, replacement)) =
                                                brief_format::toggle_checkbox(&text, line_start)
                                            {
                                                editor.edit(
                                                    [(
                                                        MultiBufferOffset(range.start)
                                                            ..MultiBufferOffset(range.end),
                                                        replacement,
                                                    )],
                                                    cx,
                                                );
                                            }
                                        })
                                        .log_err();
                                    })
                                    .into_any_element()
                            }),
                        ));
                    }
                    brief_format::List::Numbered => {}
                }
            }
            line_start += line.len() + 1;
        }
        // Links become chips, except the one being typed or edited.
        for link in crate::sticky_links::find(&text) {
            if caret.is_some_and(|at| link.range.start < at && at <= link.range.end) {
                continue;
            }
            if crate::sticky_links::needs_title(&link.url) {
                wanted.push(link.url.clone());
            }
            let crate::sticky_links::Link { range, url, name } = link;
            creases.push(marker_crease(
                &buffer,
                range,
                Arc::new(move |fold, _, _| {
                    crate::sticky_links::chip(fold, &url, name.as_deref(), ink)
                }),
            ));
        }
        editor.fold_creases(creases, false, window, cx);
        for (key, ranges, style) in [
            (
                editor::HighlightKey::BrainzStickyBold,
                bold,
                gpui::HighlightStyle {
                    font_weight: Some(gpui::FontWeight::BOLD),
                    ..Default::default()
                },
            ),
            (
                editor::HighlightKey::BrainzStickyBoxes,
                italic,
                gpui::HighlightStyle {
                    font_style: Some(gpui::FontStyle::Italic),
                    ..Default::default()
                },
            ),
            (
                editor::HighlightKey::BrainzStickyUnderline,
                underline,
                gpui::HighlightStyle {
                    underline: Some(gpui::UnderlineStyle {
                        thickness: px(1.4),
                        color: Some(ink),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ),
            (
                editor::HighlightKey::Editor,
                checked,
                gpui::HighlightStyle {
                    color: Some(muted),
                    strikethrough: Some(gpui::StrikethroughStyle {
                        thickness: px(1.),
                        color: Some(muted),
                    }),
                    ..Default::default()
                },
            ),
        ] {
            editor.clear_highlights(key, cx);
            editor.highlight_text(key, ranges, style, cx);
        }
    });
    for link in wanted {
        let weak = editor.downgrade();
        cx.spawn(async move |cx| {
            let fetched = cx
                .background_spawn(async move { crate::sticky_links::fetch_title(&link) })
                .await;
            if fetched.is_some() {
                weak.update(cx, |_, cx| cx.notify()).log_err();
            }
        })
        .detach();
    }
}

/// Roughly how many editor lines a table needs at `width`, so the block
/// that draws it is tall enough for wrapped cells.
fn table_lines(table: &brief_format::Table, width: f32) -> u32 {
    let shares = table_shares(table);
    let cell_lines = |row: &Vec<String>| {
        row.iter()
            .zip(&shares)
            .map(|(cell, share)| {
                let chars_per_line = ((width * share - 16.) / 7.2).max(4.);
                (cell.chars().count() as f32 / chars_per_line)
                    .ceil()
                    .max(1.)
            })
            .fold(1.0_f32, f32::max)
    };
    let pixels: f32 = std::iter::once(&table.header)
        .chain(&table.rows)
        .map(|row| cell_lines(row) * 18. + 12.)
        .sum();
    ((pixels + 8.) / 24.).ceil() as u32 + 1
}

/// Each column's share of the width, by how much it holds.
fn table_shares(table: &brief_format::Table) -> Vec<f32> {
    let widths: Vec<f32> = (0..table.header.len())
        .map(|column| {
            std::iter::once(&table.header)
                .chain(&table.rows)
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count())
                .max()
                .unwrap_or(1)
                .clamp(4, 36) as f32
        })
        .collect();
    let total: f32 = widths.iter().sum::<f32>().max(1.);
    widths.into_iter().map(|width| width / total).collect()
}

#[derive(Clone)]
struct CellEdit {
    row: usize,
    column: usize,
    field: Entity<Editor>,
    range: Range<usize>,
    original: String,
}

fn begin_cell(
    editor: &gpui::WeakEntity<Editor>,
    start: usize,
    row: usize,
    column: usize,
    window: &mut Window,
    cx: &mut App,
) -> Option<CellEdit> {
    let text = editor.upgrade()?.read(cx).text(cx);
    let range = brief_format::cell_range(text.get(start..)?, row, column)?;
    let range = start + range.start..start + range.end;
    let original = text.get(range.clone())?.to_owned();
    let field = cx.new(|cx| {
        let mut input = Editor::single_line(window, cx);
        input.set_text(original.replace("\\|", "|"), window, cx);
        input.change_selections(Default::default(), window, cx, |selections| {
            selections.select_ranges([
                MultiBufferOffset(0)..MultiBufferOffset(original.replace("\\|", "|").len())
            ])
        });
        input
    });
    window.focus(&field.focus_handle(cx), cx);
    Some(CellEdit {
        row,
        column,
        field,
        range,
        original,
    })
}

fn finish_cell(
    state: &Entity<Option<CellEdit>>,
    editor: &gpui::WeakEntity<Editor>,
    start: usize,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(edit) = state.update(cx, |active, _| active.take()) else {
        return;
    };
    let value = edit
        .field
        .read(cx)
        .text(cx)
        .replace(['\r', '\n'], " ")
        .replace('|', "\\|");
    if value != edit.original {
        editor
            .update(cx, |editor, cx| {
                if editor.text(cx).get(edit.range.clone()) != Some(edit.original.as_str()) {
                    return;
                }
                editor.transact(window, cx, |editor, window, cx| {
                    editor.edit(
                        [(
                            MultiBufferOffset(edit.range.start)..MultiBufferOffset(edit.range.end),
                            value,
                        )],
                        cx,
                    );
                    let caret = MultiBufferOffset(start);
                    editor.change_selections(Default::default(), window, cx, |selections| {
                        selections.select_ranges([caret..caret])
                    });
                });
            })
            .log_err();
    }
    window.refresh();
}

fn render_table(
    table: &brief_format::Table,
    chart: Option<(&brief_chart::Chart, gpui::EntityId)>,
    paper: bool,
    fit_content: bool,
    jump: Option<(gpui::WeakEntity<Editor>, usize)>,
    cx: &mut editor::display_map::BlockContext,
) -> AnyElement {
    let colors = cx.app.theme().colors();
    let (border, header_bg, text) = if paper {
        (
            gpui::rgb(0xdfe5ed).into(),
            gpui::rgb(0xf3f6fa).into(),
            gpui::rgb(0x1b2733).into(),
        )
    } else {
        (
            colors.border_variant,
            colors.element_background,
            colors.text,
        )
    };
    let shares = table_shares(table);
    let session = jump.map(|(editor, start)| {
        let state = cx.window.use_keyed_state(
            SharedString::from(format!("table-{}-{start}", editor.entity_id())),
            cx.app,
            |_, _| None::<CellEdit>,
        );
        let current = state.read(cx.app).clone();
        (state, current, editor, start)
    });
    let (columns, rows) = (table.header.len(), table.rows.len() + 1);
    let row = |cells: &Vec<String>, row: usize| {
        let header = row == 0;
        h_flex()
            .w_full()
            .items_start()
            .when(header, |row| row.bg(header_bg))
            .border_b_1()
            .border_color(border)
            .children(cells.iter().zip(&shares).zip(&table.align).enumerate().map(
                |(column, ((cell, share), align))| {
                    let base = div()
                        .min_h(px(30.))
                        .border_r_1()
                        .border_color(border)
                        .flex_basis(gpui::relative(*share))
                        .flex_grow(1.)
                        .min_w_0()
                        .px_2()
                        .py_1p5()
                        .text_size(px(13.))
                        .line_height(px(18.))
                        .text_color(text)
                        .when(header, |cell| cell.font_weight(gpui::FontWeight::SEMIBOLD))
                        .map(|cell| match align {
                            brief_format::Align::Left => cell,
                            brief_format::Align::Center => cell.text_center(),
                            brief_format::Align::Right => cell.text_right(),
                        });
                    let Some((state, active, editor, start)) = session.clone() else {
                        return base.child(cell.clone()).into_any_element();
                    };
                    let item = base
                        .id(("grid-cell", row * columns + column))
                        .cursor_text()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                    if let Some(edit) =
                        active.filter(|edit| edit.row == row && edit.column == column)
                    {
                        let (save, weak) = (state.clone(), editor.clone());
                        item.bg(header_bg)
                            .child(edit.field)
                            .on_mouse_down_out(move |_, window, cx| {
                                finish_cell(&save, &weak, start, window, cx)
                            })
                            .capture_key_down(move |event, window, cx| {
                                let key = event.keystroke.key.as_str();
                                if !matches!(key, "escape" | "enter" | "tab") {
                                    return;
                                }
                                cx.stop_propagation();
                                if key != "escape" {
                                    finish_cell(&state, &editor, start, window, cx);
                                }
                                let next = if key == "tab" {
                                    let index = row * columns + column;
                                    let index = if event.keystroke.modifiers.shift {
                                        index.checked_sub(1)
                                    } else {
                                        Some(index + 1)
                                    };
                                    index.filter(|index| *index < rows * columns).and_then(|i| {
                                        begin_cell(
                                            &editor,
                                            start,
                                            i / columns,
                                            i % columns,
                                            window,
                                            cx,
                                        )
                                    })
                                } else {
                                    None
                                };
                                if next.is_none()
                                    && let Some(parent) = editor.upgrade()
                                {
                                    window.focus(&parent.focus_handle(cx), cx);
                                }
                                state.update(cx, |active, _| *active = next);
                                window.refresh();
                            })
                            .into_any_element()
                    } else {
                        item.hover(|item| item.bg(text.opacity(0.07)))
                            .child(cell.clone())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                let next = begin_cell(&editor, start, row, column, window, cx);
                                state.update(cx, |active, _| *active = next);
                                window.refresh();
                            })
                            .into_any_element()
                    }
                },
            ))
    };
    let grid = v_flex()
        .debug_selector(|| "brief-table-grid".into())
        .w_full()
        .when(chart.is_none() && !fit_content, |grid| grid.max_h_full())
        .overflow_hidden()
        .rounded_lg()
        .border_1()
        .border_color(border)
        .child(row(&table.header, 0))
        .children(
            table
                .rows
                .iter()
                .enumerate()
                .map(|(index, cells)| row(cells, index + 1)),
        )
        .into_any_element();
    let content = if let Some((chart, editor)) = chart {
        chart.render(table, grid, editor, cx)
    } else {
        grid
    };
    div()
        .id(cx.block_id)
        .w(cx.max_width - cx.margins.gutter.full_width() - px(8.))
        .ml(cx.margins.gutter.full_width())
        // Let the editor measure wrapped rows and round up to a whole line.
        .map(|block| {
            if fit_content {
                block.py(px(2.))
            } else {
                block.h(cx.line_height * cx.height as f32).py_1()
            }
        })
        .child(content)
        .into_any_element()
}

const FLOW_BOX_HEIGHT: f32 = 40.;
const FLOW_GAP_X: f32 = 36.;
const FLOW_GAP_Y: f32 = 14.;
const FLOW_PADDING: f32 = 12.;

fn flow_rows(flow: &brief_format::Flow) -> usize {
    flow.nodes
        .iter()
        .map(|node| node.row + 1)
        .max()
        .unwrap_or(1)
}

fn flow_lines(flow: &brief_format::Flow) -> u32 {
    let rows = flow_rows(flow) as f32;
    let pixels = rows * FLOW_BOX_HEIGHT + (rows - 1.) * FLOW_GAP_Y + FLOW_PADDING * 2. + 8.;
    (pixels / 24.).ceil() as u32 + 1
}

/// Box width that fits every column across `width`, within readable limits.
fn flow_box_width(flow: &brief_format::Flow, width: f32) -> f32 {
    let columns = flow
        .nodes
        .iter()
        .map(|node| node.column + 1)
        .max()
        .unwrap_or(1) as f32;
    ((width - FLOW_PADDING * 2. - (columns - 1.) * FLOW_GAP_X) / columns).clamp(84., 160.)
}

/// Boxes and arrows for a ```flow block. Click to edit its text.
fn render_flow(
    flow: &brief_format::Flow,
    jump: Option<(gpui::WeakEntity<Editor>, usize)>,
    cx: &mut editor::display_map::BlockContext,
) -> AnyElement {
    let colors = cx.app.theme().colors();
    let (border, surface, text, arrow) = (
        colors.border,
        colors.element_background,
        colors.text,
        colors.text_muted,
    );
    let available = f32::from(cx.max_width - cx.margins.gutter.full_width()) - 8.;
    let box_width = flow_box_width(flow, available);
    let place = move |node: &brief_format::FlowNode| {
        (
            FLOW_PADDING + node.column as f32 * (box_width + FLOW_GAP_X),
            FLOW_PADDING + node.row as f32 * (FLOW_BOX_HEIGHT + FLOW_GAP_Y),
        )
    };
    let columns = flow
        .nodes
        .iter()
        .map(|node| node.column + 1)
        .max()
        .unwrap_or(1) as f32;
    let content_width = FLOW_PADDING * 2. + columns * box_width + (columns - 1.) * FLOW_GAP_X;
    let rows = flow_rows(flow) as f32;
    // Room below the last row for arrows that loop back.
    let content_height = FLOW_PADDING * 2. + rows * FLOW_BOX_HEIGHT + (rows - 1.) * FLOW_GAP_Y + 8.;
    let segments: Vec<((f32, f32), (f32, f32), bool)> = flow
        .edges
        .iter()
        .filter_map(|&(from, to)| {
            let (source, target) = (flow.nodes.get(from)?, flow.nodes.get(to)?);
            let ((sx, sy), (tx, ty)) = (place(source), place(target));
            Some(if target.column > source.column {
                (
                    (sx + box_width, sy + FLOW_BOX_HEIGHT / 2.),
                    (tx, ty + FLOW_BOX_HEIGHT / 2.),
                    true,
                )
            } else {
                (
                    (sx + box_width / 2., sy + FLOW_BOX_HEIGHT),
                    (tx + box_width / 2., ty + FLOW_BOX_HEIGHT),
                    false,
                )
            })
        })
        .collect();
    let arrows = gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let at = |(x, y): (f32, f32)| bounds.origin + point(px(x), px(y));
            for (start, end, forward) in &segments {
                let mut line = gpui::PathBuilder::stroke(px(1.5));
                line.move_to(at(*start));
                let tip = if *forward {
                    let middle = (start.0 + end.0) / 2.;
                    line.line_to(at((middle, start.1)));
                    line.line_to(at((middle, end.1)));
                    line.line_to(at(*end));
                    [(end.0 - 7., end.1 - 4.), (end.0 - 7., end.1 + 4.)]
                } else {
                    let low = start.1.max(end.1) + 7.;
                    line.line_to(at((start.0, low)));
                    line.line_to(at((end.0, low)));
                    line.line_to(at(*end));
                    [(end.0 - 4., end.1 + 7.), (end.0 + 4., end.1 + 7.)]
                };
                if let Ok(path) = line.build() {
                    window.paint_path(path, arrow);
                }
                let mut head = gpui::PathBuilder::fill();
                head.move_to(at(*end));
                head.line_to(at(tip[0]));
                head.line_to(at(tip[1]));
                head.close();
                if let Ok(path) = head.build() {
                    window.paint_path(path, arrow);
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .w(px(content_width))
    .h(px(content_height));
    let boxes = flow.nodes.iter().map(|node| {
        let (x, y) = place(node);
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(box_width))
            .h(px(FLOW_BOX_HEIGHT))
            .px_2()
            .flex()
            .items_center()
            .justify_center()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(surface)
            .shadow_sm()
            .text_size(px(12.5))
            .line_height(px(15.))
            .text_color(text)
            .text_center()
            .overflow_hidden()
            .child(node.label.clone())
    });
    div()
        .id(cx.block_id)
        .w(cx.max_width - cx.margins.gutter.full_width() - px(8.))
        .ml(cx.margins.gutter.full_width())
        .h(cx.line_height * cx.height as f32)
        .py_1()
        .child(
            div()
                .id("flow-scroll")
                .size_full()
                .overflow_x_scroll()
                .rounded_lg()
                .border_1()
                .border_color(colors.border_variant)
                .child(
                    div()
                        .relative()
                        .w(px(content_width))
                        .h(px(content_height))
                        .child(arrows)
                        .children(boxes),
                ),
        )
        .when_some(jump, |diagram, (editor, at)| {
            diagram.cursor_text().on_click(move |_, window, cx| {
                editor
                    .update(cx, |editor, cx| {
                        editor.change_selections(Default::default(), window, cx, |selections| {
                            selections.select_ranges([MultiBufferOffset(at)..MultiBufferOffset(at)])
                        });
                        window.focus(&editor.focus_handle(cx), cx);
                    })
                    .log_err();
            })
        })
        .into_any_element()
}

#[cfg(target_os = "macos")]
fn make_resizable(window: &Window) {
    use cocoa::base::{id, nil};
    use objc::{msg_send, sel, sel_impl};
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window) else {
        return;
    };
    let raw_window_handle::RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr() as id;
    // SAFETY: the view belongs to this live gpui window, on the main thread.
    unsafe {
        let ns_window: id = msg_send![view, window];
        if ns_window == nil {
            return;
        }
        const RESIZABLE: u64 = 1 << 3;
        let mask: u64 = msg_send![ns_window, styleMask];
        let () = msg_send![ns_window, setStyleMask: mask | RESIZABLE];
        let () = msg_send![ns_window, setMinSize: cocoa::foundation::NSSize::new(320., 240.)];
        // A resizable titled window brings back AppKit's close, minimize and
        // zoom buttons over the header. The note has its own close button.
        for button in 0..3_u64 {
            let control: id = msg_send![ns_window, standardWindowButton: button];
            if control != nil {
                let () = msg_send![control, setHidden: true];
            }
        }
    }
    set_pinned(window, false);
}

/// Pinned, the brief floats above every app and stays when you switch away.
/// Unpinned, it is an ordinary window that other windows can cover.
#[cfg(target_os = "macos")]
fn set_pinned(window: &Window, pinned: bool) {
    use cocoa::base::{id, nil};
    use objc::{msg_send, sel, sel_impl};
    let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(window) else {
        return;
    };
    let raw_window_handle::RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    let view = appkit.ns_view.as_ptr() as id;
    // SAFETY: the view belongs to this live gpui window, on the main thread.
    unsafe {
        let ns_window: id = msg_send![view, window];
        if ns_window == nil {
            return;
        }
        const NORMAL_LEVEL: i64 = 0;
        const FLOATING_LEVEL: i64 = 3;
        let () = msg_send![ns_window, setLevel: if pinned { FLOATING_LEVEL } else { NORMAL_LEVEL }];
        let () = msg_send![ns_window, setHidesOnDeactivate: false];
    }
}

impl ResultNote {
    fn decorate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.approval.is_some() {
            return;
        }
        decorate(&self.editor, self.brief.is_some(), window, cx);
        self.refresh_tables(true, window, cx);
    }

    fn refresh_tables(&mut self, source_too: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.approval.is_some() {
            return;
        }
        let paper = self.brief.is_some();
        let prep = self.brief.as_ref().is_some_and(AgentArtifact::is_prep);
        let width = self.brief.as_ref().map_or_else(
            || f32::from(window.bounds().size.width) - 40.,
            |brief| brief.page_width(window) - 14.,
        );
        for source in [false, true] {
            if source && !source_too {
                continue;
            }
            let (editor, ids) = if source {
                (self.source.clone(), std::mem::take(&mut self.source_tables))
            } else {
                (self.editor.clone(), std::mem::take(&mut self.editor_tables))
            };
            let weak = editor.downgrade();
            let inserted = editor.update(cx, |editor, cx| {
                editor.remove_blocks(ids.into_iter().collect(), None, cx);
                let text = editor.text(cx);
                let snapshot = editor.display_snapshot(cx);
                let caret = (!source).then(|| {
                    editor
                        .selections
                        .newest::<MultiBufferOffset>(&snapshot)
                        .head()
                        .0
                });
                let buffer = editor.buffer().read(cx).snapshot(cx);
                let mut blocks: Vec<_> = brief_format::tables(&text)
                    .into_iter()
                    .map(|table| {
                        let last_line = text[..table.lines.end]
                            .rfind('\n')
                            .map_or(0, |index| index + 1);
                        let chart = paper.then(|| brief_chart::Chart::parse(&table)).flatten();
                        let id = weak.entity_id();
                        let height = chart
                            .as_ref()
                            .map_or_else(|| table_lines(&table, width), brief_chart::Chart::lines);
                        let jump = (!source).then(|| (weak.clone(), table.lines.start));
                        editor::display_map::BlockProperties {
                            placement: editor::display_map::BlockPlacement::Replace(
                                buffer.anchor_after(MultiBufferOffset(table.lines.start))
                                    ..=buffer.anchor_after(MultiBufferOffset(last_line)),
                            ),
                            height: Some(height),
                            style: editor::display_map::BlockStyle::Flex,
                            render: Arc::new(move |cx| {
                                render_table(
                                    &table,
                                    chart.as_ref().map(|chart| (chart, id)),
                                    paper,
                                    prep && chart.is_none(),
                                    jump.clone(),
                                    cx,
                                )
                            }),
                            priority: 0,
                        }
                    })
                    .collect();
                blocks.extend(
                    brief_format::flows(&text)
                        .into_iter()
                        .filter(|flow| {
                            (source || !brief_canvas::editable_flow(flow, &text))
                                && !caret.is_some_and(|at| {
                                    flow.lines.start <= at && at <= flow.lines.end
                                })
                        })
                        .map(|flow| {
                            let last_line = text[..flow.lines.end]
                                .rfind('\n')
                                .map_or(0, |index| index + 1);
                            // Clicking puts the caret on the first line inside the fence.
                            let inside = text[flow.lines.clone()]
                                .find('\n')
                                .map_or(flow.lines.start, |index| flow.lines.start + index + 1);
                            let jump = (!source).then(|| (weak.clone(), inside));
                            editor::display_map::BlockProperties {
                                placement: editor::display_map::BlockPlacement::Replace(
                                    buffer.anchor_after(MultiBufferOffset(flow.lines.start))
                                        ..=buffer.anchor_after(MultiBufferOffset(last_line)),
                                ),
                                height: Some(flow_lines(&flow)),
                                style: editor::display_map::BlockStyle::Flex,
                                render: Arc::new(move |cx| render_flow(&flow, jump.clone(), cx)),
                                priority: 0,
                            }
                        }),
                );
                if !source {
                    blocks.extend(brief_canvas::blocks(&text, &weak, |offset| {
                        buffer.anchor_after(MultiBufferOffset(offset))
                    }));
                }
                if paper {
                    blocks.extend(self.screenshots.blocks(
                        &text,
                        width,
                        (!source).then_some(weak),
                        |offset| buffer.anchor_after(MultiBufferOffset(offset)),
                    ));
                }
                editor.insert_blocks(blocks, None, cx)
            });
            if source {
                self.source_tables = inserted;
            } else {
                self.editor_tables = inserted;
            }
        }
    }

    /// Puts `block` on its own lines at the caret, then leaves the caret
    /// after it so the table or diagram draws straight away.
    fn insert_block(&mut self, block: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewing_original {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let at = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .head()
                .0
                .min(text.len());
            let line_end = text[at..].find('\n').map_or(text.len(), |index| at + index);
            let before = if line_end == 0 || text[..line_end].ends_with("\n\n") {
                ""
            } else if text[..line_end].ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let inserted = format!("{before}{block}\n");
            let caret = line_end + inserted.len();
            editor.transact(window, cx, |editor, window, cx| {
                editor.edit(
                    [(
                        MultiBufferOffset(line_end)..MultiBufferOffset(line_end),
                        inserted,
                    )],
                    cx,
                );
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(caret)..MultiBufferOffset(caret)])
                });
            });
        });
        window.focus(&self.editor.focus_handle(cx), cx);
        self.refresh_tables(false, window, cx);
    }

    // GPUI dispatches bound editor actions before the raw key handler.
    fn capture_mark(
        &mut self,
        mark: brief_format::Mark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editor.focus_handle(cx).is_focused(window)
            && !self.viewing_original
            && self.insert.is_none()
            && self.approval.is_none()
            && !self.editor.read(cx).read_only(cx)
            && self
                .brief
                .as_ref()
                .is_none_or(|brief| brief.revision.is_none())
        {
            cx.stop_propagation();
            self.toggle_mark(mark, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// ⌘B, ⌘I or ⌘U on the selection.
    fn toggle_mark(
        &mut self,
        mark: brief_format::Mark,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            let (edits, selection) =
                brief_format::toggle_mark(&text, selection.start.0..selection.end.0, mark);
            editor.transact(window, cx, |editor, window, cx| {
                if !edits.is_empty() {
                    editor.edit(
                        edits.into_iter().rev().map(|(range, replacement)| {
                            (
                                MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                                replacement,
                            )
                        }),
                        cx,
                    );
                }
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([
                        MultiBufferOffset(selection.start)..MultiBufferOffset(selection.end)
                    ])
                });
            });
        });
        self.decorate(window, cx);
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn toggle_list(&mut self, kind: brief_format::List, cx: &mut Context<Self>) {
        self.edit_list(cx, |text, selection| {
            Some(brief_format::toggle_list(text, selection, kind))
        });
    }

    fn edit_list(
        &mut self,
        cx: &mut Context<Self>,
        transform: impl FnOnce(&str, Range<usize>) -> Option<Vec<(Range<usize>, String)>>,
    ) -> bool {
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            let Some(edits) = transform(&text, selection.start.0..selection.end.0) else {
                return false;
            };
            if edits.is_empty() {
                return true;
            }
            editor.edit(
                edits.into_iter().rev().map(|(range, replacement)| {
                    (
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        replacement,
                    )
                }),
                cx,
            );
            true
        })
    }
}

impl ResultNote {
    fn suggestion_view(&self, suggestion: &dot_work::Suggestion, cx: &Context<Self>) -> AnyElement {
        let paper = self.brief.is_some();
        let colors = cx.theme().colors();
        let ink = if paper {
            Color::Custom(gpui::rgb(0x243752).into())
        } else {
            Color::Default
        };
        let change = suggestion.clone();
        let dismiss = change.clone();
        v_flex()
            .flex_none()
            .mx_2()
            .mb_2()
            .p_3()
            .gap_1()
            .rounded_xl()
            .bg(if paper {
                gpui::rgb(0xeff4fd).into()
            } else {
                colors.element_background
            })
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Label::new(format!("{} suggestion", suggestion.reviewer))
                            .weight(gpui::FontWeight::SEMIBOLD)
                            .color(ink),
                    )
                    .child(div().flex_1())
                    .child(Button::new("keep-draft", "Keep draft").color(ink).on_click(
                        cx.listener(move |this, _, _, cx| {
                            let section = this
                                .brief
                                .as_ref()
                                .and_then(AgentArtifact::current)
                                .map(|part| part.key.as_str());
                            if codex_work::dismiss_suggestion(
                                &this.root, this.id, section, &dismiss,
                            )
                            .log_err()
                            .is_some()
                            {
                                if let Some(brief) = &mut this.brief {
                                    brief.clear_suggestion();
                                } else {
                                    this.suggestion = None;
                                }
                                cx.notify();
                            }
                        }),
                    ))
                    .child(
                        Button::new("apply-review", "Apply")
                            .color(ink)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let text = this.editor.read(cx).text(cx);
                                if text != this.original
                                    || !codex_work::specialists::target(&text, &change.quote)
                                {
                                    return;
                                }
                                if let Some(start) = text.find(&change.quote) {
                                    this.editor.update(cx, |ed, cx| {
                                        ed.edit(
                                            [(
                                                MultiBufferOffset(start)
                                                    ..MultiBufferOffset(start + change.quote.len()),
                                                change.replacement.clone(),
                                            )],
                                            cx,
                                        );
                                    });
                                    this.focus(window, cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .id("review-change")
                    .max_h(px(118.))
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(Label::new(suggestion.reason.clone()).color(ink))
                            .child(
                                Label::new(format!("“{}”", suggestion.quote))
                                    .size(LabelSize::Small)
                                    .color(ink),
                            )
                            .child(
                                Label::new(format!("→ {}", suggestion.replacement))
                                    .size(LabelSize::Small)
                                    .color(ink),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl crate::marked_text::MarkedEditor for ResultNote {
    fn editable(&self) -> Option<&Entity<Editor>> {
        (!self.viewing_original
            && self.approval.is_none()
            && self.insert.is_none()
            && self
                .brief
                .as_ref()
                .is_none_or(|brief| brief.revision.is_none()))
        .then_some(&self.editor)
    }

    fn transform(
        text: &str,
        selection: Range<usize>,
        key: crate::marked_text::MarkEdit,
    ) -> Option<(String, usize)> {
        brief_format::edit_styled_text(text, selection, key)
    }
}

impl Render for ResultNote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(brief) = &mut self.brief {
            brief.adapt(window, cx);
        }
        let rating = (self.local && self.brief.is_none())
            .then(|| feedback(&self.root, &self.rating_key, window, cx).into_any_element());
        let meeting_body = self
            .brief
            .as_ref()
            .map(|brief| self.meeting_body(brief, window, cx));
        let format_bar =
            (!self.viewing_original && self.brief.is_none()).then(|| self.format_bar(cx));
        let colors = cx.theme().colors();
        let status = if self.error {
            "Save failed · Copy your edits".to_owned()
        } else if self.viewing_original {
            "Original · Read only".to_owned()
        } else if !self.local {
            "Copy to keep edits".to_owned()
        } else if self.dirty {
            "Saving…".to_owned()
        } else {
            "Saved with task".to_owned()
        };
        crate::marked_text::capture(v_flex(), cx)
            .id("result-note")
            .group("result-note")
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(if self.brief.is_some() {
                gpui::white()
            } else {
                colors.editor_background
            })
            .border_1()
            .border_color(if self.brief.is_some() {
                gpui::rgb(0xe6e8ec).into()
            } else {
                colors.border
            })
            .capture_any_mouse_down(activate_on_press)
            .capture_action(cx.listener(
                |this, _: &editor::actions::ShowSignatureHelp, window, cx| {
                    this.capture_mark(brief_format::Mark::Italic, window, cx);
                },
            ))
            .capture_action(
                cx.listener(|this, _: &editor::actions::UndoSelection, window, cx| {
                    this.capture_mark(brief_format::Mark::Underline, window, cx);
                }),
            )
            .capture_action(cx.listener(|this, _: &editor::actions::Tab, window, cx| {
                if this.editor.focus_handle(cx).is_focused(window)
                    && !this.viewing_original
                    && this.insert.is_none()
                    && this.approval.is_none()
                    && !this.editor.read(cx).read_only(cx)
                    && this.brief.as_ref().is_none_or(|b| b.revision.is_none())
                    && this.edit_list(cx, |text, selection| {
                        brief_format::indent_list(text, selection, false)
                    })
                {
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }))
            .capture_action(
                cx.listener(|this, _: &editor::actions::Backtab, window, cx| {
                    if this.editor.focus_handle(cx).is_focused(window)
                        && !this.viewing_original
                        && this.insert.is_none()
                        && this.approval.is_none()
                        && !this.editor.read(cx).read_only(cx)
                        && this.brief.as_ref().is_none_or(|b| b.revision.is_none())
                        && this.edit_list(cx, |text, selection| {
                            brief_format::indent_list(text, selection, true)
                        })
                    {
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if this.picker_key(&key.key, window, cx) {
                    return;
                }
                if this
                    .brief
                    .as_ref()
                    .and_then(|brief| brief.title_editor.as_ref())
                    .is_some_and(|(editor, _)| editor.focus_handle(cx).is_focused(window))
                {
                    if matches!(key.key.as_str(), "escape" | "enter") {
                        cx.stop_propagation();
                        this.finish_title(key.key == "enter", cx);
                    }
                    return;
                }
                if this.insert.is_some() {
                    if key.key == "escape" || key.key == "enter" {
                        cx.stop_propagation();
                        if key.key == "escape" {
                            this.cancel_insert(window, cx);
                        } else {
                            this.apply_insert(window, cx);
                        }
                    }
                    return;
                }
                if key.key == "escape" || (key.modifiers.platform && key.key == "w") {
                    cx.stop_propagation();
                    this.close(window, cx);
                    return;
                }
                if this
                    .brief
                    .as_ref()
                    .is_some_and(|brief| brief.input.focus_handle(cx).is_focused(window))
                {
                    if key.key == "enter" && !key.modifiers.shift {
                        cx.stop_propagation();
                        this.ask_brief(false, window, cx);
                    }
                    return;
                }
                if this.brief.as_ref().is_some_and(|b| {
                    b.revision.is_some()
                        || b.teacher
                            .as_ref()
                            .is_some_and(|editor| editor.read(cx).focused(window, cx))
                }) {
                    return;
                }
                let modifiers = key.modifiers;
                if key.key == "tab"
                    && !modifiers.platform
                    && !modifiers.alt
                    && !modifiers.control
                    && !this.viewing_original
                    && this.approval.is_none()
                    && this.editor.focus_handle(cx).is_focused(window)
                    && this.edit_list(cx, |text, selection| {
                        brief_format::indent_list(text, selection, modifiers.shift)
                    })
                {
                    cx.stop_propagation();
                    return;
                }
                if this.approval.is_some()
                    || this.viewing_original
                    || !modifiers.platform
                    || modifiers.alt
                    || modifiers.control
                {
                    return;
                }
                let mark = match key.key.as_str() {
                    "b" if !modifiers.shift => Some(brief_format::Mark::Bold),
                    "i" if !modifiers.shift => Some(brief_format::Mark::Italic),
                    "u" if !modifiers.shift => Some(brief_format::Mark::Underline),
                    _ => None,
                };
                let list = match key.key.as_str() {
                    "8" | "*" if modifiers.shift => Some(brief_format::List::Bullet),
                    "l" if modifiers.shift => Some(brief_format::List::Task),
                    "7" | "&" if modifiers.shift => Some(brief_format::List::Numbered),
                    _ => None,
                };
                if key.key == "k" && !modifiers.shift {
                    cx.stop_propagation();
                    this.insert_link(window, cx);
                    return;
                }
                let block = match key.key.as_str() {
                    "t" if modifiers.shift => {
                        cx.stop_propagation();
                        this.open_table(cx);
                        return;
                    }
                    "d" if modifiers.shift => Some(brief_canvas::EMPTY),
                    _ => None,
                };
                if let Some(block) = block {
                    cx.stop_propagation();
                    this.insert_block(block, window, cx);
                } else if let Some(mark) = mark {
                    cx.stop_propagation();
                    this.toggle_mark(mark, window, cx);
                } else if let Some(list) = list {
                    cx.stop_propagation();
                    this.toggle_list(list, cx);
                }
            }))
            .when(self.brief.is_none(), |note| {
                note.child(
                    h_flex()
                        .flex_none()
                        .px_3()
                        .py_2()
                        .gap_2()
                        .border_b_1()
                        .border_color(colors.border_variant)
                        .bg(colors.elevated_surface_background)
                        .child(
                            h_flex()
                                .id("result-grip")
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .on_mouse_down(MouseButton::Left, |_, window, _| {
                                    window.start_window_move()
                                })
                                .child(self.face.portrait(None).render(38.))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .child(
                                            Label::new(self.project.clone())
                                                .size(LabelSize::Small)
                                                .color(Color::Muted),
                                        )
                                        .child(Label::new(self.title.clone()).truncate()),
                                ),
                        )
                        .children(rating)
                        .when_some(codex_work::log_path(&self.root, self.id), |row, path| {
                            row.child(
                                IconButton::new("open-result-file", IconName::FileMarkdown)
                                    .aria_label("Open local agent log")
                                    .tooltip(ui::Tooltip::text("Open local agent log"))
                                    .tab_index(0_isize)
                                    .visible_on_hover("result-note")
                                    .on_click(move |_, _, cx| cx.open_with_system(&path)),
                            )
                        })
                        .child(
                            IconButton::new(
                                "copy-result",
                                if self.copied {
                                    IconName::Check
                                } else {
                                    IconName::Copy
                                },
                            )
                            .aria_label("Copy as Markdown")
                            .tab_index(0_isize)
                            .when(!self.copied, |button| {
                                button.visible_on_hover("result-note")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    this.editor.read(cx).text(cx),
                                ));
                                this.copied = true;
                                cx.notify();
                            })),
                        )
                        .child(
                            IconButton::new(
                                "pin-result",
                                if self.pinned {
                                    IconName::Unpin
                                } else {
                                    IconName::Pin
                                },
                            )
                            .aria_label(if self.pinned {
                                "Unpin brief"
                            } else {
                                "Pin brief above other windows"
                            })
                            .toggle_state(self.pinned)
                            .tab_index(0_isize)
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.pinned = !this.pinned;
                                    #[cfg(target_os = "macos")]
                                    set_pinned(window, this.pinned);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            IconButton::new("close-result", IconName::Close)
                                .aria_label("Close result note")
                                .tab_index(0_isize)
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.close(window, cx)),
                                ),
                        ),
                )
            })
            .map(|note| match meeting_body {
                Some(body) => note.child(body),
                None => note
                    .when_some(
                        self.suggestion
                            .as_ref()
                            .filter(|_| self.original == self.last_text),
                        |note, s| note.child(self.suggestion_view(s, cx)),
                    )
                    .child(div().flex_1().min_h_0().p_4().child(self.visible().clone()))
                    .children(format_bar),
            })
            // Only a failed save needs a footer: the edits can't be kept.
            .when(self.error, |note| {
                note.child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .px_3()
                        .py_2()
                        .border_t_1()
                        .border_color(colors.border_variant)
                        .child(
                            div().flex_1().min_w_0().child(
                                Label::new(status)
                                    .size(LabelSize::Small)
                                    .color(Color::Error),
                            ),
                        )
                        .child(
                            Button::new("discard-result-edits", "Discard")
                                .tab_index(0_isize)
                                .on_click(|_, window, _| window.remove_window()),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn typing_into_a_result_keeps_the_original_intact(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Review brief","status":"ready","result":"Original brief",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(480.), px(540.)));
        note.update_in(cx, |note, window, cx| note.focus(window, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("m y space");
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "my Original brief");
            assert_eq!(note.source.read(cx).text(cx), "Original brief");
            assert!(!note.dirty);
        });
    }

    #[gpui::test]
    fn live_highlights_open_alongside_the_unmodified_brief(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work: dot_work::Work=serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Weekly","status":"ready","result":"Agenda",
            "meeting":{"key":"one","calendar":"Work","start":Local::now(),"duration_seconds":123,"title":"Weekly"},
            "sections":[{"key":"live:prep:a","title":"Weekly","body":"Agenda","done":false},
            {"key":"live:research:b","title":"When?","body":"On Thursday.","done":false}],
            "milestone":"Finished","updated_at":chrono::Utc::now()
        })).expect("meeting");
        let meeting = work.meeting.clone().expect("linked meeting");
        let (note, cx) = cx.add_window_view(|window, cx| {
            let mut note = ResultNote::new(
                PathBuf::new(),
                work,
                "Weekly".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            );
            note.decorate(window, cx);
            note
        });
        cx.simulate_resize(gpui::size(px(1080.), px(700.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("document-formatting").is_some());
        let document = cx.debug_bounds("brief-document-editor").expect("document");
        assert!(cx.debug_bounds("brief-contents").is_none());
        let edge = cx.debug_bounds("contents-edge").expect("left edge");
        assert!(edge.right() <= document.left());
        cx.simulate_mouse_move(edge.center(), None, Default::default());
        cx.run_until_parked();
        let tab = cx.debug_bounds("brief-live-tab").expect("Live in contents");
        cx.simulate_mouse_move(tab.center(), None, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("brief-contents").is_some());
        assert_eq!(cx.debug_bounds("brief-document-editor"), Some(document));
        cx.simulate_click(tab.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("live-highlights").is_some());
        assert!(cx.debug_bounds("live-transcript").is_none());
        let requests = cx.update(|_, cx| {
            let requests = native_capture::simulate_captions(Path::new(""), meeting, cx);
            cx.refresh_windows();
            requests
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("live-transcript").is_some());
        assert!(cx.debug_bounds("interim-caption").is_some());
        assert!(cx.debug_bounds("live-scorecard").is_some());
        assert!(cx.debug_bounds("scorecard-quote").is_some());
        assert!(cx.debug_bounds("evidence-summary").is_some());
        assert!(cx.debug_bounds("ask-next").is_some());
        assert!(cx.debug_bounds("probe-question-0").is_some());
        let next = cx.debug_bounds("next-probe").expect("next question");
        cx.simulate_mouse_move(next.center(), None, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("brief-contents").is_none());
        cx.simulate_click(next.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("probe-question-1").is_some());
        let document = cx
            .debug_bounds("brief-document-editor")
            .expect("document with live panel");
        cx.simulate_mouse_move(edge.center(), None, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("brief-document-editor"), Some(document));
        for selector in ["brief-speaker", "assign-speaker", "quote-speaker"] {
            let label = cx.debug_bounds(selector).expect("clickable speaker");
            cx.simulate_click(label.center(), Default::default());
            cx.run_until_parked();
            let request = requests.try_recv().expect("speaker picker request");
            let frame: serde_json::Value = serde_json::from_str(&request).expect("valid request");
            assert_eq!(frame["assignSpeaker"], "00:04");
        }
        assert!(cx.debug_bounds("live-highlights").is_some());
        assert!(cx.debug_bounds("document-formatting").is_some());
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Agenda")
        });
    }

    #[gpui::test]
    fn chart_and_chat_are_interactive_without_changing_the_document(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let report = "Month | Rate\n---|---\n2026-01 | 15%\n2026-02 | 19%\n2026-03 | 20%";
        let question = "Please revise the summary to add a sentence about what changed during the first quarter and what we should do next.";
        let source = "team/wiki/strategy/attachments/a-long-user-guide-file-2026-12-18.md";
        let reply = format!(
            "I found **the overview** and the guide.\n\n## Details\n\n{}\n\n| Time | Question |\n| --- | --- |\n| 0–3 | How do you use AI? |\n\n**Sources**\n- `{source}`\n- `team/docs/overview.md`",
            "- **Review** the guide before starting.\n".repeat(14)
        );
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Growth","status":"ready","result":report,
            "sections":[{"key":"live:task:one","title":"Growth","body":report,"done":false},{"key":"live:question:two","title":question,"body":reply,"author":"Strategy + Coding","done":false}],
            "milestone":"Finished","updated_at":chrono::Utc::now()
        })).expect("fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            let mut note = ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            );
            note.decorate(window, cx);
            note
        });
        cx.simulate_resize(gpui::size(px(960.), px(720.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("specialist-Strategy").is_some());
        let bounds = cx.debug_bounds("chat-question").expect("visible question");
        let panel = cx
            .debug_bounds("result-conversation")
            .expect("conversation");
        assert!(
            bounds.left() >= panel.left()
                && bounds.right() <= panel.right()
                && bounds.size.height > px(54.),
            "question {bounds:?} panel {panel:?}"
        );
        let body = cx
            .debug_bounds("paper-chat-markdown")
            .expect("rendered reply");
        for (button, expected) in [
            ("copy-chat-question", question),
            ("copy-chat-reply", reply.as_str()),
        ] {
            let bounds = cx.debug_bounds(button).expect("copy button");
            cx.simulate_click(bounds.center(), Default::default());
            cx.run_until_parked();
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some(expected)
            );
        }
        let save_button = cx.debug_bounds("save-chat-reply").expect("save control");
        cx.simulate_click(save_button.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("save-brain-panel").is_some());
        let cancel = cx.debug_bounds("cancel-brain-save").expect("cancel save");
        cx.simulate_click(cancel.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("save-brain-panel").is_none());
        let first = cx.debug_bounds("paper-source-0").expect("first source");
        let second = cx.debug_bounds("paper-source-1").expect("second source");
        assert!(body.size.height > px(0.) && body.bottom() <= first.top());
        assert!(first.left() >= panel.left() && first.right() <= panel.right());
        assert_eq!(first.size.height, px(26.));
        assert!(first.bottom() <= second.top());
        cx.simulate_click(first.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(source)
        );
        cx.simulate_click(bounds.center(), Default::default());
        cx.dispatch_action(editor::actions::SelectAll);
        cx.dispatch_action(editor::actions::Copy);
        cx.run_until_parked();
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some(question)
        );
        for data in [true, false] {
            let toggle = cx.debug_bounds("chart-toggle").expect("chart control");
            cx.simulate_click(toggle.center(), Default::default());
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("chart-grid").is_some(), data);
        }
        let toggle = cx.debug_bounds("toggle-reply").expect("show more");
        cx.simulate_click(
            gpui::point(toggle.left() + px(22.), toggle.center().y),
            Default::default(),
        );
        cx.run_until_parked();
        let expanded = cx.debug_bounds("paper-chat-markdown").expect("full reply");
        assert!(expanded.size.height > body.size.height);
        let start = gpui::point(expanded.left() + px(15.), expanded.top() + px(10.));
        let bottom = gpui::point(start.x + px(48.), panel.bottom() - px(5.));
        let top = gpui::point(start.x, panel.top() + px(5.));
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(bottom, MouseButton::Left, Default::default());
        cx.run_until_parked();
        for _ in 0..4 {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let moved = cx
            .debug_bounds("paper-chat-markdown")
            .expect("scrolled reply");
        assert!(
            moved.top() < expanded.top(),
            "expected scroll down {moved:?} {expanded:?}"
        );
        cx.dispatch_action(markdown::CopyAsMarkdown);
        cx.run_until_parked();
        assert!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .is_some_and(|text| text.contains("overview") && text.contains("Review"))
        );
        cx.simulate_mouse_move(top, MouseButton::Left, Default::default());
        cx.run_until_parked();
        for _ in 0..4 {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        let returned = cx
            .debug_bounds("paper-chat-markdown")
            .expect("scrolled back");
        assert!(returned.top() > moved.top());
        cx.simulate_mouse_up(top, MouseButton::Left, Default::default());
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), report)
        });
    }

    #[gpui::test]
    fn blocked_task_accepts_guidance_and_slack_tasks_open_review(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let mut work: Work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Draft a Slack message to Alex","status":"ready","result":"Hi",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        })).expect("fixture");
        let mut blocked = work.clone();
        blocked.status = Status::NeedsYou;
        blocked.result = None;
        blocked.decision = Some("Paste the relevant messages".into());
        let (note, view) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                blocked,
                "".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        view.simulate_resize(gpui::size(px(1000.), px(680.)));
        view.run_until_parked();
        let input = view.debug_bounds("active-input").expect("active composer");
        view.simulate_click(input.center(), Default::default());
        view.simulate_keystrokes("u s e space t h i s");
        note.read_with(view, |note, cx| {
            assert_eq!(
                note.brief
                    .as_ref()
                    .expect("active artifact")
                    .input
                    .read(cx)
                    .text(cx),
                "use this"
            );
        });
        let position = view
            .debug_bounds("active-input")
            .expect("input after typing")
            .center();
        let link = "https://workspace.slack.com/archives/C12345678/p1734331234567890";
        view.simulate_event(gpui::FileDropEvent::EnteredText {
            position,
            text: link.into(),
        });
        note.read_with(view, |_, cx| assert!(cx.has_active_drag(), "missing drag"));
        view.simulate_event(gpui::FileDropEvent::Pending { position });
        view.simulate_event(gpui::FileDropEvent::Submit { position });
        note.read_with(view, |note, cx| {
            assert_eq!(
                note.brief
                    .as_ref()
                    .expect("artifact")
                    .input
                    .read(cx)
                    .text(cx),
                format!("use this\n{link}")
            );
        });
        work.id = Uuid::new_v4();
        let (_, view) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        view.simulate_resize(gpui::size(px(1000.), px(680.)));
        view.run_until_parked();
        assert!(view.debug_bounds("slack-review").is_some());
        let title = view.debug_bounds("task-title").expect("editable title");
        view.simulate_click(title.center(), Default::default());
        view.run_until_parked();
        assert!(view.debug_bounds("task-title-editor").is_some());
        view.simulate_keystrokes("x escape");
        view.run_until_parked();
        assert!(view.debug_bounds("task-title").is_some());
    }

    #[gpui::test]
    fn proposed_edits_need_consent_and_preserve_sources(cx: &mut gpui::TestAppContext) {
        use codex_work::meeting::{self, tests};
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("temporary task store");
        let root = directory.path();
        let original = "Try a pilot\n\nSources — plan.md";
        let id = Uuid::new_v4();
        let work: Work = serde_json::from_value(serde_json::json!({
            "id":id,"title":"Activation","status":"ready","result":original,
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("fixture");
        tests::install_artifact(root, work.clone()).expect("task store");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                root.to_owned(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(1000.), px(680.)));
        let key = format!("live:task:{id}");
        note.update_in(cx, |note, window, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Try a pilot");
            note.preview_revision(
                key.clone(),
                original.into(),
                "Try a smaller pilot".into(),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(850));
        cx.run_until_parked();
        assert!(
            codex_work::ready_result(root, id)
                .expect("original")
                .edited_result
                .is_none()
        );
        note.update_in(cx, |note, window, cx| {
            let preview = &note
                .brief
                .as_ref()
                .expect("artifact")
                .revision
                .as_ref()
                .expect("pending")
                .editor;
            let snapshot = preview.update(cx, |editor, cx| editor.display_snapshot(cx));
            use editor::display_map::DisplayRow;
            assert!(
                snapshot
                    .chunks(
                        DisplayRow(0)..DisplayRow(1),
                        language::LanguageAwareStyling {
                            tree_sitter: true,
                            diagnostics: true
                        },
                        Default::default()
                    )
                    .any(|chunk| chunk.highlight_style.is_some_and(
                        |style| style.background_color == Some(gpui::rgb(0xffed91).into())
                    ))
            );
            note.finish_revision(true, window, cx);
            assert_eq!(note.editor.read(cx).text(cx), "Try a smaller pilot");
        });
        let saved = codex_work::ready_result(root, id).expect("accepted");
        let part = saved.sections.first().expect("saved section");
        assert_eq!(part.body, "Try a smaller pilot\n\n## Sources\n- plan.md");
        assert_eq!(part.history.first().expect("undo").body, original);
        note.update_in(cx, |note, window, cx| {
            note.preview_revision(
                key.clone(),
                part.body.clone(),
                "New suggestion".into(),
                window,
                cx,
            )
        });
        meeting::edit(
            root,
            id,
            &key,
            meeting::Change::Type("Newer manual edit".into()),
        )
        .expect("concurrent edit");
        note.update_in(cx, |note, window, cx| {
            note.finish_revision(true, window, cx)
        });
        assert_eq!(
            codex_work::ready_result(root, id)
                .expect("concurrent")
                .edited_result
                .as_deref(),
            Some("Newer manual edit")
        );
        tests::uninstall_artifact(root).expect("remove task fixture");
    }

    #[gpui::test]
    fn three_chat_wireframes_scroll_and_insert_only_the_selected_preview(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        use crate::codex_work::meeting::tests;
        let directory = tempfile::tempdir().expect("temp fixture");
        let root = directory.path();
        let reply = "- **Task-based home** — Help new users discover what they can do.\n- **Decision inbox** — Unblock agents across multiple tasks.\n- **Contextual assistant** — Investigate issues alongside the ticket.";
        let request = "can you maake me 3 ideas in wireframes ?";
        let images = codex_work::wireframe::recover(request, reply);
        assert_eq!(images.len(), 3);
        let work: crate::dot_work::Work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"UX ideas","status":"ready","result":"Original",
            "milestone":"Finished","updated_at":chrono::Utc::now(),
            "sections":[{"key":"live:task:one","title":"UX ideas","body":"Original","done":false},
                {"key":"live:question:two","title":request,"body":reply,"author":"Brainz","done":false,
                 "images":images}]
        })).expect("fixture");
        let id = work.id;
        tests::install_artifact(root, work.clone()).expect("task store");
        let (_note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                root.to_owned(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(1000.), px(680.)));
        cx.run_until_parked();
        let panel = cx.debug_bounds("result-conversation").expect("chat panel");
        let image = cx.debug_bounds("concept-image").expect("image in reply");
        assert!(image.left() >= panel.left() && image.right() <= panel.right());
        assert!(cx.debug_bounds("remove-concept").is_none());
        for _ in 0..2 {
            let next = cx.debug_bounds("next-concept").expect("next");
            assert!(panel.contains(&next.center()));
            cx.simulate_click(next.center(), Default::default());
            cx.run_until_parked();
        }
        let saved = codex_work::ready_result(root, id).expect("task");
        assert!(saved.sections[0].images.is_empty());
        let insert = cx.debug_bounds("insert-concept").expect("insert");
        cx.simulate_click(insert.center(), Default::default());
        cx.run_until_parked();
        let saved = codex_work::ready_result(root, id).expect("task");
        assert_eq!(saved.sections[0].body, "Original");
        assert_eq!(
            saved.sections[0].images,
            vec![saved.sections[1].images[2].clone()]
        );
        tests::uninstall_artifact(root).expect("remove fixture");
    }

    #[gpui::test]
    fn opportunity_steps_are_local_and_leave_the_brief_intact(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        use crate::codex_work::meeting::tests;
        let directory = tempfile::tempdir().expect("temp fixture");
        let root = directory.path();
        let work: crate::dot_work::Work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Increase texting adoption","status":"ready","worker":"Research","result":"Test an inline prompt",
            "milestone":"Finished","updated_at":chrono::Utc::now(),
            "wireframes":[{"layout":"sidebar","title":"Review text","caption":"Sidebar","detail":"","primary":"Review","secondary":"","labels":[],"callout":""},{"layout":"inline","title":"Ready to send","caption":"Inline prompt","detail":"Repair order","primary":"Preview","secondary":"","labels":[],"callout":""},{"layout":"workspace","title":"Text a customer","caption":"Home","detail":"Start typing","primary":"","secondary":"","labels":[],"callout":""}],
            "prototype":[{"title":"Send an update","body":"Example repair order","choices":[{"label":"Preview text","target":1}]},
                         {"title":"Preview","body":"Nothing sent","choices":[]}]
        })).expect("fixture");
        let id = work.id;
        tests::install_artifact(root, work.clone()).expect("task store");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                root.to_owned(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(1000.), px(680.)));
        cx.run_until_parked();
        let preview = cx.debug_bounds("concept-image").expect("chat wireframe");
        assert!(preview.origin.x > px(600.));
        assert!(cx.debug_bounds("insert-concept").is_some());
        assert!(cx.debug_bounds("remove-concept").is_none());
        for _ in 0..2 {
            let next = cx.debug_bounds("next-concept").expect("carousel");
            cx.simulate_click(next.center(), Default::default());
            cx.run_until_parked();
        }
        cx.simulate_click(preview.center(), Default::default());
        cx.run_until_parked();
        assert!(
            cx.debug_bounds("concept-image")
                .expect("expanded")
                .size
                .height
                > preview.size.height
        );
        let center = cx.debug_bounds("concept-image").expect("expanded").center();
        cx.simulate_mouse_move(center, None, Default::default());
        cx.run_until_parked();
        for button in ["copy-wireframe", "expand-wireframe"] {
            let bounds = cx.debug_bounds(button).expect("wireframe control");
            cx.simulate_click(bounds.center(), Default::default());
            cx.run_until_parked();
        }
        assert!(matches!(
            cx.read_from_clipboard()
                .expect("copied PNG")
                .entries()
                .first(),
            Some(gpui::ClipboardEntry::Image(_))
        ));
        let insert = cx.debug_bounds("insert-concept").expect("insert button");
        cx.simulate_click(insert.center(), Default::default());
        cx.run_until_parked();
        let saved = codex_work::ready_result(root, id).expect("saved");
        assert_eq!(saved.sections[0].images, vec![saved.wireframes[2].clone()]);
        assert!(cx.debug_bounds("insert-concept").is_none());
        let remove = cx.debug_bounds("remove-concept").expect("document image");
        assert!(remove.center().x < preview.origin.x);
        cx.simulate_click(remove.center(), Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("insert-concept").is_some());
        assert!(cx.debug_bounds("remove-concept").is_none());
        for (button, screen) in [
            ("toggle-opportunity", Some("prototype-screen-0")),
            ("opportunity-choice-0", Some("prototype-screen-1")),
            ("toggle-opportunity", None),
        ] {
            let bounds = cx.debug_bounds(button).expect("prototype action");
            cx.simulate_click(bounds.center(), Default::default());
            cx.run_until_parked();
            if let Some(screen) = screen {
                assert!(cx.debug_bounds(screen).is_some());
            } else {
                assert!(cx.debug_bounds("document-formatting").is_some());
            }
        }
        note.update_in(cx, |note, _, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Test an inline prompt");
            assert!(!note.dirty);
        });
        tests::uninstall_artifact(root).expect("remove task fixture");
    }

    #[gpui::test]
    fn task_chat_is_responsive_and_keeps_unsent_text_separate(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Evaluate activation","status":"ready","worker":"Research","result":"Try a pilot",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        })).expect("fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(1000.), px(680.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("task-chat-avatar").is_some());
        note.update_in(cx, |note, window, cx| {
            let section = note
                .brief
                .as_ref()
                .and_then(AgentArtifact::current)
                .expect("selected section");
            note.preview_revision(
                section.key.clone(),
                section.body.clone(),
                "Try a smaller pilot 🧭".into(),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("proposed-edit").is_some());
        cx.executor().advance_clock(Duration::from_millis(850));
        cx.run_until_parked();
        note.update_in(cx, |note, window, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Try a pilot");
            assert!(!note.dirty);
            note.finish_revision(false, window, cx);
            assert_eq!(note.editor.read(cx).text(cx), "Try a pilot");
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("proposed-edit").is_none());
        let input = cx
            .debug_bounds("result-input")
            .expect("chat visible beside document");
        assert!(input.origin.x > px(600.) && input.origin.y > px(480.));
        cx.simulate_click(input.center(), Default::default());
        cx.simulate_keystrokes("w h y enter");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Try a pilot");
            assert_eq!(
                note.brief.as_ref().expect("brief").input.read(cx).text(cx),
                "why"
            );
        });
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(20, 10)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("fixture");
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            png.into_inner(),
        )));
        cx.dispatch_action(editor::actions::Paste);
        cx.run_until_parked();
        let remove = cx
            .debug_bounds("chat-remove-0")
            .expect("image in artifact composer");
        cx.simulate_click(remove.center(), Default::default());
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert!(note.images.items.is_empty());
            assert_eq!(note.editor.read(cx).text(cx), "Try a pilot");
        });
        cx.simulate_resize(gpui::size(px(480.), px(540.)));
        cx.run_until_parked();
        for open in [false, true] {
            let toggle = cx.debug_bounds("toggle-result-chat").expect("chat toggle");
            cx.simulate_click(toggle.center(), Default::default());
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("result-input").is_some(), open);
        }
        note.read_with(cx, |note, cx| {
            assert_eq!(
                note.brief.as_ref().expect("brief").input.read(cx).text(cx),
                "why"
            );
        });
    }

    #[gpui::test]
    fn inline_chat_approval_stays_in_the_document_and_checks_the_brain(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::codex_work::meeting::tests;
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("fixture");
        let root = directory.path();
        let work: Work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Product review","status":"ready","result":"Leave this draft alone",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        })).expect("fixture");
        let child = tests::install_chat_approval(root, work.clone()).expect("install prompt");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                root.into(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(940.), px(600.)));
        cx.run_until_parked();
        let preview = cx
            .debug_bounds("chat-approval-preview")
            .expect("inline preview");
        let approve = cx.debug_bounds("chat-approve").expect("one-time approval");
        let input = cx.debug_bounds("result-input").expect("composer");
        assert!(preview.bottom() <= approve.top() && approve.bottom() < input.top());
        cx.simulate_click(approve.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            codex_work::artifact(root, child)
                .expect("still pending")
                .status,
            Status::NeedsYou
        );
        cx.simulate_click(input.center(), Default::default());
        cx.simulate_keystrokes("h i");
        cx.run_until_parked();
        let deny = cx.debug_bounds("chat-deny").expect("deny here");
        cx.simulate_click(deny.center(), Default::default());
        cx.run_until_parked();
        assert_eq!(
            codex_work::artifact(root, child).expect("denied").status,
            Status::Stopped
        );
        assert!(cx.debug_bounds("chat-approve").is_none());
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Leave this draft alone");
            assert_eq!(
                note.brief.as_ref().expect("brief").input.read(cx).text(cx),
                "hi"
            );
        });
        tests::uninstall_artifact(root).expect("remove fixture");
    }

    #[gpui::test]
    fn approval_artifact_preserves_literal_preview_and_revision_input(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let token = Uuid::new_v4();
        let body = "To   Alex\nContent   **literal** [details](https://example.com)";
        let mut work: Work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Pilot outreach","status":"needs_you",
            "milestone":"Review","decision":"Send this message?","updated_at":chrono::Utc::now()
        }))
        .expect("approval fixture");
        work.approval = Some((token, body.into()));
        work.sections.push(dot_work::Section {
            key: format!("live:approval:{token}"),
            body: body.into(),
            ..Default::default()
        });
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        for width in [480., 1000.] {
            cx.simulate_resize(gpui::size(px(width), px(540.)));
            cx.run_until_parked();
            let bounds = cx
                .debug_bounds("artifact-approval-controls")
                .expect("review controls");
            assert!(bounds.right() <= px(width) && bounds.bottom() <= px(540.));
            assert!(
                cx.debug_bounds("approval-preview")
                    .is_some_and(|b| b.size.height > px(50.))
            );
        }
        note.update_in(cx, |note, window, cx| note.focus(window, cx));
        cx.simulate_keystrokes("cmd-a cmd-b x");
        cx.run_until_parked();
        note.update_in(cx, |note, window, cx| {
            assert_eq!(note.editor.read(cx).text(cx), body);
            assert!(!note.dirty);
            window.focus(
                &note
                    .brief
                    .as_ref()
                    .expect("artifact")
                    .input
                    .focus_handle(cx),
                cx,
            );
        });
        cx.simulate_keystrokes("w a i t");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(
                note.brief
                    .as_ref()
                    .expect("artifact")
                    .input
                    .read(cx)
                    .text(cx),
                "wait"
            );
            assert_eq!(note.approval, Some(token));
        });
    }

    #[gpui::test]
    fn typed_arrows_replace_only_the_last_hyphen_in_prose(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            let field = note_editor("", false, window, cx);
            field.update(cx, |editor, cx| {
                for text in ["👋 -> first ", "-", ">", " next --", ">"] {
                    editor.handle_input(text, window, cx);
                }
                assert_eq!(editor.text(cx), "👋 -> first → next -->");
            });
        });
    }

    fn open_brief<'a>(
        body: &str,
        cx: &'a mut gpui::TestAppContext,
    ) -> (Entity<ResultNote>, &'a mut gpui::VisualTestContext) {
        open_section("live:prep:a", body, cx)
    }

    #[gpui::test]
    fn contents_can_stay_open_and_chat_does_not_move_on_hover(cx: &mut gpui::TestAppContext) {
        let (_, cx) = open_brief("## Agenda\n- Review", cx);
        cx.run_until_parked();
        let toggle = cx.debug_bounds("ICON-ListTree").expect("contents button");
        cx.simulate_click(toggle.center(), Default::default());
        cx.run_until_parked();
        cx.simulate_mouse_move(gpui::point(px(600.), px(300.)), None, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("brief-contents").is_some());
        cx.simulate_click(toggle.center(), Default::default());
        cx.run_until_parked();
        let chat = cx.debug_bounds("toggle-result-chat").expect("chat");
        cx.simulate_click(chat.center(), Default::default());
        cx.run_until_parked();
        let panel = cx.debug_bounds("result-conversation").expect("chat panel");
        let edge = cx.debug_bounds("contents-edge").expect("edge");
        cx.simulate_mouse_move(edge.center(), None, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("brief-contents").is_some());
        assert_eq!(cx.debug_bounds("result-conversation"), Some(panel));
        cx.simulate_mouse_move(panel.center(), None, Default::default());
        cx.run_until_parked();
        assert!(cx.debug_bounds("brief-contents").is_none());
        cx.simulate_resize(gpui::size(px(500.), px(650.)));
        cx.run_until_parked();
        assert!(cx.debug_bounds("contents-edge").is_none());
    }

    #[gpui::test]
    fn recap_draft_previews_the_prompt_without_changing_the_task(cx: &mut gpui::TestAppContext) {
        let body = "## Action items\n- [ ] me: Write the launch plan";
        let (note, cx) = open_section("live:recap:a", body, cx);
        cx.run_until_parked();
        let shortcut = cx.debug_bounds("recap-task").expect("task shortcut");
        cx.simulate_click(shortcut.center(), Default::default());
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            let brief = note.brief.as_ref().expect("brief");
            assert!(brief.open);
            assert!(
                brief
                    .input
                    .read(cx)
                    .text(cx)
                    .contains("Write the launch plan")
            );
            assert_eq!(note.editor.read(cx).text(cx), body);
        });
        note.update_in(cx, |note, window, cx| {
            note.brief
                .as_ref()
                .expect("brief")
                .input
                .update(cx, |editor, cx| {
                    editor.set_text("Keep my edits", window, cx);
                });
        });
        cx.run_until_parked();
        let shortcut = cx.debug_bounds("recap-task").expect("task shortcut");
        cx.simulate_click(shortcut.center(), Default::default());
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            let brief = note.brief.as_ref().expect("brief");
            assert_eq!(brief.input.read(cx).text(cx), "Keep my edits");
        });
    }

    fn open_section<'a>(
        key: &str,
        body: &str,
        cx: &'a mut gpui::TestAppContext,
    ) -> (Entity<ResultNote>, &'a mut gpui::VisualTestContext) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            // The real macOS keymap, so an editor binding for ⌘I can't
            // silently win over the brief's formatting.
            let bindings = settings::KeymapFile::load_asset_allow_partial_failure(
                "keymaps/default-macos.json",
                cx,
            )
            .expect("keymap");
            cx.bind_keys(bindings);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Weekly","status":"ready","result":body,
            "meeting":{"key":"one","calendar":"Work","start":Local::now(),"title":"Weekly"},
            "sections":[{"key":key,"title":"Weekly","body":body,"done":false}],
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("meeting");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Weekly".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(1050.), px(720.)));
        (note, cx)
    }

    fn select_brief(
        note: &Entity<ResultNote>,
        selection: Range<usize>,
        cx: &mut gpui::VisualTestContext,
    ) {
        note.update_in(cx, |note, window, cx| {
            note.focus(window, cx);
            note.editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([
                        MultiBufferOffset(selection.start)..MultiBufferOffset(selection.end)
                    ])
                });
            });
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn prep_table_fits_its_rows_without_a_spare_line(cx: &mut gpui::TestAppContext) {
        let body = "Decide today.\n\n| Who | Ask |\n| --- | --- |\n| Jo | Can support cover the rollout on Friday if we ship the pilot today? |\n## Next\n- Call Jo";
        let (note, cx) = open_brief(body, cx);
        let mut heights = Vec::new();
        for width in [1050., 410.] {
            cx.simulate_resize(gpui::size(px(width), px(780.)));
            note.update_in(cx, |note, window, cx| {
                note.select_part("live:prep:a".into(), window, cx);
            });
            cx.run_until_parked();
            let grid = cx.debug_bounds("brief-table-grid").expect("visible grid");
            heights.push(grid.size.height);
            note.update_in(cx, |note, window, cx| {
                let id = *note.editor_tables.first().expect("prep table");
                note.editor.update(cx, |editor, cx| {
                    let block = editor
                        .display_snapshot(cx)
                        .block_for_id(editor::display_map::BlockId::Custom(id))
                        .expect("visible table");
                    let line = editor
                        .style(cx)
                        .text
                        .line_height_in_pixels(window.rem_size());
                    let height = line * block.height() as f32;
                    assert!(
                        height >= grid.size.height && height < grid.size.height + line + px(4.),
                        "block {height:?}, grid {grid:?}, line {line:?}"
                    );
                    assert_eq!(editor.text(cx), body);
                });
            });
        }
        assert!(
            heights.first() < heights.last(),
            "the narrow row should wrap"
        );
    }

    #[gpui::test]
    fn enter_after_bold_exits_the_style_in_a_brief(cx: &mut gpui::TestAppContext) {
        let (note, cx) = open_brief("Christmas Week", cx);
        select_brief(&note, 0..14, cx);
        cx.simulate_keystrokes("cmd-b");
        cx.run_until_parked();
        select_brief(&note, 16..16, cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.simulate_input("Tuesday");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "**Christmas Week**\nTuesday");
        });
    }

    #[gpui::test]
    fn backspace_after_bold_deletes_visible_letters_in_a_brief(cx: &mut gpui::TestAppContext) {
        let (note, cx) = open_brief("**Christmas Week**", cx);
        select_brief(&note, 18..18, cx);
        cx.simulate_keystrokes("backspace backspace backspace");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "**Christmas W**");
        });
        cx.simulate_input("ork");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "**Christmas Work**");
        });
    }

    #[gpui::test]
    fn splitting_a_formatted_checklist_is_one_undoable_edit(cx: &mut gpui::TestAppContext) {
        let original = "- [x] **abcd**";
        let (note, cx) = open_brief(original, cx);
        select_brief(&note, 10..10, cx);
        let text = |cx: &mut gpui::VisualTestContext| {
            note.read_with(cx, |note, cx| note.editor.read(cx).text(cx))
        };
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(text(cx), "- [x] **ab**\n- [ ] **cd**");
        cx.simulate_keystrokes("cmd-z");
        cx.run_until_parked();
        assert_eq!(text(cx), original);
        cx.simulate_keystrokes("cmd-shift-z");
        cx.run_until_parked();
        cx.simulate_input("X");
        cx.run_until_parked();
        assert_eq!(text(cx), "- [x] **ab**\n- [ ] **Xcd**");
        note.read_with(cx, |note, cx| {
            assert_eq!(note.source.read(cx).text(cx), original)
        });
    }

    #[gpui::test]
    fn word_and_line_deletion_in_a_brief_leave_no_empty_tags(cx: &mut gpui::TestAppContext) {
        let (note, cx) = open_brief("**Christmas Week**", cx);
        select_brief(&note, 18..18, cx);
        cx.simulate_keystrokes("alt-backspace");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "**Christmas **")
        });
        cx.simulate_keystrokes("cmd-backspace");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| assert_eq!(note.editor.read(cx).text(cx), ""));
        cx.simulate_keystrokes("cmd-i");
        cx.simulate_input("Hi");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "<i>Hi</i>\n")
        });
    }

    #[gpui::test]
    fn command_i_formats_selected_brief_text_before_signature_help(cx: &mut gpui::TestAppContext) {
        let (note, cx) = open_brief("Ship it Friday", cx);
        select_brief(&note, 8..14, cx);
        cx.simulate_keystrokes("cmd-i");
        cx.run_until_parked();
        note.update_in(cx, |note, _, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Ship it _Friday_");
            let snapshot = note
                .editor
                .update(cx, |editor, cx| editor.display_snapshot(cx));
            use editor::display_map::DisplayRow;
            let mut italic = String::new();
            for chunk in snapshot.chunks(
                DisplayRow(0)..DisplayRow(1),
                language::LanguageAwareStyling {
                    tree_sitter: true,
                    diagnostics: true,
                },
                Default::default(),
            ) {
                if chunk
                    .highlight_style
                    .is_some_and(|style| style.font_style == Some(gpui::FontStyle::Italic))
                {
                    italic.push_str(chunk.text);
                }
            }
            assert_eq!(italic, "Friday");
        });
        cx.simulate_keystrokes("cmd-i");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Ship it Friday")
        });
    }

    #[gpui::test]
    fn command_b_bolds_the_selected_words(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.bind_keys([
                gpui::KeyBinding::new("cmd-u", editor::actions::UndoSelection, Some("Editor")),
                gpui::KeyBinding::new("tab", editor::actions::Tab, Some("Editor")),
                gpui::KeyBinding::new("shift-tab", editor::actions::Backtab, Some("Editor")),
            ]);
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
        });
        let work = serde_json::from_value(serde_json::json!({
            "id":Uuid::new_v4(),"title":"Brief","status":"ready","result":"Ship it Friday",
            "milestone":"Finished","updated_at":chrono::Utc::now()
        }))
        .expect("fixture");
        let (note, cx) = cx.add_window_view(|window, cx| {
            ResultNote::new(
                PathBuf::new(),
                work,
                "Growth".into(),
                worker_faces::FACES[0],
                true,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(px(480.), px(540.)));
        note.update_in(cx, |note, window, cx| {
            note.focus(window, cx);
            note.editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(8)..MultiBufferOffset(14)])
                });
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-u");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Ship it <u>Friday</u>")
        });
        cx.simulate_keystrokes("cmd-u");
        cx.simulate_keystrokes("cmd-b");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Ship it **Friday**");
        });
        note.update_in(cx, |note, _, cx| {
            let snapshot = note
                .editor
                .update(cx, |editor, cx| editor.display_snapshot(cx));
            use editor::display_map::DisplayRow;
            let mut rendered = String::new();
            for chunk in snapshot.chunks(
                DisplayRow(0)..DisplayRow(1),
                language::LanguageAwareStyling {
                    tree_sitter: true,
                    diagnostics: true,
                },
                Default::default(),
            ) {
                if chunk
                    .highlight_style
                    .is_some_and(|style| style.font_weight == Some(gpui::FontWeight::BOLD))
                {
                    rendered.push_str(chunk.text);
                }
            }
            assert_eq!(rendered, "Friday");
        });
        cx.simulate_keystrokes("cmd-shift-8");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "- Ship it **Friday**");
        });
        cx.simulate_keystrokes("tab tab shift-tab");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "    - Ship it **Friday**")
        });
        cx.simulate_keystrokes("shift-tab");
        cx.write_to_clipboard(ClipboardItem::new_string(
            "https://github.com/acme/site/pull/7".into(),
        ));
        note.update_in(cx, |note, window, cx| {
            note.editor.update(cx, |editor, cx| {
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(2)..MultiBufferOffset(6)])
                });
            });
        });
        cx.simulate_keystrokes("cmd-k");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(
                note.editor.read(cx).text(cx),
                "- [Ship](https://github.com/acme/site/pull/7) it **Friday**"
            );
        });
    }
}

pub(super) struct ActivityView {
    root: PathBuf,
    groups: Vec<crate::activity::Group>,
    focus: FocusHandle,
    detail: Option<(usize, Entity<Editor>)>,
    limit: usize,
    error: Option<&'static str>,
    confirm: bool,
    _transparent: gpui::Subscription,
}

impl MenuView {
    pub(super) fn open_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.dot_root.clone();
        let display = window.display(cx).map(|d| d.id());
        let bounds = Bounds::centered(display, gpui::size(px(540.), px(560.)), cx);
        for handle in cx
            .windows()
            .into_iter()
            .filter_map(|handle| handle.downcast::<ActivityView>())
        {
            if handle.read(cx).is_ok_and(|view| view.root == root)
                && handle
                    .update(cx, |view, window, cx| {
                        view.refresh(false, cx);
                        focus_input_panel(view.focus.clone(), window, cx);
                    })
                    .is_ok()
            {
                return;
            }
        }
        if cx
            .open_window(
                WindowOptions {
                    is_movable: true,
                    ..popup(bounds, true, display)
                },
                move |window, cx| {
                    let view = cx.new(|cx| {
                        let mut view = ActivityView {
                            root,
                            groups: Vec::new(),
                            focus: cx.focus_handle(),
                            detail: None,
                            limit: 24,
                            error: None,
                            confirm: false,
                            _transparent: keep_transparent(window, cx),
                        };
                        view.refresh(false, cx);
                        view
                    });
                    focus_input_panel(view.read(cx).focus.clone(), window, cx);
                    view
                },
            )
            .is_err()
        {
            self.error = Some("Couldn’t open local activity.".into());
            cx.notify();
        }
    }
}

impl ActivityView {
    fn refresh(&mut self, clear: bool, cx: &mut Context<Self>) {
        self.error = None;
        self.detail = None;
        self.confirm = false;
        self.limit = 24;
        if clear && crate::activity::clear(&self.root).is_err() {
            self.error = Some("Couldn’t clear activity.");
        } else {
            match crate::activity::read(&self.root) {
                Ok(mut groups) => {
                    let slots = codex_work::recorded_slots(&self.root);
                    for group in &mut groups {
                        if group.worker_slot.is_none() {
                            group.worker_slot =
                                group.latest.task.and_then(|id| slots.get(&id).copied());
                        }
                    }
                    self.groups = groups;
                }
                Err(_) => self.error = Some("Couldn’t load activity."),
            }
        }
        cx.notify();
    }

    fn rows(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let mut list = v_flex()
            .id("activity-rows")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px_2();
        if let Some(error) = self.error {
            list = list.child(Label::new(error).color(Color::Error));
        } else if self.groups.is_empty() {
            list = list.child(
                div()
                    .p_3()
                    .child(Label::new("No activity yet.").color(Color::Muted)),
            );
        }
        for (index, group) in self.groups.iter().take(self.limit).enumerate() {
            let event = &group.latest;
            let face = group
                .worker_slot
                .and_then(|slot| worker_faces::FACES.get(slot));
            let detail = self.detail.as_ref().filter(|(row, _)| *row == index);
            let open = detail.is_some();
            let title = event
                .text
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or(&event.action);
            let time = event
                .at
                .with_timezone(&Local)
                .format("%b %-d · %-I:%M %p")
                .to_string();
            let state = match event.action.as_str() {
                "Ready" => Color::Success,
                "Failed" => Color::Error,
                "Working" | "Needs you" => Color::Accent,
                _ => Color::Muted,
            };
            let portrait = h_flex().w(px(36.)).justify_center().map(|icon| {
                if let Some(face) = face {
                    icon.child(face.portrait(None).render(32.))
                } else {
                    icon.child(
                        Icon::new(if event.task.is_some() {
                            IconName::HistoryRerun
                        } else {
                            IconName::Sparkle
                        })
                        .color(Color::Muted),
                    )
                }
            });
            let label = face
                .map(|face| format!("{} · {}", face.name(), event.action))
                .unwrap_or_else(|| event.action.clone());
            list = list.child(
                v_flex()
                    .flex_none()
                    .py_0p5()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(
                        h_flex()
                            .id(("activity-group", index))
                            .tab_index(0)
                            .tab_stop(true)
                            .aria_label(format!("{label} · {title} · {time}"))
                            .gap_2()
                            .p_2()
                            .rounded_lg()
                            .cursor_pointer()
                            .hover(|style| style.bg(colors.element_hover))
                            .focus_visible(|style| style.bg(colors.element_selected))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.detail = if open {
                                    None
                                } else {
                                    this.groups.get(index).map(|group| {
                                        (index, note_editor(&group.detail(), true, window, cx))
                                    })
                                };
                                cx.notify();
                            }))
                            .child(portrait)
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Label::new(title.chars().take(140).collect::<String>())
                                            .truncate(),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .child(
                                                Label::new(event.action.clone())
                                                    .size(LabelSize::Small)
                                                    .color(state),
                                            )
                                            .child(
                                                Label::new(time)
                                                    .size(LabelSize::Small)
                                                    .color(Color::Muted),
                                            ),
                                    ),
                            )
                            .child(
                                Icon::new(if open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(IconSize::Small)
                                .color(Color::Muted),
                            ),
                    )
                    .when_some(detail, |view, (_, editor)| {
                        view.child(
                            div()
                                .h(px(184.))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(colors.element_background)
                                .child(editor.clone()),
                        )
                    }),
            );
        }
        if self.groups.len() > self.limit {
            list = list.child(
                Button::new("older", "Show older activity")
                    .tab_index(0_isize)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.limit += 24;
                        cx.notify();
                    })),
            );
        }
        list
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        v_flex()
            .id("local-activity")
            .track_focus(&self.focus)
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(colors.editor_background)
            .border_1()
            .border_color(colors.border)
            .capture_any_mouse_down(activate_on_press)
            .capture_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" || (key.modifiers.platform && key.key == "w") {
                    cx.stop_propagation();
                    window.remove_window();
                }
            }))
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(colors.border_variant)
                    .child(div().flex_1().child(Label::new(if self.confirm {
                        "Clear this Brain’s activity?"
                    } else {
                        "Activity  ·  On this Mac"
                    })))
                    .child(
                        Button::new("refresh", if self.confirm { "Cancel" } else { "Refresh" })
                            .tab_index(0_isize)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(false, cx))),
                    )
                    .child(
                        Button::new(
                            "clear",
                            if self.confirm {
                                "Confirm clear"
                            } else {
                                "Clear…"
                            },
                        )
                        .tab_index(0_isize)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.confirm {
                                this.refresh(true, cx)
                            } else {
                                this.confirm = true;
                                cx.notify()
                            }
                        })),
                    )
                    .child(
                        IconButton::new("close", IconName::Close)
                            .tab_index(0_isize)
                            .aria_label("Close activity")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(self.rows(cx))
            .child(
                h_flex().p_3().child(
                    Label::new("Last 500 events · Questions and tasks only")
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                ),
            )
    }
}
