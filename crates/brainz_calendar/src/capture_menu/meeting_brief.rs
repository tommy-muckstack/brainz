use super::*;
use crate::dot_work::{MeetingRef, Section};
use codex_work::meeting::{self, Change, Related};
use gpui::ScrollHandle;
use ui::Tooltip;

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Chat,
    Activity,
}

pub(super) struct Brief {
    meeting: MeetingRef,
    parts: Vec<Section>,
    selected: String,
    pub(super) input: Entity<Editor>,
    pub(super) open: bool,
    panel: Panel,
    waiting: Option<String>,
    related: Vec<Related>,
    message: Option<String>,
    chat_scroll: ScrollHandle,
    preview: Option<(String, usize)>,
    project: Option<String>,
}

impl Brief {
    pub(super) fn new(root: &Path, work: &Work, window: &mut Window, cx: &mut App) -> Option<Self> {
        let mut meeting = work.meeting.clone()?;
        if meeting.calendar.is_empty()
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
            .find(|part| part.kind() == "Pre-meeting brief")
            .or_else(|| work.sections.iter().find(|part| part.kind() == "Notes"))
            .or_else(|| work.sections.last())?
            .key
            .clone();
        let input = cx.new(|cx| {
            let mut editor = Editor::auto_height(1, 4, window, cx);
            editor.set_placeholder_text("Ask to revise this section…", window, cx);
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
            parts: work.sections.clone(),
            input,
            open: !compact(window),
            panel: Panel::Chat,
            waiting,
            related,
            message: None,
            chat_scroll,
            preview: None,
            project: work.project_id.clone(),
        })
    }
    pub(super) fn sidebar_width(&self, window: &Window) -> f32 {
        if self.open && !compact(window) {
            (f32::from(window.bounds().size.width) * 0.355).clamp(304., 406.)
        } else {
            0.
        }
    }
    fn contents_width(&self, window: &Window) -> f32 {
        (f32::from(window.bounds().size.width) * 0.205).clamp(176., 220.)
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
        self.apply(root, id, &self.selected.clone(), Change::Type(text))
    }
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
    pub(super) fn toggle_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(brief) = &mut self.brief {
            brief.open = !brief.open;
            if brief.open && brief.panel == Panel::Chat {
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

    fn select_part(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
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
        brief.selected = key;
        brief.preview = None;
        if compact(window) {
            brief.open = false;
        }
        self.pending = None;
        self.insert = None;
        self.selection = 0..0;
        self.original = part.body.clone();
        self.last_text = part.body.clone();
        self.editor = note_editor(&part.body, false, window, cx);
        self.source = note_editor(&part.body, true, window, cx);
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
        let Ok(work) = codex_work::ready_result(&self.root, self.id) else {
            return;
        };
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
        if brief.waiting.is_some() {
            return;
        }
        let text = brief.input.read(cx).text(cx);
        let question = text.trim();
        if question.is_empty() {
            window.focus(&brief.input.focus_handle(cx), cx);
            return;
        }
        let mode = if action { "action" } else { "question" };
        let key = format!("live:{mode}:{}", Uuid::new_v4());
        let answer = (|| -> Result<()> {
            let brain = crate::github_sync::state(cx)
                .and_then(|state| state.read(cx).repo().cloned())
                .context("Open the paired Brain first.")?;
            anyhow::ensure!(
                proactive::route(&brain)?.as_deref() == Some(self.root.as_path()),
                "Switch back to this brief’s Brain."
            );
            let (goal, request) = if action {
                (
                    crate::codex_work::prompts::by_trigger(&brain, "follow-up")?,
                    question.to_owned(),
                )
            } else {
                crate::codex_work::prompts::question(&brain, question)?
            };
            let context = brief.current().map(|part| {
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
                    worker_slot: None,
                    meeting: Some(brief.meeting.clone()),
                    prep_key: Some(key.clone()),
                    series_key: None,
                    note: context,
                    project_id: brief.project.clone(),
                    instruction: format!(
                        "{goal}\n\nUse the meeting and preceding conversation as reference. Answer questions directly. For a request to revise, rewrite, shorten, expand, or reorganize the selected item, return the complete revised section so it can be applied. Preserve relevant user edits. Never send or post anything.\nRequest: {}",
                        serde_json::to_string(&request)?
                    ),
                },
                Some(brain),
            )
        })();
        match answer {
            Ok(()) => {
                brief
                    .input
                    .update(cx, |editor, cx| editor.set_text("", window, cx));
                brief.waiting = Some(key);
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
        let mut calendar = meeting.start.format("%a, %b %-d · %-I:%M %p").to_string();
        if !meeting.calendar.is_empty() {
            calendar = format!("{} · {calendar}", meeting.calendar);
        }
        let day = meeting.start.format("%Y/%-m/%-d");
        let url = format!("https://calendar.google.com/calendar/r/day/{day}");
        let border = cx.theme().colors().border;
        let mut header = h_flex()
            .px_3()
            .py_1()
            .gap_1()
            .border_b_1()
            .border_color(border);
        if !meeting.calendar.is_empty()
            || (!meeting.key.starts_with("topic:") && Uuid::parse_str(&meeting.key).is_err())
        {
            header = header.child(
                Button::new("brief-calendar", calendar)
                    .start_icon(Icon::new(IconName::BrainzCalendar).size(IconSize::Small))
                    .label_size(LabelSize::Small)
                    .tooltip(Tooltip::text("Open this day in Google Calendar"))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        } else {
            header = header.child(
                Label::new(format!("Conversation · {calendar}"))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        }
        if let Some(id) = meeting.capture {
            header = header.child(
                Button::new("brief-transcript", "Transcript")
                    .label_size(LabelSize::Small)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let path = crate::github_sync::state(cx)
                            .and_then(|state| state.read(cx).repo().cloned())
                            .filter(|brain| {
                                proactive::route(brain).ok().flatten().as_ref() == Some(&this.root)
                            })
                            .and_then(|brain| native_capture::meeting_transcript(&brain, id));
                        if let Some(path) = path {
                            cx.open_with_system(&path);
                        } else if let Some(brief) = &mut this.brief {
                            brief.message = Some("Transcript unavailable in this Brain.".into());
                            cx.notify();
                        }
                    })),
            );
        }
        header = header.child(
            Button::new("brief-agent-prompts", "Prompts")
                .label_size(LabelSize::Small)
                .tooltip(Tooltip::text(
                    "Edit this Brain’s agent prompt Markdown files",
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
        let mut body = h_flex().flex_1().min_h_0().items_start();
        if brief.open && !compact(window) {
            body = body.child(self.contents(brief, window, cx));
        }
        if !brief.open || !compact(window) {
            body = body.child(self.document(brief, window, cx));
        }
        if brief.open {
            let mut panel = v_flex()
                .h_full()
                .min_w_0()
                .border_l_1()
                .border_color(border)
                .bg(cx.theme().colors().surface_background)
                .when(compact(window), |row| row.flex_1())
                .when(!compact(window), |row| {
                    row.flex_none().w(px(brief.sidebar_width(window)))
                });
            let mut tabs = h_flex().gap_1().p_2().border_b_1().border_color(border);
            for (mode, name) in [(Panel::Chat, "Chat"), (Panel::Activity, "Activity")] {
                tabs = tabs.child(
                    Button::new(name, name)
                        .toggle_state(brief.panel == mode)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(brief) = &mut this.brief {
                                brief.panel = mode;
                                if mode == Panel::Chat {
                                    window.focus(&brief.input.focus_handle(cx), cx);
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            if compact(window) {
                tabs = tabs.child(div().flex_1()).child(
                    Button::new("back-to-brief", "Back to brief")
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_chat(window, cx))),
                );
            }
            panel = panel.child(tabs).child(match brief.panel {
                Panel::Chat => self.chat(brief, window, cx),
                Panel::Activity => self.activity(brief, cx),
            });
            body = body.child(panel);
        }
        v_flex()
            .flex_1()
            .min_h_0()
            .child(header)
            .when_some(brief.message.clone(), |row, msg| {
                row.child(
                    div()
                        .px_3()
                        .child(Label::new(msg).color(Color::Error).line_clamp(3)),
                )
            })
            .child(body)
            .into_any_element()
    }

    fn contents(&self, brief: &Brief, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let mut contents = v_flex()
            .id("brief-contents")
            .h_full()
            .min_h_0()
            .flex_none()
            .w(px(brief.contents_width(window)))
            .gap_2()
            .overflow_y_scroll()
            .px_3()
            .py_3()
            .border_r_1()
            .border_color(cx.theme().colors().border_variant)
            .bg(cx.theme().colors().surface_background)
            .child(
                Label::new("CONTENTS")
                    .size(LabelSize::XSmall)
                    .color(Color::Muted),
            );
        let mut previous = "";
        for (index, part) in brief.parts.iter().enumerate() {
            if part.kind() != previous {
                contents = contents.child(
                    Label::new(part.kind().to_uppercase())
                        .mt_2()
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                );
                previous = part.kind();
            }
            let key = part.key.clone();
            contents = contents.child(
                Button::new(("brief-content", index), part.title.clone())
                    .size(ButtonSize::Compact)
                    .label_size(LabelSize::Small)
                    .toggle_state(part.key == brief.selected)
                    .tooltip(Tooltip::text(part.title.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_part(key.clone(), window, cx)
                    })),
            );
        }
        contents.into_any_element()
    }

    fn document(&self, brief: &Brief, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().colors().border;
        let current = brief.current().map(Section::kind);
        let mut tabs = h_flex().p_2().gap_1().border_b_1().border_color(border);
        for (kind, name) in [
            ("Pre-meeting brief", "Pre-meeting"),
            ("Notes", "Notes"),
            ("Follow-up", "Follow-ups"),
        ] {
            let mut items = brief.parts.iter().filter(|p| p.kind() == kind);
            let key = items.next().map(|p| p.key.clone());
            if key.is_none() && kind != "Notes" {
                continue;
            }
            let count = items.count() + usize::from(key.is_some());
            let label = if kind == "Follow-up" {
                format!("{name}  {count}")
            } else {
                name.to_string()
            };
            tabs = tabs.child(
                Button::new(kind, label)
                    .toggle_state(current == Some(kind))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(key) = key.as_ref() {
                            this.select_part(key.clone(), window, cx);
                        } else {
                            this.update_part(
                                format!("live:notes:{}", Uuid::new_v4()),
                                Change::AddNotes,
                                window,
                                cx,
                            );
                        }
                    })),
            );
        }
        let mut doc = v_flex().flex_1().min_w_0().h_full().child(tabs);
        if let Some(part) = brief.current() {
            let mut info = h_flex().px_3().py_1().gap_1();
            let items = brief
                .parts
                .iter()
                .filter(|p| p.kind() == part.kind())
                .collect::<Vec<_>>();
            if items.len() > 1 {
                let mut choices = h_flex()
                    .gap_1()
                    .flex_1()
                    .min_w_0()
                    .id("item-index")
                    .overflow_x_scroll();
                for (i, item) in items.into_iter().enumerate() {
                    let key = item.key.clone();
                    let label = format!("{}{}", if item.done { "✓ " } else { "" }, i + 1);
                    choices = choices.child(
                        Button::new(("part", i), label)
                            .size(ButtonSize::Compact)
                            .tooltip(Tooltip::text(item.title.clone()))
                            .toggle_state(item.key == brief.selected)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_part(key.clone(), window, cx)
                            })),
                    );
                }
                doc = doc.child(h_flex().px_3().pt_1().child(choices));
            }
            let label = if part.kind() == "Pre-meeting brief" || part.kind() == "Notes" {
                format!("{}   {}", author(&part.author), stamp(part.at))
            } else {
                part.title.clone()
            };
            info = info.child(
                div().min_w_0().flex_1().child(
                    Label::new(label)
                        .color(Color::Muted)
                        .size(LabelSize::Small)
                        .truncate(),
                ),
            );
            if part.kind() == "Follow-up" {
                let done = part.done;
                let key = part.key.clone();
                info = info.child(
                    Button::new("complete-follow-up", if done { "Reopen" } else { "Done" })
                        .size(ButtonSize::Compact)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_part(key.clone(), Change::Done(!done), window, cx)
                        })),
                );
            }
            if part.kind() != "Notes"
                && !(brief.open && brief.panel == Panel::Chat && part.kind() != "Pre-meeting brief")
            {
                info = info.child(feedback(&self.root, &part.key, window, cx));
            }
            doc = doc.child(info);
        }
        doc.child(
            div()
                .flex_1()
                .min_h_0()
                .px_3()
                .py_2()
                .child(self.editor.clone()),
        )
        .child(self.format_bar(cx))
        .into_any_element()
    }

    fn chat(&self, brief: &Brief, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().colors().border;
        let background = cx.theme().colors().editor_background;
        let mut thread = v_flex()
            .id("conversation")
            .flex_1()
            .min_h_0()
            .p_3()
            .gap_4()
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
                h_flex().gap_1().flex_wrap().child(
                    Button::new(
                        ("open", i),
                        if part.kind() == "Follow-up" {
                            "Open draft"
                        } else {
                            "Open answer"
                        },
                    )
                    .size(ButtonSize::Compact)
                    .label_size(LabelSize::Small)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_part(key.clone(), window, cx)
                    })),
                );
            if brief.selected != part.key {
                let selected = brief.selected.clone();
                let text = part.body.clone();
                actions = actions.child(
                    Button::new(("apply", i), "Apply to selected section")
                        .size(ButtonSize::Compact)
                        .label_size(LabelSize::Small)
                        .tooltip(Tooltip::text(
                            "Replace the selected section with this chat revision and keep its previous version",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_part(
                                selected.clone(),
                                Change::Replace(text.clone()),
                                window,
                                cx,
                            )
                        })),
                );
                let selected = brief.selected.clone();
                let text = part.body.clone();
                actions = actions.child(
                    Button::new(("append", i), "Append to selected section")
                        .size(ButtonSize::Compact)
                        .label_size(LabelSize::Small)
                        .tooltip(Tooltip::text(
                            "Add this chat reply to the end of the selected section",
                        ))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.update_part(
                                selected.clone(),
                                Change::Append(text.clone()),
                                window,
                                cx,
                            )
                        })),
                );
            }
            thread = thread.child(
                v_flex()
                    .flex_none()
                    .gap_2()
                    .child(
                        div()
                            .ml_5()
                            .p_2()
                            .rounded_lg()
                            .bg(background)
                            .child(Label::new(part.title.clone())),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Label::new(if part.kind() == "Follow-up" {
                                    "Follow-up"
                                } else {
                                    "Brainz"
                                })
                                .color(Color::Accent)
                                .size(LabelSize::Small),
                            )
                            .child(
                                div().flex_1().min_w_0().child(
                                    Label::new(stamp(part.at))
                                        .color(Color::Muted)
                                        .size(LabelSize::XSmall)
                                        .truncate(),
                                ),
                            )
                            .child(feedback(&self.root, &part.key, window, cx)),
                    )
                    .child(Label::new(part.body.clone()).line_clamp(10))
                    .child(actions),
            );
        }
        if empty && brief.waiting.is_none() {
            thread = thread.child(Label::new("Ask about this meeting").color(Color::Muted));
            for (i, prompt) in [
                "What questions are still open?",
                "Summarize the decisions and owners.",
                "Draft a follow-up for attendees.",
            ]
            .into_iter()
            .enumerate()
            {
                thread = thread.child(
                    div()
                        .id(("prompt", i))
                        .p_2()
                        .rounded_md()
                        .border_1()
                        .border_color(border)
                        .cursor_pointer()
                        .hover(|row| row.bg(background))
                        .child(Label::new(prompt).size(LabelSize::Small))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let Some(brief) = &this.brief {
                                brief
                                    .input
                                    .update(cx, |input, cx| input.set_text(prompt, window, cx));
                                window.focus(&brief.input.focus_handle(cx), cx);
                            }
                        })),
                );
            }
        }
        if let Some(key) = &brief.waiting {
            if let Some(job) = brief.related.iter().find(|job| job.key == *key) {
                thread = thread.child(Label::new(job.title.clone())).child(
                    Label::new(format!("{} · {}", job.status.label(), job.detail))
                        .color(Color::Muted),
                );
            } else {
                thread = thread.child(Label::new("Working…").color(Color::Muted));
            }
        }
        let target = brief
            .current()
            .map(|part| part.title.as_str())
            .unwrap_or("Meeting");
        let composer =
            v_flex()
                .flex_none()
                .m_2()
                .p_2()
                .rounded_lg()
                .gap_2()
                .border_1()
                .border_color(border)
                .bg(background)
                .child(
                    Label::new(format!("Chat edits · {target}"))
                        .size(LabelSize::XSmall)
                        .color(Color::Muted),
                )
                .child(brief.input.clone())
                .child(
                    h_flex()
                        .gap_1()
                        .justify_between()
                        .child(
                            Button::new("draft", "Draft follow-up")
                                .label_size(LabelSize::Small)
                                .disabled(brief.waiting.is_some())
                                .tooltip(Tooltip::text("Create a private draft in Follow-ups"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.ask_brief(true, window, cx)
                                })),
                        )
                        .child(
                            Button::new("ask", "Ask ↵")
                                .style(ButtonStyle::Filled)
                                .disabled(brief.waiting.is_some())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.ask_brief(false, window, cx)
                                })),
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
        let border = cx.theme().colors().border;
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
                            .color(Color::Accent)
                            .size(LabelSize::Small),
                    )
                    .child(Label::new(job.title.clone()).line_clamp(3))
                    .child(
                        Label::new(job.detail.clone())
                            .color(Color::Muted)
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
                                .color(Color::Accent)
                                .size(LabelSize::Small),
                        )
                        .child(
                            Button::new(("jump", i), "Open")
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_part(key.clone(), window, cx)
                                })),
                        ),
                )
                .child(Label::new(part.title.clone()).line_clamp(3))
                .child(
                    Label::new(format!("{}  {}", author(&part.author), stamp(part.at)))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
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
                            div()
                                .p_2()
                                .rounded_md()
                                .bg(cx.theme().colors().editor_background)
                                .child(
                                    Label::new(if version.body.is_empty() {
                                        "Empty note".into()
                                    } else {
                                        version.body.clone()
                                    })
                                    .size(LabelSize::Small),
                                ),
                        )
                        .child(
                            Button::new(("restore", i), "Restore this version").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.update_part(key.clone(), Change::Restore(j), window, cx)
                                }),
                            ),
                        );
                }
            }
            list = list.child(row);
        }
        list.into_any_element()
    }
}
