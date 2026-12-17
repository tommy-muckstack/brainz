use super::*;
use crate::dot_work::{MeetingRef, Section};
use codex_work::meeting::{self, Change, Related};
use codex_work::specialists::{Plan, Role};
use gpui::{ScrollHandle, rgb};
use ui::Tooltip;

const INK: u32 = 0x1b2733;
const MUTED: u32 = 0x687482;
const RULE: u32 = 0xe5e9ef;
const TINT: u32 = 0xf3f6fa;

fn ink(color: u32) -> Color {
    Color::Custom(rgb(color).into())
}

fn icon(
    id: impl Into<gpui::ElementId>,
    glyph: IconName,
    label: &'static str,
    active: bool,
) -> IconButton {
    IconButton::new(id, glyph)
        .hover_background(rgb(0xe5ebf7).into())
        .active_background(rgb(0xd5e1f6).into())
        .icon_color(ink(if active { 0x3855ad } else { MUTED }))
        .aria_label(label)
        .tab_index(0_isize)
        .tooltip(Tooltip::text(label))
}

fn paper_text(editor: &mut Editor, size: f32, cx: &mut Context<Editor>) {
    editor.set_text_style_refinement(gpui::TextStyleRefinement {
        font_family: Some("Google Sans".into()),
        font_size: Some(px(size).into()),
        color: Some(rgb(INK).into()),
        line_height: Some(gpui::relative(1.67)),
        ..Default::default()
    });
    editor.set_current_line_highlight(Some(editor::CurrentLineHighlight::None));
    editor.set_cursor_color(Some(rgb(0x3455ae).into()), cx);
    editor.set_selection_color(Some(rgb(0xcadfff).into()), cx);
}

pub(super) fn paper_editor(editor: &Entity<Editor>, cx: &mut App) {
    editor.update(cx, |ed, cx| {
        paper_text(ed, 17., cx);
        ed.set_surface_color(Some(gpui::white()), cx);
        ed.set_show_vertical_scrollbar(false, cx);
    })
}

fn outline(text: &str) -> Vec<(usize, String)> {
    let mut entries = Vec::new();
    let mut offset = 0;
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            fenced = !fenced;
        } else if !fenced
            && let Some(title) = brief_format::heading(trimmed)
                .map(|(n, _)| &trimmed[n..])
                .or_else(|| trimmed.strip_prefix("**")?.strip_suffix("**"))
            && !title.is_empty()
            && title.len() <= 180
        {
            entries.push((offset, brief_format::plain(title)));
        }
        offset += line.len();
    }
    entries
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Chat,
    Activity,
}

pub(super) struct Brief {
    meeting: MeetingRef,
    parts: Vec<Section>,
    selected: String,
    // Preserve a generated title exactly when displaying it in the page header.
    prefix: String,
    pub(super) input: Entity<Editor>,
    pub(super) open: bool,
    auto_chat: bool,
    panel: Panel,
    outline: bool,
    more: bool,
    formatting: bool,
    reviewer: Option<Role>,
    reviewers_open: bool,
    waiting: Option<String>,
    related: Vec<Related>,
    message: Option<String>,
    chat_scroll: ScrollHandle,
    preview: Option<(String, usize)>,
    project: Option<String>,
}

impl Brief {
    pub(super) fn new(root: &Path, work: &Work, window: &mut Window, cx: &mut App) -> Option<Self> {
        let task = work.meeting.is_none();
        let mut meeting = work
            .meeting
            .clone()
            .unwrap_or_else(|| meeting::task_ref(work));
        if !task
            && meeting.calendar.is_empty()
            && let Some(event) = cx.try_global::<MenuState>().and_then(|state| {
                state
                    .events
                    .iter()
                    .find(|event| proactive::key(event) == meeting.key)
            })
        {
            meeting.calendar = event.calendar.to_string();
        }
        let selected = work
            .sections
            .iter()
            .find(|part| matches!(part.kind(), "Pre-meeting brief" | "Task"))
            .or_else(|| work.sections.iter().find(|part| part.kind() == "Notes"))
            .or_else(|| work.sections.last())?
            .key
            .clone();
        let prefix = work
            .sections
            .iter()
            .find(|p| p.key == selected)
            .map(|p| title_prefix(p, &meeting.title))
            .unwrap_or_default();
        let input = cx.new(|cx| {
            let mut editor = Editor::auto_height(1, 4, window, cx);
            editor.set_placeholder_text(
                if task {
                    match work.worker.as_deref() {
                        Some("Research") => "Ask Research…",
                        Some("Actions") => "Ask Actions…",
                        _ => "Ask or revise…",
                    }
                } else {
                    "Ask Brainz…"
                },
                window,
                cx,
            );
            paper_text(&mut editor, 15., cx);
            editor
        });
        let related = meeting::related(root, &meeting).unwrap_or_default();
        let waiting = related
            .iter()
            .find(|job| {
                job.status.active()
                    && (job.key.starts_with("live:question:")
                        || job.key.starts_with("live:action:"))
            })
            .map(|job| job.key.clone());
        let chat_scroll = ScrollHandle::new();
        chat_scroll.scroll_to_bottom();
        Some(Self {
            meeting,
            selected,
            prefix,
            parts: work.sections.clone(),
            input,
            open: task && !compact(window),
            auto_chat: task,
            outline: !task && window.bounds().size.width >= px(620.),
            more: false,
            formatting: false,
            reviewer: None,
            reviewers_open: false,
            panel: Panel::Chat,
            waiting,
            related,
            message: None,
            chat_scroll,
            preview: None,
            project: work.project_id.clone(),
        })
    }
    pub(super) fn adapt(&mut self, window: &Window, cx: &App) {
        if self.auto_chat {
            self.open = !compact(window) || self.input.focus_handle(cx).is_focused(window);
        }
    }
    fn task(&self) -> bool {
        meeting::task_id(&self.meeting).is_some()
    }

    fn steerable(&self) -> Option<Uuid> {
        let key = self.waiting.as_ref()?;
        self.related
            .iter()
            .find(|job| {
                job.key == *key
                    && !job.approval
                    && (job.status == Status::NeedsYou
                        || (self.task() && matches!(job.status, Status::Working | Status::Queued)))
            })
            .map(|job| job.id)
    }

    pub(super) fn sidebar_width(&self, window: &Window) -> f32 {
        if self.open && !compact(window) {
            (f32::from(window.bounds().size.width) * 0.355).clamp(304., 406.)
        } else {
            0.
        }
    }
    fn contents_width(&self, window: &Window) -> f32 {
        if !self.outline {
            return 0.;
        }
        let available = f32::from(window.bounds().size.width) - self.sidebar_width(window);
        if available < 620. {
            156.
        } else {
            (available * 0.21).clamp(146., 224.)
        }
    }
    pub(super) fn page_width(&self, window: &Window) -> f32 {
        (f32::from(window.bounds().size.width)
            - self.sidebar_width(window)
            - self.contents_width(window)
            - 64.)
            .clamp(180., 740.)
    }
    pub(super) fn body(&self) -> Option<&str> {
        self.current()
            .map(|part| part.body.strip_prefix(&self.prefix).unwrap_or(&part.body))
    }
    pub(super) fn clear_suggestion(&mut self) {
        if let Some(part) = self.parts.iter_mut().find(|part| part.key == self.selected) {
            part.suggestion = None;
        }
    }

    pub(super) fn current(&self) -> Option<&Section> {
        self.parts.iter().find(|part| part.key == self.selected)
    }
    fn apply(&mut self, root: &Path, id: Uuid, key: &str, change: Change) -> Result<()> {
        let saved = meeting::edit(root, id, key, change)?;
        if let Some(part) = self.parts.iter_mut().find(|part| part.key == key) {
            *part = saved;
        } else {
            self.parts.push(saved);
        }
        self.preview = None;
        Ok(())
    }
    pub(super) fn save(&mut self, root: &Path, id: Uuid, text: String) -> Result<()> {
        self.apply(
            root,
            id,
            &self.selected.clone(),
            Change::Type(format!("{}{text}", self.prefix)),
        )
    }
}

fn title_prefix(part: &Section, title: &str) -> String {
    if part.kind() != "Pre-meeting brief" || title.trim().is_empty() {
        return String::new();
    }
    let Some((first, rest)) = part.body.split_once('\n') else {
        return String::new();
    };
    let normalize = |s: &str| {
        s.trim()
            .trim_start_matches('#')
            .trim()
            .trim_matches('*')
            .replace(['—', '–'], "-")
    };
    if normalize(first) != normalize(title) {
        return String::new();
    }
    let rest = rest.trim_start_matches(['\n', '\r']);
    part.body[..part.body.len() - rest.len()].to_owned()
}

fn compact(window: &Window) -> bool {
    window.bounds().size.width < px(740.)
}
fn stamp(at: Option<chrono::DateTime<chrono::Utc>>) -> String {
    at.map(|at| {
        at.with_timezone(&Local)
            .format("%b %-d · %-I:%M %p")
            .to_string()
    })
    .unwrap_or_default()
}
fn author(name: &str) -> &str {
    if name.is_empty() { "Brainz" } else { name }
}

impl ResultNote {
    fn toggle_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(brief) = &mut self.brief {
            brief.auto_chat = false;
            brief.open = !brief.open || brief.panel != panel;
            brief.panel = panel;
            brief.more = false;
            if brief.open && panel == Panel::Chat {
                brief.chat_scroll.scroll_to_bottom();
                window.focus(&brief.input.focus_handle(cx), cx);
            } else {
                self.focus(window, cx);
            }
            self.refresh_tables(false, window, cx);
            cx.notify();
        }
    }

    fn update_part(
        &mut self,
        key: String,
        change: Change,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.save(cx) {
            cx.notify();
            return;
        }
        let Some(brief) = &mut self.brief else { return };
        if let Err(error) = brief.apply(&self.root, self.id, &key, change) {
            brief.message = Some(error.to_string());
            cx.notify();
            return;
        }
        brief.message = None;
        self.select_part(key, window, cx);
    }

    pub(super) fn select_part(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save(cx) {
            cx.notify();
            return;
        }
        let Some(brief) = &mut self.brief else { return };
        let Some(part) = brief.parts.iter().find(|part| part.key == key) else {
            return;
        };
        if let Ok(work) = codex_work::ready_result(&self.root, self.id)
            && work.sections.last().is_some_and(|latest| latest.key == key)
        {
            codex_work::meeting::mark_read(&self.root, self.id, work.updated_at).log_err();
        }
        brief.prefix = title_prefix(part, &brief.meeting.title);
        let body = part.body.strip_prefix(&brief.prefix).unwrap_or(&part.body);
        brief.selected = key;
        if window.bounds().size.width < px(620.) {
            brief.outline = false;
        }
        brief.preview = None;
        if compact(window) {
            brief.auto_chat = false;
            brief.open = false;
        }
        self.pending = None;
        self.insert = None;
        self.selection = 0..0;
        self.original = body.to_owned();
        self.last_text = body.to_owned();
        self.editor = note_editor(body, false, window, cx);
        paper_editor(&self.editor, cx);
        self.source = note_editor(body, true, window, cx);
        self.editor_tables.clear();
        self.source_tables.clear();
        (self._edits, self._selections) = Self::subscribe_editor(&self.editor, window, cx);
        self.copied = false;
        self.decorate(window, cx);
        self.focus(window, cx);
        cx.notify();
    }

    pub(super) fn refresh_brief(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(brief) = &mut self.brief else { return };
        let Ok(mut work) = codex_work::ready_result(&self.root, self.id) else {
            return;
        };
        meeting::prepare_document(&mut work);
        self.rating_key = meeting::run_key(&work);
        if let Some(meeting) = work.meeting
            && meeting.capture != brief.meeting.capture
        {
            brief.meeting = meeting;
            cx.notify();
        }
        let Some(related) = meeting::related(&self.root, &brief.meeting) else {
            return;
        };
        if let Some(key) = &brief.waiting
            && let Some(job) = related.iter().find(|job| job.key == *key)
            && matches!(job.status, Status::Failed | Status::Stopped)
        {
            brief.input.update(cx, |input, cx| {
                if input.text(cx).trim().is_empty() {
                    input.set_text(job.title.clone(), window, cx);
                }
            });
            brief.message = Some(job.detail.clone());
            brief.waiting = None;
            cx.notify();
        }
        if let Some(key) = &brief.waiting
            && !related.iter().any(|job| &job.key == key)
            && !work.sections.iter().any(|part| &part.key == key)
            && brief.related.iter().any(|job| &job.key == key)
        {
            brief.waiting = None;
            brief.message = Some("Reply unavailable. Please try again.".into());
            cx.notify();
        }
        if brief.related != related {
            brief.related = related;
            cx.notify();
        }
        if brief
            .parts
            .iter()
            .map(|p| &p.key)
            .eq(work.sections.iter().map(|p| &p.key))
        {
            return;
        }
        let answered = brief
            .waiting
            .as_ref()
            .is_some_and(|key| work.sections.iter().any(|part| part.key == *key));
        brief.parts = work.sections;
        if brief.current().is_none()
            && let Some(next) = brief.parts.first()
        {
            // The selected run was rejected. Discard only its pending autosave,
            // leaving edits to other sections in their active editor.
            let next = next.key.clone();
            self.pending = None;
            self.dirty = false;
            self.error = false;
            self.select_part(next, window, cx);
            return;
        }
        if answered {
            brief.waiting = None;
            brief.message = None;
            if brief.open && brief.panel == Panel::Chat {
                meeting::mark_read(&self.root, self.id, work.updated_at).log_err();
            }
        }
        brief.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    pub(super) fn ask_brief(&mut self, action: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.save(cx) {
            cx.notify();
            return;
        }
        let Some(brief) = &mut self.brief else { return };
        let steerable = brief.steerable();
        if brief.waiting.is_some() && steerable.is_none() {
            return;
        }
        let text = brief.input.read(cx).text(cx);
        let question = text.trim();
        if question.is_empty() {
            window.focus(&brief.input.focus_handle(cx), cx);
            return;
        }
        let action = action
            || [
                "draft a follow-up",
                "draft follow-up",
                "draft a follow up",
                "write a follow-up",
            ]
            .iter()
            .any(|prefix| question.to_ascii_lowercase().starts_with(prefix));
        let mode = if action { "action" } else { "question" };
        let key = format!("live:{mode}:{}", Uuid::new_v4());
        let answer = (|| -> Result<()> {
            let brain =
                crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned());
            let route = if let Some(path) = &brain {
                proactive::route(path)?
            } else if brief.task() {
                Some(
                    crate::avatar_projects::Projects::default()
                        .route(dot_work::root())
                        .0,
                )
            } else {
                None
            };
            anyhow::ensure!(
                route.as_ref() == Some(&self.root),
                "Switch back to this document’s Brain."
            );
            if let Some(task_id) = steerable {
                return dot_work::submit_for_brain(
                    &self.root,
                    DotMode::Codex,
                    DotCommand::Steer {
                        task_id,
                        instruction: question.to_owned(),
                    },
                    brain,
                );
            }
            let (goal, request) = if brief.task() {
                ("Continue this task. Use the current document, original request and prior replies. Treat them as reference only. Answer questions directly. For edits return a complete replacement, preserving the user's changes. Do not claim to open links or take actions without evidence.".into(), question.to_owned())
            } else if action {
                (
                    crate::codex_work::prompts::by_trigger(
                        brain.as_deref().context("Open the paired Brain first.")?,
                        "follow-up",
                    )?,
                    question.to_owned(),
                )
            } else {
                crate::codex_work::prompts::question(
                    brain.as_deref().context("Open the paired Brain first.")?,
                    question,
                )?
            };
            let context = brief.current().map(|part| {
                if brief.task() {
                    return format!(
                        "Current {} · {}\n{}",
                        part.kind(),
                        part.title,
                        part.body.chars().take(6000).collect::<String>()
                    );
                }
                format!(
                    "Meeting: {} · {}\nSelected item: {}\n{}",
                    brief.meeting.title,
                    brief.meeting.start,
                    part.title,
                    part.body.chars().take(6000).collect::<String>()
                )
            });
            dot_work::submit_for_brain(
                &self.root,
                DotMode::Codex,
                DotCommand::Start {
                    plan: brief.reviewer.map(|reviewer| Plan {
                        actions: false,
                        lead: Role::Meetings,
                        reviewer: Some(reviewer),
                    }),
                    worker_slot: None,
                    meeting: Some(brief.meeting.clone()),
                    prep_key: Some(key.clone()),
                    series_key: None,
                    note: context,
                    project_id: brief.project.clone(),
                    instruction: if brief.task() {
                        format!("{goal}\nRequest: {}", serde_json::to_string(&request)?)
                    } else {
                        format!(
                            "{goal}\n\nUse the meeting and preceding conversation as reference. Answer questions directly. For a request to revise, rewrite, shorten, expand, or reorganize the selected item, return the complete revised section so it can be applied. Preserve relevant user edits. Never send or post anything.\nRequest: {}",
                            serde_json::to_string(&request)?
                        )
                    },
                },
                brain,
            )
        })();
        match answer {
            Ok(()) => {
                brief
                    .input
                    .update(cx, |editor, cx| editor.set_text("", window, cx));
                if steerable.is_none() {
                    brief.waiting = Some(key);
                }
                brief.reviewer = None;
                brief.reviewers_open = false;
                brief.related = meeting::related(&self.root, &brief.meeting).unwrap_or_default();
                brief.message = None;
                brief.chat_scroll.scroll_to_bottom();
            }
            Err(error) => brief.message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn meeting_body(
        &self,
        brief: &Brief,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let meeting = &brief.meeting;
        let kind = brief.current().map_or("Meeting", Section::kind);
        let mut header =
            h_flex()
                .flex_none()
                .px_3()
                .py_2()
                .gap_2()
                .child(
                    icon(
                        "outline",
                        IconName::ListTree,
                        "Toggle contents",
                        brief.outline,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(b) = &mut this.brief {
                            b.outline = !b.outline;
                            if compact(window) {
                                b.auto_chat = false;
                                b.open = false;
                            }
                        }
                        this.refresh_tables(false, window, cx);
                        cx.notify();
                    })),
                )
                .child(
                    h_flex()
                        .id("result-grip")
                        .h(px(32.))
                        .flex_1()
                        .min_w_0()
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(MUTED))
                                .child(kind),
                        ),
                )
                .child(
                    icon(
                        "formatting",
                        IconName::Pencil,
                        "Formatting tools",
                        brief.formatting,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(b) = &mut this.brief {
                            b.formatting = !b.formatting;
                        }
                        cx.notify();
                    })),
                )
                .child(
                    icon(
                        "history",
                        IconName::HistoryRerun,
                        "Activity and versions",
                        brief.open && brief.panel == Panel::Activity,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_panel(Panel::Activity, window, cx)
                    })),
                )
                .child(
                    icon("more", IconName::Ellipsis, "More actions", brief.more).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(b) = &mut this.brief {
                                b.more = !b.more;
                            }
                            cx.notify();
                        }),
                    ),
                )
                .child(
                    h_flex()
                        .id("chat")
                        .debug_selector(|| "toggle-result-chat".into())
                        .px_3()
                        .py_1()
                        .gap_1()
                        .rounded_full()
                        .cursor_pointer()
                        .bg(rgb(if brief.open && brief.panel == Panel::Chat {
                            0xe1e7ff
                        } else {
                            TINT
                        }))
                        .hover(|s| s.bg(rgb(0xdce5fa)))
                        .tooltip(Tooltip::text(if brief.task() {
                            "Continue this task"
                        } else {
                            "Chat about this brief"
                        }))
                        .child(
                            Icon::new(IconName::Sparkle)
                                .color(ink(0x485caf))
                                .size(IconSize::Small),
                        )
                        .when(window.bounds().size.width > px(470.), |row| {
                            row.child(div().text_size(px(13.)).child(
                                if brief.open && brief.panel == Panel::Chat {
                                    "Hide chat"
                                } else {
                                    "Ask Brainz"
                                },
                            ))
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_panel(Panel::Chat, window, cx)
                        })),
                )
                .child(
                    icon("close", IconName::Close, "Close", false)
                        .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                );
        if brief.more {
            let mut extras = h_flex().justify_end().gap_2().flex_wrap().px_4().pb_1();
            if let Some(id) = meeting.capture {
                extras = extras.child(
                    Button::new("brief-transcript", "Transcript")
                        .label_size(LabelSize::Small)
                        .color(ink(MUTED))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let path = crate::github_sync::state(cx)
                                .and_then(|state| state.read(cx).repo().cloned())
                                .filter(|brain| {
                                    proactive::route(brain).ok().flatten().as_ref()
                                        == Some(&this.root)
                                })
                                .and_then(|brain| native_capture::meeting_transcript(&brain, id));
                            if let Some(path) = path {
                                cx.open_with_system(&path);
                            } else if let Some(brief) = &mut this.brief {
                                brief.message =
                                    Some("Transcript unavailable in this Brain.".into());
                                cx.notify();
                            }
                        })),
                );
            }
            if !brief.task() {
                extras = extras.child(
                    Button::new("brief-agent-prompts", "Brain prompts")
                        .label_size(LabelSize::Small)
                        .color(ink(MUTED))
                        .tooltip(Tooltip::text(
                            "Edit prompt files in the paired Brain. These may sync.",
                        ))
                        .on_click(move |_, _, cx| {
                            if let Some(brain) = crate::github_sync::state(cx)
                                .and_then(|state| state.read(cx).repo().cloned())
                                && let Ok(directory) = crate::codex_work::prompts::directory(&brain)
                            {
                                crate::reveal_in_finder(&directory, cx);
                            }
                        }),
                );
            }
            if brief
                .current()
                .is_some_and(|part| part.kind() != "Decision")
            {
                let source = brief.selected.clone();
                extras = extras.child(
                    Button::new("track-decision", "Track decision")
                        .label_size(LabelSize::Small)
                        .color(ink(0x3959ad))
                        .tooltip(Tooltip::text(
                            "Save this section as a local decision and review it in 30 days",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(brief) = &mut this.brief {
                                brief.more = false;
                            }
                            this.update_part(
                                format!("live:decision:{}", Uuid::new_v4()),
                                Change::TrackDecision {
                                    source: source.clone(),
                                    review_on: Local::now().date_naive()
                                        + chrono::Duration::days(30),
                                },
                                window,
                                cx,
                            );
                        })),
                );
            }
            extras = extras
                .when_some(codex_work::log_path(&self.root, self.id), |row, path| {
                    row.child(
                        icon("log", IconName::FileMarkdown, "Open local log", false)
                            .on_click(move |_, _, cx| cx.open_with_system(&path)),
                    )
                })
                .child(
                    icon(
                        "copy",
                        if self.copied {
                            IconName::Check
                        } else {
                            IconName::Copy
                        },
                        "Copy section as Markdown",
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(format!(
                            "{}{}",
                            this.brief.as_ref().map_or("", |b| b.prefix.as_str()),
                            this.editor.read(cx).text(cx)
                        )));
                        this.copied = true;
                        cx.notify();
                    })),
                )
                .child(
                    icon(
                        "pin",
                        if self.pinned {
                            IconName::Unpin
                        } else {
                            IconName::Pin
                        },
                        "Pin or unpin brief",
                        self.pinned,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.pinned = !this.pinned;
                        set_pinned(window, this.pinned);
                        cx.notify();
                    })),
                );
            header = header.flex_wrap().child(extras.w_full());
        }
        let mut body = h_flex().flex_1().min_h_0().items_start();
        if !brief.open || !compact(window) {
            let narrow = window.bounds().size.width < px(620.);
            let mut page = h_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .justify_center()
                .items_start()
                .px_4()
                .pt(px(if window.bounds().size.height < px(500.) {
                    6.
                } else {
                    32.
                }));
            if brief.outline {
                page = page.child(self.contents(brief, window, cx));
            }
            if !narrow || !brief.outline {
                page = page.child(self.document(brief, window, cx));
            }
            body = body.child(page);
        }
        if brief.open {
            body = body.child(
                v_flex()
                    .h_full()
                    .min_w_0()
                    .rounded(px(20.))
                    .bg(rgb(0xf7f9fc))
                    .mr_2()
                    .p_1()
                    .when(compact(window), |p| p.flex_1().ml_2())
                    .when(!compact(window), |p| {
                        p.flex_none().w(px(brief.sidebar_width(window)))
                    })
                    .child(match brief.panel {
                        Panel::Chat => self.chat(brief, window, cx),
                        Panel::Activity => self.activity(brief, cx),
                    }),
            );
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .font_family("Google Sans")
            .text_color(rgb(INK))
            .text_size(px(14.))
            .pb_2()
            .child(header)
            .when_some(brief.message.clone(), |row, msg| {
                row.child(div().px_3().text_color(rgb(0xab3340)).child(msg))
            })
            .child(body)
            .into_any_element()
    }

    fn contents(&self, brief: &Brief, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut nav = v_flex()
            .id("brief-contents")
            .h_full()
            .flex_none()
            .w(px(brief.contents_width(window)))
            .overflow_y_scroll()
            .pr_5()
            .pt_1()
            .child(
                div()
                    .mb_3()
                    .text_size(px(12.))
                    .text_color(rgb(0x828c99))
                    .child("Contents"),
            );
        let entry = |id: SharedString, label: String, active: bool| {
            div()
                .id(id)
                .cursor_pointer()
                .pl_3()
                .py_2()
                .border_l_1()
                .border_color(if active {
                    rgb(0x67778b).into()
                } else {
                    gpui::transparent_black()
                })
                .text_size(px(13.))
                .text_color(rgb(if active { INK } else { MUTED }))
                .hover(|s| s.text_color(rgb(INK)).bg(rgb(TINT)))
                .tooltip(Tooltip::text(label.clone()))
                .child(div().truncate().child(label))
        };
        let headings = outline(&self.last_text);
        let current = headings
            .iter()
            .rposition(|(at, _)| *at <= self.selection.start)
            .unwrap_or_default();
        for (i, (at, label)) in headings.iter().enumerate() {
            let at = *at;
            nav = nav.child(
                entry(format!("heading-{i}").into(), label.clone(), current == i).on_click(
                    cx.listener(move |this, _, window, cx| {
                        if window.bounds().size.width < px(620.)
                            && let Some(b) = &mut this.brief
                        {
                            b.outline = false;
                        }
                        this.editor.update(cx, |ed, cx| {
                            let pos = MultiBufferOffset(at);
                            ed.change_selections(Default::default(), window, cx, |s| {
                                s.select_ranges([pos..pos])
                            });
                            ed.request_autoscroll(editor::scroll::Autoscroll::top(), cx);
                        });
                        this.focus(window, cx);
                        cx.notify();
                    }),
                ),
            );
        }
        if !headings.is_empty() {
            nav = nav.child(div().my_3().w(px(64.)).h_px().bg(rgb(RULE)));
        }
        for kind in [
            "Task",
            "Pre-meeting brief",
            "Notes",
            "Q&A",
            "Follow-up",
            "Decision",
        ] {
            let items = brief
                .parts
                .iter()
                .filter(|p| p.kind() == kind)
                .collect::<Vec<_>>();
            if items.is_empty() && kind == "Notes" && !brief.task() {
                nav = nav.child(entry("add-notes".into(), "Notes".into(), false).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.update_part(
                            format!("live:notes:{}", Uuid::new_v4()),
                            Change::AddNotes,
                            window,
                            cx,
                        )
                    }),
                ));
            }
            for part in &items {
                let key = part.key.clone();
                let label = if items.len() > 1 {
                    format!("{kind} · {}", part.title)
                } else {
                    kind.to_owned()
                };
                let label = if part.done {
                    format!("✓ {label}")
                } else {
                    label
                };
                nav = nav.child(
                    entry(
                        format!("open-{key}").into(),
                        label,
                        headings.is_empty() && brief.selected == key,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_part(key.clone(), window, cx)
                    })),
                );
            }
        }
        nav.into_any_element()
    }

    fn document(&self, brief: &Brief, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let meeting = &brief.meeting;
        let width = brief.page_width(window);
        let size = if width < 420. {
            25.
        } else if width < 610. {
            31.
        } else {
            39.
        };
        let mut doc = v_flex().w(px(width)).min_w_0().h_full().child(
            div()
                .text_size(px(size))
                .line_height(gpui::relative(1.18))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .id("brief-title")
                .max_h(px(size * 2.4))
                .overflow_hidden()
                .tooltip(Tooltip::text(meeting.title.clone()))
                .child(meeting.title.clone()),
        );
        let date = meeting.start.format("%a, %b %-d · %-I:%M %p");
        let calendar = if brief.task() {
            self.project.clone()
        } else if meeting.calendar.is_empty() {
            date.to_string()
        } else {
            format!("{} · {date}", meeting.calendar)
        };
        let url = format!(
            "https://calendar.google.com/calendar/r/day/{}",
            meeting.start.format("%Y/%-m/%-d")
        );
        let scheduled = !brief.task()
            && (!meeting.calendar.is_empty()
                || (!meeting.key.starts_with("topic:") && Uuid::parse_str(&meeting.key).is_err()));
        if let Some(part) = brief.current() {
            let mut meta = h_flex()
                .gap_2()
                .mt_3()
                .mb_5()
                .flex_none()
                .text_size(px(13.))
                .text_color(rgb(MUTED))
                .child(self.face.portrait(None).render(26.))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .id("calendar")
                        .gap_1()
                        .when(scheduled, |row| {
                            row.cursor_pointer()
                                .hover(|s| s.text_color(rgb(0x3855ad)))
                                .tooltip(Tooltip::text("Open this day in Google Calendar"))
                                .on_click(move |_, _, cx| cx.open_url(&url))
                        })
                        .child(div().truncate().child(calendar)),
                );
            if part.kind() == "Follow-up" {
                let key = part.key.clone();
                let done = part.done;
                meta = meta.child(
                    Button::new("done", if done { "Reopen" } else { "Done" })
                        .color(ink(INK))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_part(key.clone(), Change::Done(!done), window, cx)
                        })),
                );
            }
            if part.kind() == "Task" {
                meta = meta.child(feedback_on_paper(&self.root, &self.rating_key, window, cx));
            } else if !matches!(part.kind(), "Notes" | "Decision")
                && !(brief.open && brief.panel == Panel::Chat && part.kind() != "Pre-meeting brief")
            {
                meta = meta.child(feedback_on_paper(&self.root, &part.key, window, cx));
            }
            doc = doc.child(meta);
            if let Some(day) = part.review_on {
                let key = part.key.clone();
                let done = part.done;
                let mut controls = h_flex().gap_1().flex_wrap().mb_2().child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(MUTED))
                        .child(if done {
                            "Reviewed".into()
                        } else {
                            format!("Review {}", day.format("%b %-d, %Y"))
                        }),
                );
                if let Some(source) = part
                    .decision_source
                    .clone()
                    .filter(|source| brief.parts.iter().any(|p| p.key == *source))
                {
                    controls = controls.child(
                        Button::new("decision-source", "Source")
                            .size(ButtonSize::Compact)
                            .color(ink(0x3959ad))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_part(source.clone(), window, cx)
                            })),
                    );
                }
                if !done {
                    for days in [7usize, 30, 90] {
                        let key = key.clone();
                        controls = controls.child(
                            Button::new(("review-after", days), format!("{days}d"))
                                .size(ButtonSize::Compact)
                                .color(ink(MUTED))
                                .tooltip(Tooltip::text(format!("Review in {days} days")))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.update_part(
                                        key.clone(),
                                        Change::ReviewOn(
                                            Local::now().date_naive()
                                                + chrono::Duration::days(days as i64),
                                        ),
                                        window,
                                        cx,
                                    )
                                })),
                        );
                    }
                }
                doc = doc.child(
                    controls.child(
                        Button::new("reviewed", if done { "Reopen" } else { "Mark reviewed" })
                            .color(ink(0x3959ad))
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.update_part(key.clone(), Change::Done(!done), window, cx)
                            })),
                    ),
                );
            }
            if matches!(part.kind(), "Q&A" | "Follow-up") {
                doc = doc.child(
                    div()
                        .pb_3()
                        .text_size(px(19.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(part.title.clone()),
                );
            }
        }
        if let Some(s) = brief
            .current()
            .and_then(|p| p.suggestion.as_ref())
            .filter(|_| self.original == self.last_text)
        {
            doc = doc.child(self.suggestion_view(s, cx));
        }
        doc.child(div().flex_1().min_h_0().child(self.editor.clone()))
            .when(
                brief.formatting || !self.selection.is_empty() || self.insert.is_some(),
                |doc| doc.child(self.format_bar(cx)),
            )
            .into_any_element()
    }
    fn chat(&self, brief: &Brief, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut thread = v_flex()
            .id("conversation")
            .debug_selector(|| "result-conversation".into())
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_5()
            .overflow_y_scroll()
            .track_scroll(&brief.chat_scroll);
        let mut empty = true;
        for (i, part) in brief
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| matches!(p.kind(), "Q&A" | "Follow-up"))
        {
            empty = false;
            let key = part.key.clone();
            let mut actions =
                h_flex().gap_1().child(
                    icon(
                        ("open", i),
                        IconName::ArrowUpRight,
                        "Open in document",
                        false,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_part(key.clone(), window, cx)
                    })),
                );
            if brief.selected != part.key {
                for (append, glyph, label) in [
                    (true, IconName::Plus, "Append to current section"),
                    (
                        false,
                        IconName::Pencil,
                        "Replace current section and keep its previous version",
                    ),
                ] {
                    let key = brief.selected.clone();
                    let text = part.body.clone();
                    actions = actions.child(
                        icon(
                            (if append { "append" } else { "replace" }, i),
                            glyph,
                            label,
                            false,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.update_part(
                                    key.clone(),
                                    if append {
                                        Change::Append(text.clone())
                                    } else {
                                        Change::Replace(text.clone())
                                    },
                                    window,
                                    cx,
                                )
                            },
                        )),
                    );
                }
            }
            thread = thread.child(
                v_flex()
                    .flex_none()
                    .gap_2()
                    .child(
                        h_flex().justify_end().pl_4().child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(16.))
                                .bg(rgb(0xe7edf6))
                                .child(part.title.clone()),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(author(&part.author).to_owned()),
                    )
                    .child(
                        div()
                            .line_height(gpui::relative(1.5))
                            .child(part.body.clone()),
                    )
                    .when(
                        part.suggestion.is_some() && brief.selected != part.key,
                        |row| {
                            let key = part.key.clone();
                            row.child(
                                Button::new(("review", i), "View suggestion")
                                    .color(ink(0x3959ad))
                                    .size(ButtonSize::Compact)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.select_part(key.clone(), window, cx)
                                    })),
                            )
                        },
                    )
                    .child(
                        actions
                            .child(div().flex_1())
                            .child(feedback_on_paper(&self.root, &part.key, window, cx)),
                    ),
            );
        }
        if empty && brief.waiting.is_none() {
            thread = thread
                .justify_center()
                .items_center()
                .child(worker_faces::FACES[4].portrait(None).render(48.))
                .child(div().text_size(px(17.)).child(if brief.task() {
                    "What would you change?"
                } else {
                    "What’s on your mind?"
                }));
        }
        if let Some(key) = &brief.waiting {
            if let Some(job) = brief.related.iter().find(|job| job.key == *key) {
                thread = thread
                    .child(
                        div()
                            .rounded_xl()
                            .p_2()
                            .bg(rgb(0xe7edf6))
                            .child(job.title.clone()),
                    )
                    .child(div().text_color(rgb(MUTED)).child(job.detail.clone()));
                if job.approval {
                    thread = thread.child(
                        div()
                            .text_color(rgb(0x3959ad))
                            .child("Review this request in the avatar under Needs you."),
                    );
                }
            } else {
                thread = thread.child("Thinking…");
            }
        }
        let mut composer = v_flex()
            .flex_none()
            .m_2()
            .p_2()
            .gap_2()
            .rounded(px(20.))
            .bg(gpui::white())
            .border_1()
            .border_color(rgb(0xdbe1e9));
        if brief.reviewers_open {
            let mut prompts = h_flex().gap_1().flex_wrap();
            for (name, prompt) in [
                (
                    "Evidence",
                    "Separate observations, assumptions and conflicting evidence. Cite each source, show gaps and propose the smallest useful test.",
                ),
                (
                    "Ideas",
                    "Suggest three materially different ways to solve the problem, including a no-build option. Identify the riskiest assumption and cheapest test for each.",
                ),
                (
                    "Roadmap",
                    "Compare the options under the same capacity constraint. Show who benefits, dependencies, what we would delay and what evidence could reverse the order.",
                ),
                (
                    "Experiment",
                    "Design a falsifiable experiment. Specify the cohort, baseline, metric, guardrail, decision threshold and review window. Flag unknowns.",
                ),
                (
                    "Outcome",
                    "Compare the observed outcome with the original hypothesis and guardrails. Preserve evidence and uncertainty. Recommend continue, change, or stop and explain what would change that decision.",
                ),
            ] {
                prompts = prompts.child(
                    Button::new(name, name)
                        .size(ButtonSize::Compact)
                        .color(ink(0x3959ad))
                        .tooltip(Tooltip::text(prompt))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(brief) = &mut this.brief {
                                brief.input.update(cx, |input, cx| {
                                    let previous = input.text(cx);
                                    let next = if previous.trim().is_empty() {
                                        prompt.to_owned()
                                    } else {
                                        format!("{previous}\n{prompt}")
                                    };
                                    input.set_text(next, window, cx);
                                });
                                brief.reviewers_open = false;
                                window.focus(&brief.input.focus_handle(cx), cx);
                                cx.notify();
                            }
                        })),
                );
            }
            composer = composer.child(prompts);
            let mut options = h_flex().gap_1().flex_wrap();
            for (role, label) in [
                (None, "Solo"),
                (Some(Role::Strategy), "Assumptions"),
                (Some(Role::Coding), "Technical risks"),
            ] {
                options = options.child(
                    Button::new(label, label)
                        .color(ink(if role == brief.reviewer {
                            0x3959ad
                        } else {
                            MUTED
                        }))
                        .size(ButtonSize::Compact)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(b) = &mut this.brief {
                                b.reviewer = role;
                                b.reviewers_open = false;
                                window.focus(&b.input.focus_handle(cx), cx);
                            }
                            cx.notify();
                        })),
                );
            }
            composer = composer
                .child(
                    div()
                        .text_size(px(12.))
                        .px_2()
                        .text_color(rgb(MUTED))
                        .child("If needed, a second run checks one passage against your request."),
                )
                .child(options);
        }
        if let Some(role) = brief.reviewer {
            composer = composer.child(
                div()
                    .pl_2()
                    .text_color(rgb(0x3959ad))
                    .text_size(px(12.))
                    .child(role.check().unwrap_or_default()),
            );
        }
        composer = composer.child(
            h_flex()
                .gap_1()
                .child(
                    icon(
                        "reviewers",
                        IconName::Plus,
                        "Product prompts and specialist review",
                        brief.reviewer.is_some(),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(b) = &mut this.brief {
                            b.reviewers_open = !b.reviewers_open;
                        }
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .debug_selector(|| "result-input".into())
                        .flex_1()
                        .min_w_0()
                        .child(brief.input.clone()),
                )
                .child(
                    h_flex()
                        .id("ask")
                        .size(px(32.))
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(
                            if brief.waiting.is_some() && brief.steerable().is_none() {
                                0x97a5ba
                            } else {
                                INK
                            },
                        ))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0x445990)))
                        .tooltip(Tooltip::text("Send  ↵"))
                        .child(
                            Icon::new(IconName::ArrowUp)
                                .color(ink(0xffffff))
                                .size(IconSize::Small),
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.ask_brief(false, window, cx)),
                        ),
                ),
        );
        v_flex()
            .min_h_0()
            .flex_1()
            .child(thread)
            .child(composer)
            .into_any_element()
    }
    fn activity(&self, brief: &Brief, cx: &mut Context<Self>) -> AnyElement {
        let border = rgb(RULE);
        let mut list = v_flex()
            .id("activity-log")
            .min_h_0()
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .gap_3();
        for job in &brief.related {
            list = list.child(
                v_flex()
                    .gap_1()
                    .flex_none()
                    .child(
                        Label::new(job.status.label())
                            .color(ink(0x3959ad))
                            .size(LabelSize::Small),
                    )
                    .child(Label::new(job.title.clone()).color(ink(INK)).line_clamp(3))
                    .child(
                        Label::new(job.detail.clone())
                            .color(ink(MUTED))
                            .line_clamp(3),
                    ),
            );
        }
        let mut items = brief.parts.iter().enumerate().collect::<Vec<_>>();
        items.sort_by_key(|(_, p)| std::cmp::Reverse(p.at));
        for (i, part) in items {
            let key = part.key.clone();
            let mut row = v_flex()
                .flex_none()
                .gap_1()
                .border_b_1()
                .border_color(border)
                .pb_2()
                .child(
                    h_flex()
                        .justify_between()
                        .child(
                            Label::new(part.kind())
                                .color(ink(0x3959ad))
                                .size(LabelSize::Small),
                        )
                        .child(
                            Button::new(("jump", i), "Open")
                                .color(ink(INK))
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_part(key.clone(), window, cx)
                                })),
                        ),
                )
                .child(Label::new(part.title.clone()).color(ink(INK)).line_clamp(3))
                .child(
                    Label::new(format!("{}  {}", author(&part.author), stamp(part.at)))
                        .size(LabelSize::Small)
                        .color(ink(MUTED)),
                );
            for (j, version) in part.history.iter().enumerate().rev() {
                let key = part.key.clone();
                let preview = brief
                    .preview
                    .as_ref()
                    .is_some_and(|(id, index)| id == &key && *index == j);
                let title = format!(
                    "{} · {}  {}",
                    if j == 0 {
                        "Original".to_string()
                    } else {
                        format!("v{}", j + 1)
                    },
                    author(&version.author),
                    stamp(version.at)
                );
                row = row.child(
                    Button::new(SharedString::from(format!("version-{i}-{j}")), title)
                        .color(ink(INK))
                        .size(ButtonSize::Compact)
                        .label_size(LabelSize::Small)
                        .toggle_state(preview)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(brief) = &mut this.brief {
                                brief.preview = (!preview).then(|| (key.clone(), j));
                                cx.notify();
                            }
                        })),
                );
                if preview {
                    let key = part.key.clone();
                    row = row
                        .child(
                            div().p_2().rounded_md().bg(gpui::white()).child(
                                Label::new(if version.body.is_empty() {
                                    "Empty note".into()
                                } else {
                                    version.body.clone()
                                })
                                .size(LabelSize::Small)
                                .color(ink(INK)),
                            ),
                        )
                        .child(
                            Button::new(("restore", i), "Restore this version")
                                .color(ink(INK))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.update_part(key.clone(), Change::Restore(j), window, cx)
                                })),
                        );
                }
            }
            list = list.child(row);
        }
        list.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn outline_uses_source_byte_offsets_and_skips_canvas_code() {
        let text = "🥁\n## Goals\n```flow\n# Hidden\n```\n**Next**";
        assert_eq!(
            outline(text),
            vec![
                (text.find("##").unwrap(), "Goals".into()),
                (text.find("**").unwrap(), "Next".into())
            ]
        );
    }

    #[test]
    fn repeated_title_is_promoted_without_changing_the_saved_markdown() {
        let part = Section {
            key: "live:prep:1".into(),
            body: "# Design — Review\r\n\r\nDiscuss".into(),
            ..Default::default()
        };
        let prefix = title_prefix(&part, "Design - Review");
        assert_eq!(format!("{prefix}Discuss"), part.body);
        assert!(title_prefix(&part, "Other").is_empty());
    }
}
