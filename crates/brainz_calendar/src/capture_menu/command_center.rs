//! The main avatar chooses a local role independently of execution capacity.
use super::*;
use codex_work::specialists::{Plan, Role};
use ui::Tooltip;

#[derive(Default)]
pub(super) struct Composer {
    pub(super) sources: Sources,
    lead: Option<Role>,
    reviewer: Option<Role>,
    pub(super) quick_chat: bool,
    actions: bool,
    expanded: bool,
    editing: Option<(Role, Entity<Editor>)>,
}

#[derive(Default)]
pub(super) struct Sources {
    open: bool,
    auto: bool,
    selected: Vec<String>,
    matches: Vec<String>,
    search: Option<gpui::Task<()>>,
    message: Option<&'static str>,
}

impl Sources {
    pub(super) fn auto(&self) -> bool {
        self.auto
    }

    pub(super) fn attachment(&self) -> Option<String> {
        (!self.selected.is_empty()).then(|| self.selected.join("\n\n"))
    }

    fn toggle(&mut self, text: &str) {
        self.auto = false;
        if let Some(index) = self.selected.iter().position(|source| source == text) {
            self.selected.remove(index);
        } else if self.selected.len() < 3 {
            self.selected.push(text.to_owned());
        }
    }

    fn label(&self) -> &'static str {
        match self.selected.len() {
            0 if self.auto => "Auto search",
            0 => "Task only",
            1 => "1 source",
            2 => "2 sources",
            _ => "3 sources",
        }
    }
}

fn brief_source(work: &dot_work::Work) -> Option<String> {
    let meeting = work.meeting.as_ref()?;
    if work.status != dot_work::Status::Ready {
        return None;
    }
    let mut sections = work
        .sections
        .iter()
        .filter(|section| !section.body.trim().is_empty())
        .collect::<Vec<_>>();
    sections.sort_by_key(|section| std::cmp::Reverse((section.author == "You", section.at)));
    if sections.is_empty() {
        return None;
    }
    let mut body = format!(
        "{} · {}\n",
        meeting.title,
        meeting.start.format("%b %-d, %Y · %-I:%M %p")
    );
    for section in sections {
        body.push_str(&format!(
            "\n{}\n{}\n",
            section.kind(),
            section.body.chars().take(850).collect::<String>()
        ));
        if body.len() >= 2000 {
            break;
        }
    }
    body.truncate(body.floor_char_boundary(2000));
    Some(body)
}

impl Role {
    pub(super) fn face(self) -> worker_faces::Face {
        worker_faces::FACES[match self {
            Self::Brainz => 4,
            Self::Meetings => 0,
            Self::Strategy => 1,
            Self::Coding => 3,
        }]
    }
    pub(super) fn badge(self, id: impl Into<gpui::ElementId>, width: f32) -> Stateful<Div> {
        div()
            .id(id)
            .flex_none()
            .aria_label(self.name())
            .tooltip(Tooltip::text(format!(
                "{} · {}",
                self.name(),
                self.detail()
            )))
            .child(
                self.face()
                    .portrait(None)
                    .render(width)
                    .debug_selector(move || format!("specialist-{}", self.name())),
            )
    }

    fn detail(self) -> &'static str {
        match self {
            Self::Brainz => "Questions and drafts",
            Self::Meetings => "Prep, decisions and follow-ups",
            Self::Strategy => "Tradeoffs and recommendations",
            Self::Coding => "Review code and suggest patches",
        }
    }
}

fn requests_research(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    if [
        "no tools",
        "without tools",
        "no external",
        "offline",
        "no connectors",
        "without external",
        "use only",
        "based only",
        "only use",
        "hypothetical",
        "synthetic",
        "fictional",
        "mock data",
        "do not use",
        "don't use",
        "don’t use",
        "never use",
        "only the supplied",
        "only the provided",
        "from this",
        "attached only",
        "these notes",
        "using this",
        "no other sources",
        "do not access",
        "without accessing",
    ]
    .iter()
    .any(|limit| text.contains(limit))
    {
        return false;
    }
    if text.contains("slack.com/archives/") || codex_work::tools::slack::compose_request(&text) {
        return false;
    }
    text.split(['.', '!', '?', '\n', ';']).any(|sentence| {
        let words = sentence
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !matches!(*word, "" | "available" | "the" | "our" | "my" | "paired"))
            .collect::<Vec<_>>();
        if words.iter().any(|word| {
            matches!(
                *word,
                "no" | "never"
                    | "without"
                    | "avoid"
                    | "not"
                    | "don"
                    | "exclude"
                    | "tutorial"
                    | "example"
                    | "hypothetical"
            )
        }) {
            return false;
        }
        let has = |terms: &[&str]| words.iter().any(|word| terms.contains(word));
        let discovery = has(&[
            "research",
            "investigate",
            "find",
            "prioritize",
            "analyze",
            "identify",
        ]) && has(&[
            "adoption",
            "expansion",
            "activation",
            "retention",
            "churn",
            "roadmap",
            "opportunities",
            "opportunity",
        ]) && !has(&[
            "draft",
            "rewrite",
            "brainstorm",
            "template",
            "explain",
            "define",
            "example",
            "examples",
        ]);
        if discovery || codex_work::prompts::growth_update(sentence) {
            return true;
        }
        words.iter().enumerate().any(|(index, verb)| {
            let source = &words[index + 1..];
            let named = matches!(
                source,
                ["mixpanel" | "looker" | "salesforce", ..]
                    | ["google", "docs" | "sheets" | "slides" | "drive", ..]
                    | ["brain", "notes", ..]
            );
            named
                && (matches!(
                    *verb,
                    "use" | "using" | "search" | "query" | "check" | "read"
                ) || matches!(*verb, "from" | "in" | "with" | "via")
                    && words[..index].iter().any(|word| {
                        matches!(
                            *word,
                            "compare" | "pull" | "find" | "get" | "measure" | "analyze" | "look"
                        )
                    }))
        })
    })
}

fn requests_action(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if [
        "slack",
        "no tools",
        "without",
        "offline",
        "no external",
        "don't",
        "don’t",
        "do not",
        "only",
        "example",
        "hypothetical",
        "draft",
    ]
    .iter()
    .any(|term| lower.contains(term))
    {
        return false;
    }
    let request = lower
        .strip_prefix("can you ")
        .or_else(|| lower.strip_prefix("could you "))
        .unwrap_or(&lower);
    let request = request.strip_prefix("please ").unwrap_or(request);
    [
        "create a jira ticket",
        "file a jira issue",
        "open a github issue",
        "create a google doc",
        "create a google sheet",
        "schedule a meeting",
        "schedule a follow-up",
        "schedule a follow up",
        "watch this pr",
        "remind me ",
    ]
    .iter()
    .any(|intent| request.starts_with(intent))
}

impl Composer {
    pub(super) fn plan(&self, text: &str) -> Plan {
        self.route(text, true)
    }

    fn route(&self, text: &str, paired: bool) -> Plan {
        if paired
            && !self.quick_chat
            && !self.actions
            && self.lead.is_none()
            && self.reviewer.is_none()
            && !self.sources.auto
            && self.sources.selected.is_empty()
        {
            let writing = requests_action(text);
            if writing || requests_research(text) {
                return Plan {
                    actions: true,
                    lead: if writing {
                        Role::Brainz
                    } else {
                        Role::Strategy
                    },
                    reviewer: None,
                };
            }
        }
        let lead = self.lead.unwrap_or_else(|| Role::infer(text));
        Plan {
            actions: self.actions,
            lead: if self.actions {
                self.lead.unwrap_or(Role::Brainz)
            } else {
                lead
            },
            reviewer: self.reviewer.filter(|r| *r != lead),
        }
    }
}

impl MenuView {
    fn local_command(&self) -> bool {
        self.dot_inbox
            .as_ref()
            .is_some_and(|inbox| inbox.mode == DotMode::Codex)
    }

    pub(super) fn send_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text(cx).trim().to_owned();
        if self.images.blocked()
            || (text.is_empty() && self.images.items.is_empty())
            || self.closing
            || self.command.editing.is_some()
        {
            return;
        }
        if !self.images.items.is_empty()
            || native_capture::demo_command(&text)
            || self.command.quick_chat
            || self
                .dot_inbox
                .as_ref()
                .is_some_and(|inbox| inbox.mode == DotMode::Bridge)
        {
            self.ask_question(window, cx);
            return;
        }
        if !self.local_command()
            || !self.dot_online
            || !self.same_brain(cx)
            || self.ask.read(cx).provider != brainz_ai::AvatarProvider::current()
        {
            self.error = Some("Reconnect the current Brain and provider before starting.".into());
            cx.notify();
            return;
        }
        self.dot_expanded = true;
        self.submit_dot_command(
            DotMode::Codex,
            DotCommand::Start {
                plan: Some(self.command.route(&text, self.brain.is_some())),
                worker_slot: None,
                meeting: None,
                prep_key: None,
                series_key: None,
                note: self.command.sources.attachment(),
                project_id: self.projects.selected.clone(),
                instruction: text.clone(),
            },
            None,
            Some(text),
            window,
            cx,
        );
    }

    fn find_sources(&mut self, cx: &mut Context<Self>) {
        let Some(brain) = self.brain.clone().filter(|_| self.same_brain(cx)) else {
            return;
        };
        let query = self.editor.read(cx).text(cx);
        let target = self
            .projects
            .selected_pin()
            .and_then(|pin| pin.target.clone());
        self.command.sources.message = None;
        self.command.sources.matches.clear();
        self.command.sources.search = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let mut hits = proactive::matching_excerpts(&brain, &query)?;
                    if let Some(path) =
                        target.filter(|path| path.extension().is_some_and(|ext| ext == "md"))
                    {
                        let text = crate::avatar_projects::note_text(&brain, &path)?;
                        hits.insert(0, format!("{}\n{}", path.display(), text));
                    }
                    Ok::<_, anyhow::Error>(hits)
                })
                .await;
            this.update(cx, |this, cx| {
                if !this.same_brain(cx) {
                    this.command.sources = Sources::default();
                    cx.notify();
                    return;
                }
                let sources = &mut this.command.sources;
                sources.search = None;
                match result {
                    Ok(mut hits) => {
                        for hit in &mut hits {
                            hit.truncate(hit.floor_char_boundary(2000));
                        }
                        sources.message = hits
                            .is_empty()
                            .then_some("No matching notes. Try a more specific request.");
                        sources.matches = hits;
                    }
                    Err(_) => sources.message = Some("Couldn’t read notes in this Brain."),
                }
                cx.notify();
            })
            .log_err();
        }));
        cx.notify();
    }

    fn source_picker(&self, quick: bool, cx: &Context<Self>) -> AnyElement {
        let sources = &self.command.sources;
        let mut choices = sources.selected.clone();
        for text in sources.matches.iter().cloned().chain(
            self.dot_inbox
                .iter()
                .flat_map(|inbox| inbox.items.iter())
                .filter(|work| self.projects.includes(work.project_id.as_deref()))
                .filter_map(brief_source)
                .take(5),
        ) {
            if !choices.contains(&text) {
                choices.push(text)
            }
        }
        let find_notes = Button::new(
            "find-sources",
            if sources.search.is_some() {
                "Searching…"
            } else {
                "Find notes"
            },
        )
        .disabled(self.brain.is_none() || sources.search.is_some())
        .tooltip(Tooltip::text(
            "Search this Brain using your request and include the pinned note as an option",
        ))
        .on_click(cx.listener(|this, _, _, cx| this.find_sources(cx)));
        let auto = Button::new("auto-search", "Auto search")
            .toggle_state(sources.auto)
            .tooltip(Tooltip::text(
                "Send matching Brain excerpts automatically on each question",
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.command.sources = Sources {
                    open: true,
                    auto: !this.command.sources.auto,
                    ..Default::default()
                };
                cx.notify();
            }));
        let done =
            Button::new("sources-done", "Done").on_click(cx.listener(|this, _, window, cx| {
                this.command.sources.open = false;
                window.focus(&this.editor.focus_handle(cx), cx);
                cx.notify();
            }));
        let disclosure = if sources.auto {
            "Matching notes go to your provider on every question."
        } else if quick {
            "Selected text goes to your provider for this chat."
        } else {
            "Selected text goes to the lead and stays with this task."
        };
        let mut panel = v_flex()
            .gap_1()
            .pt_1()
            .child(
                h_flex()
                    .gap_1()
                    .child(find_notes)
                    .when(quick, |row| row.child(auto))
                    .child(div().flex_1())
                    .child(done),
            )
            .child(
                Label::new(disclosure)
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            );
        if let Some(message) = sources.message {
            panel = panel.child(Label::new(message).size(LabelSize::Small));
        }
        let mut items = v_flex()
            .id("source-list")
            .max_h(px(174.))
            .overflow_y_scroll()
            .gap_1();
        for (index, text) in choices.into_iter().enumerate() {
            let selected = sources.selected.contains(&text);
            let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
            items = items.child(
                v_flex()
                    .flex_none()
                    .rounded_lg()
                    .p_1()
                    .bg(cx.theme().colors().surface_background)
                    .child(
                        Button::new(("source", index), title.to_owned())
                            .full_width()
                            .disabled(!selected && sources.selected.len() >= 3)
                            .start_icon(
                                Icon::new(if selected {
                                    IconName::Check
                                } else {
                                    IconName::Plus
                                })
                                .size(IconSize::Small),
                            )
                            .on_click(cx.listener({
                                let text = text.clone();
                                move |this, _, _, cx| {
                                    this.command.sources.toggle(&text);
                                    cx.notify();
                                }
                            })),
                    )
                    .when(selected, |row| {
                        row.child(Label::new(body.to_owned()).size(LabelSize::Small))
                    }),
            );
        }
        panel.child(items).into_any_element()
    }

    fn edit_role(&mut self, role: Role, window: &mut Window, cx: &mut Context<Self>) {
        match role.load(&self.dot_root) {
            Ok(text) => {
                let editor = cx.new(|cx| {
                    let mut ed = Editor::auto_height(3, 8, window, cx);
                    ed.set_text(text, window, cx);
                    ed
                });
                window.focus(&editor.focus_handle(cx), cx);
                self.command.editing = Some((role, editor));
            }
            Err(e) => self.error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn role_editor(&self, role: Role, editor: &Entity<Editor>, cx: &Context<Self>) -> AnyElement {
        let field = editor.clone();
        let reset = editor.clone();
        v_flex()
            .gap_2()
            .p_2()
            .rounded_xl()
            .bg(cx.theme().colors().element_background)
            .child(
                h_flex()
                    .gap_2()
                    .child(role.face().portrait(None).render(30.))
                    .child(
                        Label::new(format!("{} instructions", role.name()))
                            .weight(gpui::FontWeight::SEMIBOLD),
                    ),
            )
            .child(editor.clone())
            .child(
                Label::new("Saved on this Mac for this Brain.")
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_1()
                    .child(Button::new("reset-role", "Default").on_click(cx.listener(
                        move |_, _, window, cx| {
                            reset.update(cx, |ed, cx| ed.set_text(role.instructions(), window, cx));
                        },
                    )))
                    .child(div().flex_1())
                    .child(Button::new("cancel-role", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.command.editing = None;
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("save-role", "Save")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.same_brain(cx) || !this.local_command() {
                                    this.error = Some("Reopen this Brain before saving.".into());
                                } else if let Err(e) =
                                    role.save(&this.dot_root, &field.read(cx).text(cx))
                                {
                                    this.error = Some(e.to_string());
                                } else {
                                    this.command.editing = None;
                                    this.error = None;
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn command_center(&self, cx: &Context<Self>) -> AnyElement {
        let local = self.local_command();
        if local && let Some((role, ed)) = &self.command.editing {
            return self.role_editor(*role, ed, cx);
        }
        let text = self.editor.read(cx).text(cx);
        let plan = self.command.route(&text, self.brain.is_some());
        let colors = cx.theme().colors();
        let attached = !self.images.items.is_empty();
        let quick = attached || !local || self.command.quick_chat;
        let lead = if quick { Role::Brainz } else { plan.lead };
        let mut panel =
            v_flex()
                .gap_2()
                .p_2()
                .rounded(px(18.))
                .border_1()
                .border_color(colors.border_variant)
                .bg(colors.element_background)
                .id("quick-chat-composer")
                .capture_action(cx.listener(chat_images::paste))
                .on_drop(cx.listener(chat_images::drop_files))
                .on_drop(cx.listener(chat_images::drop_text))
                .children(self.images.row(cx))
                .child(
                    h_flex()
                        .items_start()
                        .gap_2()
                        .px_1()
                        .pt_1()
                        .child(
                            lead.badge("ask-avatar", 24.)
                                .debug_selector(|| "ask-avatar".into()),
                        )
                        .child(
                            div()
                                .debug_selector(|| "ask-prompt".into())
                                .flex_1()
                                .min_w_0()
                                .child(self.editor.clone()),
                        ),
                )
                .child(
                    h_flex()
                        .gap_1()
                        .when(
                            local
                                && !attached
                                && (self.command.quick_chat
                                    || self.command.actions
                                    || self.command.lead.is_some()),
                            |row| {
                                row.child(
                                    Button::new(
                                        "clear-override",
                                        if quick {
                                            "Quick chat".to_owned()
                                        } else {
                                            plan.label()
                                        },
                                    )
                                    .size(ButtonSize::Compact)
                                    .end_icon(Icon::new(IconName::Close).size(IconSize::XSmall))
                                    .tooltip(Tooltip::text("Return to automatic routing"))
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            let sources = std::mem::take(&mut this.command.sources);
                                            this.command = Composer {
                                                sources,
                                                ..Default::default()
                                            };
                                            cx.notify();
                                        },
                                    )),
                                )
                            },
                        )
                        .child(div().flex_1())
                        .child(chat_images::picker(&self.images, cx))
                        .when(self.brain.is_some(), |row| {
                            row.child(
                                Button::new("context-scope", self.command.sources.label())
                                    .size(ButtonSize::Compact)
                                    .label_size(LabelSize::Small)
                                    .toggle_state(self.command.sources.open)
                                    .tooltip(Tooltip::text("Choose notes or a meeting excerpt"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.command.expanded = false;
                                        this.command.sources.open = !this.command.sources.open;
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            div().rounded_full().bg(gpui::rgb(0xf6d779)).child(
                                IconButton::new("ask-submit", IconName::ArrowUp)
                                    .hover_background(gpui::rgb(0xffe699).into())
                                    .active_background(gpui::rgb(0xecc663).into())
                                    .icon_color(Color::Custom(gpui::rgb(0x292620).into()))
                                    .aria_label("Send request")
                                    .tooltip(Tooltip::text("Send  ↵"))
                                    .disabled(
                                        self.dot_submitting
                                            || self.images.blocked()
                                            || (text.trim().is_empty() && !attached)
                                            || ((attached || !native_capture::demo_command(&text))
                                                && if quick {
                                                    !self.ask.read(cx).configured()
                                                } else {
                                                    !self.dot_online
                                                }),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_command(window, cx)
                                    })),
                            ),
                        ),
                );
        if plan.actions && !quick {
            panel = panel.child(
                Label::new(if plan.lead == Role::Strategy {
                    "Connected research · Read only"
                } else {
                    "Connected tools · Review before sharing"
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            );
        }
        if self.command.sources.open {
            return panel
                .child(self.source_picker(quick, cx))
                .into_any_element();
        }
        panel.into_any_element()
    }

    pub(super) fn agent_settings(&self, cx: &Context<Self>) -> AnyElement {
        let mut panel = v_flex().gap_1().child(
            Button::new("agent-settings", "Agents and prompts")
                .end_icon(
                    Icon::new(if self.command.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .size(IconSize::XSmall),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.command.expanded = !this.command.expanded;
                    cx.notify();
                })),
        );
        if !self.command.expanded {
            return panel.into_any_element();
        }
        let colors = cx.theme().colors();
        let quick = self.command.quick_chat;
        let plan = self.command.plan(&self.editor.read(cx).text(cx));
        panel = panel.child(
            h_flex()
                .gap_1()
                .border_t_1()
                .border_color(colors.border_variant)
                .pt_1()
                .child(
                    Button::new("auto", "Auto")
                        .toggle_state(!quick && !plan.actions && self.command.lead.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command.lead = None;
                            this.command.reviewer = None;
                            this.command.quick_chat = false;
                            this.command.actions = false;
                            this.command.expanded = false;
                            this.command.sources.auto = false;
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("connected-actions", "Actions")
                        .toggle_state(self.command.actions && self.command.lead.is_none())
                        .tooltip(Tooltip::text("Use connected tools, watch for changes or schedule follow-ups. Review before sharing."))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command = Composer { actions: true, ..Default::default() };
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("research", "Research")
                        .toggle_state(plan.actions && plan.lead==Role::Strategy)
                        .tooltip(Tooltip::text("Compare customer feedback, usage and backlog evidence. Read only."))
                        .on_click(cx.listener(|this,_,window,cx|{
                            this.command=Composer {actions:true,lead:Some(Role::Strategy),..Default::default()};
                            window.focus(&this.editor.focus_handle(cx),cx);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("quick-chat", "Quick chat")
                        .toggle_state(quick)
                        .tooltip(Tooltip::text(
                            "Open a conversation with optional Brain notes",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command.quick_chat = true;
                            this.command.expanded = false;
                            this.command.reviewer = None;
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                ),
        );
        let mut roles = v_flex().gap_1();
        for role in Role::ALL {
            let selected = plan.lead == role && !quick && !plan.actions;
            roles = roles.child(
                h_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .id(role.name())
                            .debug_selector(move || format!("agent-{}", role.name()))
                            .flex_1()
                            .min_w_0()
                            .p_1()
                            .rounded_lg()
                            .gap_2()
                            .cursor_pointer()
                            .when(selected, |row| row.bg(colors.element_selected))
                            .hover(|s| s.bg(colors.element_hover))
                            .child(role.face().portrait(None).render(32.))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .child(
                                        Label::new(role.name()).weight(gpui::FontWeight::SEMIBOLD),
                                    )
                                    .child(
                                        Label::new(if plan.reviewer == Some(role) {
                                            role.check().unwrap_or_default()
                                        } else {
                                            role.detail()
                                        })
                                        .size(LabelSize::Small)
                                        .color(Color::Muted)
                                        .truncate(),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.command.lead = Some(role);
                                this.command.actions = false;
                                this.command.quick_chat = false;
                                this.command.sources.auto = false;
                                this.command.reviewer = None;
                                this.command.expanded = false;
                                window.focus(&this.editor.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .when(
                        !selected && !quick && !plan.actions && role.check().is_some(),
                        |row| {
                            row.child(
                                IconButton::new(
                                    SharedString::from(format!("review-{}", role.name())),
                                    if plan.reviewer == Some(role) {
                                        IconName::Check
                                    } else {
                                        IconName::Plus
                                    },
                                )
                                .aria_label(format!("Toggle {} review", role.name()))
                                .tooltip(Tooltip::text(format!(
                                    "{} · one extra run if needed",
                                    role.check().unwrap_or_default()
                                )))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.command.lead = Some(plan.lead);
                                        this.command.reviewer =
                                            (plan.reviewer != Some(role)).then_some(role);
                                        window.focus(&this.editor.focus_handle(cx), cx);
                                        cx.notify();
                                    },
                                )),
                            )
                        },
                    )
                    .child(
                        IconButton::new(
                            SharedString::from(format!("edit-{}", role.name())),
                            IconName::Pencil,
                        )
                        .aria_label(format!("Edit {} instructions", role.name()))
                        .tooltip(Tooltip::text("Edit private instructions"))
                        .on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.edit_role(role, window, cx)
                            }),
                        ),
                    ),
            );
        }
        panel
            .child(
                div()
                    .id("avatar-roles")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .child(roles),
            )
            .child(
                Label::new(if plan.actions {
                    "Manage connected sources in Crew settings."
                } else if quick {
                    "Choose sources or enable Auto search for this chat."
                } else if plan.reviewer.is_some() {
                    "If needed, a second run checks one passage against your request."
                } else {
                    "Only your request, role instructions and selected sources."
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn action_requests_require_a_paired_brain_and_respect_private_work() {
        let composer = Composer::default();
        for prompt in [
            "Please create a Jira ticket for login",
            "Can you schedule a follow-up with Alex?",
        ] {
            assert_eq!(composer.route(prompt, true).label(), "Actions");
            assert!(!composer.route(prompt, false).actions);
        }
        for prompt in [
            "Explain how to create a Jira ticket",
            "Draft a Slack message",
            "Schedule a meeting without tools",
            "Create a Google doc offline",
        ] {
            assert!(!composer.route(prompt, true).actions);
        }
    }

    #[test]
    fn explicit_source_requests_route_to_read_only_research() {
        for prompt in [
            "Find the biggest opportunity to grow add-on adoption",
            "Investigate churn across existing shops",
            "Give me my growth metrics update",
            "Use Mixpanel Get_Projects",
            "Find expansion opportunities. Use available Mixpanel reports.",
            "Compare trials in Looker.",
            "Use Mixpanel. Don’t guess.",
            "Read my Google Sheets file.",
            "Search Salesforce for the product",
            "Search my paired Brain notes",
        ] {
            assert_eq!(Composer::default().plan(prompt).label(), "Research");
        }
        for prompt in [
            "Analyze adoption using synthetic numbers",
            "Find an opportunity based only on this table",
            "Brainstorm a roadmap",
            "Define growth metrics",
            "Explain Mixpanel",
            "Do not use Looker",
            "Write a Mixpanel tutorial",
            "Write a tutorial in Mixpanel",
            "Don't use Mixpanel. Query Looker",
            "Use Salesforce. No external tools.",
            "Explain Google Sheets",
        ] {
            assert!(!Composer::default().plan(prompt).actions);
        }
        let manual = Composer {
            lead: Some(Role::Brainz),
            ..Default::default()
        };
        assert!(!manual.plan("Use Mixpanel").actions);
    }

    #[test]
    fn context_is_opt_in_bounded_and_removable() {
        let mut sources = Sources {
            matches: vec!["Not selected".into()],
            ..Default::default()
        };
        assert!(sources.attachment().is_none());
        assert!(!sources.auto());
        sources.auto = true;
        for name in ["First", "Second", "Third", "Fourth"] {
            sources.toggle(name)
        }
        assert!(!sources.auto());
        assert_eq!(
            sources.attachment().as_deref(),
            Some("First\n\nSecond\n\nThird")
        );
        for name in ["Second", "Third", "First"] {
            sources.toggle(name)
        }
        assert!(sources.attachment().is_none());
    }
    #[test]
    fn meeting_preview_prefers_current_edits_and_excludes_history() -> Result<()> {
        let work: dot_work::Work = serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"title":"Test","status":"ready","milestone":"Done","updated_at":"2026-12-15T12:00:00Z",
            "meeting":{"title":"Pilot sync","key":"test","start":"2026-12-15T11:00:00Z","calendar":"Demo"},
            "sections":[
                {"key":"live:prep:1","title":"Agenda","body":"Old agenda","done":false},
                {"key":"live:notes:2","title":"Notes","author":"You","body":"Approved date","done":false,
                "history":[{"body":"Private previous version","author":"You","done":false}]}
            ]
        }))?;
        let preview = brief_source(&work).context("expected preview")?;
        assert!(preview.starts_with("Pilot sync"));
        assert!(preview.contains("Approved date") && !preview.contains("Private previous version"));
        assert!(preview.find("Approved date") < preview.find("Old agenda"));
        Ok(())
    }
}
