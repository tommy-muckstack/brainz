use super::*;
#[path = "brief_format.rs"]
mod brief_format;
use crate::dot_work::{Status, Work};
use editor::{MultiBufferOffset, ToOffset as _};
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

pub(super) struct ResultNote {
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
        let Some(work) = inbox
            .items
            .iter()
            .find(|work| work.id == id && work.status == Status::Ready)
        else {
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
        let work = if local {
            match codex_work::ready_result(&root, id) {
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
        let version = work.updated_at;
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
        } else if local {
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
    let bounds = Bounds::centered(display, gpui::size(px(480.), px(540.)), cx);
    for handle in cx
        .windows()
        .into_iter()
        .filter_map(|handle| handle.downcast::<ResultNote>())
    {
        let note = handle.read(cx)?;
        if note.root == root && note.id == id {
            handle.update(cx, |note, window, cx| {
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
                    decorate(&note.source.clone(), window, cx);
                    note.refresh_tables(true, window, cx);
                    cx.notify();
                }
                note.focus(window, cx)
            })?;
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
                decorate(&note.source.clone(), window, cx);
            });
            focus_input_panel(view.read(cx).editor.focus_handle(cx), window, cx);
            view
        },
    )?;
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
            font_family: Some(
                <theme_settings::ThemeSettings as settings::Settings>::get_global(cx)
                    .ui_font
                    .family
                    .clone(),
            ),
            font_size: Some(px(16.).into()),
            ..Default::default()
        });
        editor
    })
}

impl ResultNote {
    fn new(
        root: PathBuf,
        work: Work,
        project: String,
        face: worker_faces::Face,
        local: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = work.id;
        let original = work.result.unwrap_or(work.milestone);
        let opening = work
            .edited_result
            .clone()
            .unwrap_or_else(|| original.clone());
        let editor = note_editor(&opening, false, window, cx);
        let source = note_editor(&original, true, window, cx);
        let edits = cx.subscribe_in(
            &editor,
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
            &editor,
            window,
            |this, _, event: &editor::EditorEvent, window, cx| {
                if matches!(event, editor::EditorEvent::SelectionsChanged { .. }) {
                    this.refresh_tables(false, window, cx);
                }
            },
        );
        #[cfg(target_os = "macos")]
        make_resizable(window);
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
            cx.spawn_in(window, async move |_, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if !codex_work::result_available(&root, id) {
                        cx.update(|window, _| window.remove_window()).log_err();
                        break;
                    }
                }
            })
        };
        Self {
            root,
            id,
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
            self.error = codex_work::save_result_edit(
                &self.root,
                self.id,
                &self.original,
                &self.editor.read(cx).text(cx),
            )
            .is_err();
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
fn decorate(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let weak = editor.downgrade();
    let muted = cx.theme().colors().text_muted;
    let accent = cx.theme().colors().text_accent;
    let border = cx.theme().colors().border;
    let ink = cx.theme().colors().text;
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
                                .w(px(18.))
                                .text_color(muted)
                                .child("•")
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
                                    .w(px(22.))
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .mt(px(1.))
                                            .rounded(px(4.))
                                            .border_1()
                                            .border_color(if done { accent } else { border })
                                            .when(done, |check| check.bg(accent))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(done, |check| {
                                                check.child(
                                                    Icon::new(IconName::Check)
                                                        .size(IconSize::XSmall)
                                                        .color(Color::Custom(gpui::white())),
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
                    font_weight: Some(gpui::FontWeight::SEMIBOLD),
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
                        thickness: px(1.),
                        color: None,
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

fn render_table(
    table: &brief_format::Table,
    jump: Option<(gpui::WeakEntity<Editor>, usize)>,
    cx: &mut editor::display_map::BlockContext,
) -> AnyElement {
    let colors = cx.app.theme().colors();
    let (border, header_bg, text, muted) = (
        colors.border_variant,
        colors.element_background,
        colors.text,
        colors.text_muted,
    );
    let shares = table_shares(table);
    let row =
        |cells: &Vec<String>, header: bool| {
            h_flex()
                .w_full()
                .items_start()
                .when(header, |row| row.bg(header_bg))
                .border_b_1()
                .border_color(border)
                .children(cells.iter().zip(&shares).zip(&table.align).map(
                    |((cell, share), align)| {
                        div()
                            .flex_basis(gpui::relative(*share))
                            .flex_grow(1.)
                            .min_w_0()
                            .px_2()
                            .py_1p5()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(if header { muted } else { text })
                            .when(header, |cell| cell.font_weight(gpui::FontWeight::SEMIBOLD))
                            .map(|cell| match align {
                                brief_format::Align::Left => cell,
                                brief_format::Align::Center => cell.text_center(),
                                brief_format::Align::Right => cell.text_right(),
                            })
                            .child(cell.clone())
                    },
                ))
        };
    div()
        .id(cx.block_id)
        .w(cx.max_width - cx.margins.gutter.full_width() - px(8.))
        .ml(cx.margins.gutter.full_width())
        .h(cx.line_height * cx.height as f32)
        .py_1()
        .child(
            v_flex()
                .w_full()
                .max_h_full()
                .overflow_hidden()
                .rounded_lg()
                .border_1()
                .border_color(border)
                .child(row(&table.header, true))
                .children(table.rows.iter().map(|cells| row(cells, false))),
        )
        .when_some(jump, |table, (editor, at)| {
            table.cursor_text().on_click(move |_, window, cx| {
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

/// Opens `path` in the Brainz window whose brain holds it.
fn open_in_brain(path: &std::path::Path, cx: &mut App) {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let target = cx.windows().into_iter().find_map(|handle| {
        let window = handle.downcast::<workspace::MultiWorkspace>()?;
        let workspace = window.read(cx).ok()?.workspace().clone();
        let holds = workspace.read(cx).visible_worktrees(cx).any(|tree| {
            let root = tree.read(cx).abs_path();
            canonical.starts_with(root.canonicalize().unwrap_or_else(|_| root.to_path_buf()))
        });
        holds.then_some((window, workspace))
    });
    let Some((window, workspace)) = target else {
        cx.open_with_system(path);
        return;
    };
    window
        .update(cx, |_, window, cx| {
            window.activate_window();
            workspace.update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(canonical, workspace::OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            });
        })
        .log_err();
}

/// Makes the borderless note resizable from its edges like a window.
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
        decorate(&self.editor, window, cx);
        self.refresh_tables(true, window, cx);
    }

    /// Draws each table as a grid, except the one the caret is in, which
    /// shows its Markdown to edit. Clicking a grid puts the caret in it.
    fn refresh_tables(&mut self, source_too: bool, window: &mut Window, cx: &mut Context<Self>) {
        let width = f32::from(window.bounds().size.width) - 40.;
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
                    .filter(|table| {
                        !caret.is_some_and(|at| table.lines.start <= at && at <= table.lines.end)
                    })
                    .map(|table| {
                        let last_line = text[..table.lines.end]
                            .rfind('\n')
                            .map_or(0, |index| index + 1);
                        let height = table_lines(&table, width);
                        let jump = (!source).then(|| (weak.clone(), table.lines.start));
                        editor::display_map::BlockProperties {
                            placement: editor::display_map::BlockPlacement::Replace(
                                buffer.anchor_after(MultiBufferOffset(table.lines.start))
                                    ..=buffer.anchor_after(MultiBufferOffset(last_line)),
                            ),
                            height: Some(height),
                            style: editor::display_map::BlockStyle::Flex,
                            render: Arc::new(move |cx| render_table(&table, jump.clone(), cx)),
                            priority: 0,
                        }
                    })
                    .collect();
                blocks.extend(
                    brief_format::flows(&text)
                        .into_iter()
                        .filter(|flow| {
                            !caret.is_some_and(|at| flow.lines.start <= at && at <= flow.lines.end)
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
                editor.insert_blocks(blocks, None, cx)
            });
            if source {
                self.source_tables = inserted;
            } else {
                self.editor_tables = inserted;
            }
        }
    }

    /// Bold, italic, underline, lists, a table and a diagram, one click each.
    fn format_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mark = |id: &'static str,
                    label: &'static str,
                    name: &'static str,
                    mark: brief_format::Mark| {
            ui::ButtonLike::new(id)
                .size(ButtonSize::Compact)
                .aria_label(name)
                .child(
                    div()
                        .w(px(18.))
                        .text_center()
                        .text_size(px(13.))
                        .map(|text| match mark {
                            brief_format::Mark::Bold => text.font_weight(gpui::FontWeight::BOLD),
                            brief_format::Mark::Italic => text.italic(),
                            brief_format::Mark::Underline => text.underline(),
                        })
                        .child(label),
                )
                .on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_mark(mark, window, cx)),
                )
        };
        let list =
            |id: &'static str, icon: IconName, name: &'static str, kind: brief_format::List| {
                IconButton::new(id, icon)
                    .icon_size(IconSize::Small)
                    .aria_label(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_list(kind, cx);
                        window.focus(&this.editor.focus_handle(cx), cx);
                    }))
            };
        h_flex()
            .flex_none()
            .px_3()
            .py_1()
            .gap_0p5()
            .border_t_1()
            .border_color(cx.theme().colors().border_variant)
            .child(mark(
                "format-bold",
                "B",
                "Bold ⌘B",
                brief_format::Mark::Bold,
            ))
            .child(mark(
                "format-italic",
                "I",
                "Italic ⌘I",
                brief_format::Mark::Italic,
            ))
            .child(mark(
                "format-underline",
                "U",
                "Underline ⌘U",
                brief_format::Mark::Underline,
            ))
            .child(
                div()
                    .w_px()
                    .h_4()
                    .mx_1()
                    .bg(cx.theme().colors().border_variant),
            )
            .child(list(
                "format-bullets",
                IconName::ListTree,
                "Bullets ⌘⇧8",
                brief_format::List::Bullet,
            ))
            .child(list(
                "format-checklist",
                IconName::ListTodo,
                "Checklist ⌘⇧L",
                brief_format::List::Task,
            ))
            .child(list(
                "format-numbers",
                IconName::Hash,
                "Numbered list ⌘⇧7",
                brief_format::List::Numbered,
            ))
            .child(
                div()
                    .w_px()
                    .h_4()
                    .mx_1()
                    .bg(cx.theme().colors().border_variant),
            )
            .child(
                IconButton::new("format-link", IconName::Link)
                    .icon_size(IconSize::Small)
                    .aria_label("Link ⌘K")
                    .on_click(cx.listener(|this, _, window, cx| this.insert_link(window, cx))),
            )
            .child(
                IconButton::new("format-table", IconName::Table)
                    .icon_size(IconSize::Small)
                    .aria_label("Insert table ⌘⇧T")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.insert_block(brief_format::TABLE_TEMPLATE, window, cx)
                    })),
            )
            .child(
                IconButton::new("format-diagram", IconName::GitBranch)
                    .icon_size(IconSize::Small)
                    .aria_label("Insert flow diagram ⌘⇧D")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.insert_block(brief_format::FLOW_TEMPLATE, window, cx)
                    })),
            )
            .into_any_element()
    }

    /// Wraps the selection as `[words](url)`, using a link on the clipboard
    /// when there is one; otherwise leaves the caret where the link goes.
    fn insert_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.viewing_original {
            return;
        }
        let copied = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .map(|text| text.trim().to_owned())
            .filter(|text| {
                (text.starts_with("https://") || text.starts_with("http://"))
                    && !text.contains(char::is_whitespace)
            });
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            let (start, end) = (
                selection.start.0.min(text.len()),
                selection.end.0.min(text.len()),
            );
            let words = if start == end {
                "link"
            } else {
                &text[start..end]
            };
            let url = copied.clone().unwrap_or_default();
            let inserted = format!("[{words}]({url})");
            // Without a copied link, the caret waits inside the parentheses.
            let caret = if url.is_empty() {
                start + inserted.len() - 1
            } else {
                start + inserted.len()
            };
            editor.transact(window, cx, |editor, window, cx| {
                editor.edit(
                    [(MultiBufferOffset(start)..MultiBufferOffset(end), inserted)],
                    cx,
                );
                editor.change_selections(Default::default(), window, cx, |selections| {
                    selections.select_ranges([MultiBufferOffset(caret)..MultiBufferOffset(caret)])
                });
            });
        });
        window.focus(&self.editor.focus_handle(cx), cx);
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
    }

    /// ⌘⇧8, ⌘⇧L or ⌘⇧7 on the selected lines.
    fn toggle_list(&mut self, kind: brief_format::List, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| {
            let text = editor.text(cx);
            let snapshot = editor.display_snapshot(cx);
            let selection = editor
                .selections
                .newest::<MultiBufferOffset>(&snapshot)
                .range();
            let edits = brief_format::toggle_list(&text, selection.start.0..selection.end.0, kind);
            editor.edit(
                edits.into_iter().rev().map(|(range, replacement)| {
                    (
                        MultiBufferOffset(range.start)..MultiBufferOffset(range.end),
                        replacement,
                    )
                }),
                cx,
            );
        });
    }
}

impl Render for ResultNote {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let format_bar = (!self.viewing_original).then(|| self.format_bar(cx));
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
        v_flex()
            .id("result-note")
            .group("result-note")
            .size_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(colors.editor_background)
            .border_1()
            .border_color(colors.border)
            .capture_any_mouse_down(activate_on_press)
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" || (key.modifiers.platform && key.key == "w") {
                    cx.stop_propagation();
                    this.close(window, cx);
                    return;
                }
                let modifiers = key.modifiers;
                if this.viewing_original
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
                    "d" if modifiers.shift => Some(brief_format::FLOW_TEMPLATE),
                    "t" if modifiers.shift => Some(brief_format::TABLE_TEMPLATE),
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
            .child(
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
                    .when_some(codex_work::log_path(&self.root, self.id), |row, path| {
                        row.child(
                            IconButton::new("open-result-file", IconName::FileMarkdown)
                                .aria_label("Open in your brain")
                                .tab_index(0_isize)
                                .visible_on_hover("result-note")
                                .on_click(move |_, _, cx| open_in_brain(&path, cx)),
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.pinned = !this.pinned;
                            #[cfg(target_os = "macos")]
                            set_pinned(window, this.pinned);
                            cx.notify();
                        })),
                    )
                    .child(
                        IconButton::new("close-result", IconName::Close)
                            .aria_label("Close result note")
                            .tab_index(0_isize)
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().p_4().child(self.visible().clone()))
            .children(format_bar)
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
    fn command_b_bolds_the_selected_words(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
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
        cx.simulate_keystrokes("cmd-b");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "Ship it **Friday**");
        });
        cx.simulate_keystrokes("cmd-shift-8");
        cx.run_until_parked();
        note.read_with(cx, |note, cx| {
            assert_eq!(note.editor.read(cx).text(cx), "- Ship it **Friday**");
        });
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
