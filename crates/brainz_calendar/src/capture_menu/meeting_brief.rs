use super::*;
use crate::dot_work::{MeetingRef, Section};

pub(super) struct Brief {
    meeting: MeetingRef,
    parts: Vec<Section>,
    selected: String,
    pub(super) input: Entity<Editor>,
    waiting: Option<String>,
    message: Option<String>,
}

impl Brief {
    pub(super) fn new(work: &Work, window: &mut Window, cx: &mut App) -> Option<Self> {
        let meeting = work.meeting.clone()?;
        let selected = work.sections.last()?.key.clone();
        let input = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Ask about this meeting or describe a change…", window, cx);
            editor
        });
        Some(Self {
            meeting,
            parts: work.sections.clone(),
            selected,
            input,
            waiting: None,
            message: None,
        })
    }
    pub(super) fn current(&self) -> Option<&Section> {
        self.parts.iter().find(|part| part.key == self.selected)
    }
    pub(super) fn save(&mut self, root: &Path, id: Uuid, text: String) -> Result<()> {
        codex_work::meeting::edit(root, id, &self.selected, Some(text.clone()), None)?;
        if let Some(part) = self.parts.iter_mut().find(|part| part.key == self.selected) {
            part.body = text;
        }
        Ok(())
    }
}

impl ResultNote {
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
        if let Some(key) = brief.waiting.as_ref()
            && !work.sections.iter().any(|part| &part.key == key)
            && let Some(message) = codex_work::meeting::problem(&self.root, key)
        {
            brief.message = Some(message);
            brief.waiting = None;
            cx.notify();
        }
        if work.sections.len() == brief.parts.len() {
            return;
        }
        brief.parts = work.sections;
        if let Some(key) = brief.waiting.clone()
            && brief.parts.iter().any(|part| part.key == key)
        {
            brief.waiting = None;
            brief.message = None;
            if !self.dirty && !self.editor.focus_handle(cx).is_focused(window) {
                self.select_part(key, window, cx);
            }
        }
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
            let goal = if action {
                "Produce the actual requested follow-up as a ready-to-use private draft."
            } else {
                "Answer the question or return the complete revised version of the selected item, preserving the user's edits."
            };
            let context = brief.current().map(|part| {
                format!(
                    "Selected item: {}\n{}",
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
                    project_id: None,
                    instruction: format!(
                        "{goal} Use the meeting as reference. Never send or post anything.\nRequest: {question:?}"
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
                brief.message = Some("Working…".into());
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
        let colors = cx.theme().colors();
        let (border, surface, active, hover) = (
            colors.border_variant,
            colors.elevated_surface_background,
            colors.element_selected,
            colors.element_hover,
        );
        let mut index = v_flex()
            .id("brief-index")
            .w(px(184.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .bg(surface)
            .border_r_1()
            .border_color(border)
            .p_2()
            .gap_1();
        for kind in ["Pre-meeting brief", "Notes", "Q&A", "Follow-up"] {
            let mut parts = brief
                .parts
                .iter()
                .filter(|part| part.kind() == kind)
                .peekable();
            if parts.peek().is_none() {
                continue;
            }
            index = index.child(
                div().px_1().pt_2().child(
                    Label::new(if kind == "Follow-up" {
                        "Follow-ups"
                    } else {
                        kind
                    })
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                ),
            );
            for part in parts {
                let key = part.key.clone();
                let selected = key == brief.selected;
                index = index.child(
                    div()
                        .id(SharedString::from(key.clone()))
                        .flex_none()
                        .rounded_md()
                        .p_2()
                        .cursor_pointer()
                        .when(selected, |row| row.bg(active))
                        .hover(|row| row.bg(hover))
                        .child(
                            Label::new(format!(
                                "{}{}",
                                if part.done { "✓ " } else { "" },
                                part.title
                            ))
                            .size(LabelSize::Small)
                            .line_clamp(3),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_part(key.clone(), window, cx)
                        })),
                );
            }
        }
        let mut detail = v_flex().flex_1().min_w_0().h_full();
        if let Some(part) = brief.current() {
            let done = part.done;
            detail = detail.child(
                h_flex()
                    .px_3()
                    .py_1()
                    .gap_1()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(Label::new(part.title.clone()).line_clamp(2)),
                    )
                    .when(part.kind() != "Notes", |row| {
                        row.child(feedback(&self.root, &part.key, window, cx))
                    })
                    .when(part.kind() == "Follow-up", |row| {
                        row.child(
                            Button::new("complete-follow-up", if done { "Reopen" } else { "Done" })
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !this.save(cx) {
                                        cx.notify();
                                        return;
                                    }
                                    if let Some(brief) = &mut this.brief {
                                        match codex_work::meeting::edit(
                                            &this.root,
                                            this.id,
                                            &brief.selected,
                                            None,
                                            Some(!done),
                                        ) {
                                            Ok(()) => {
                                                if let Some(part) = brief
                                                    .parts
                                                    .iter_mut()
                                                    .find(|part| part.key == brief.selected)
                                                {
                                                    part.done = !done;
                                                }
                                            }
                                            Err(error) => brief.message = Some(error.to_string()),
                                        }
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            );
        }
        detail = detail
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px_3()
                    .py_2()
                    .child(self.editor.clone()),
            )
            .child(self.format_bar(cx));
        let meeting = &brief.meeting;
        let day = meeting.start.format("%Y/%-m/%-d");
        let calendar = format!(
            "{} · {}",
            meeting.calendar,
            meeting.start.format("%a, %b %-d · %-I:%M %p")
        );
        let url = format!("https://calendar.google.com/calendar/r/day/{day}");
        v_flex()
            .flex_1()
            .min_h_0()
            .when(!meeting.calendar.is_empty(), |body| {
                body.child(
                    h_flex()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            Button::new("brief-calendar", calendar)
                                .start_icon(
                                    Icon::new(IconName::BrainzCalendar).size(IconSize::Small),
                                )
                                .label_size(LabelSize::Small)
                                .tooltip(ui::Tooltip::text("Open this day in Google Calendar"))
                                .on_click(move |_, _, cx| cx.open_url(&url)),
                        ),
                )
            })
            .child(h_flex().flex_1().min_h_0().child(index).child(detail))
            .when_some(brief.message.clone(), |body, message| {
                body.child(
                    div().px_3().child(
                        Label::new(message)
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    ),
                )
            })
            .child(
                h_flex()
                    .p_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .child(div().flex_1().min_w_0().px_2().child(brief.input.clone()))
                    .child(
                        Button::new("ask-brief", "Ask")
                            .style(ButtonStyle::Filled)
                            .disabled(brief.waiting.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.ask_brief(false, window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("follow-up", "Draft follow-up")
                            .disabled(brief.waiting.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.ask_brief(true, window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }
}
