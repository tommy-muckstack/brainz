//! The main avatar chooses a local role independently of execution capacity.
use super::*;
use codex_work::specialists::{Plan, Role};
use ui::Tooltip;

#[derive(Default)]
pub(super) struct Composer {
    lead: Option<Role>,
    reviewer: Option<Role>,
    quick_chat: bool,
    actions: bool,
    expanded: bool,
    editing: Option<(Role, Entity<Editor>)>,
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
    fn detail(self) -> &'static str {
        match self {
            Self::Brainz => "Questions and drafts",
            Self::Meetings => "Prep, decisions and follow-ups",
            Self::Strategy => "Tradeoffs and recommendations",
            Self::Coding => "Review code and suggest patches",
        }
    }
}

impl Composer {
    pub(super) fn plan(&self, text: &str) -> Plan {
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
                plan: Some(self.command.plan(&text)),
                worker_slot: None,
                meeting: None,
                prep_key: None,
                series_key: None,
                note: None,
                project_id: self.projects.selected.clone(),
                instruction: text.clone(),
            },
            None,
            Some(text),
            window,
            cx,
        );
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
        let plan = self.command.plan(&text);
        let colors = cx.theme().colors();
        let attached = !self.images.items.is_empty();
        let quick = attached || !local || self.command.quick_chat;
        let label = if quick {
            "Quick chat".into()
        } else if self.command.actions {
            plan.label()
        } else if self.command.lead.is_none() {
            format!("Auto · {}", plan.label())
        } else {
            plan.label()
        };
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
                .children(self.images.row(cx))
                .child(div().px_1().pt_1().child(self.editor.clone()))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            if quick { Role::Brainz } else { plan.lead }
                                .face()
                                .portrait(None)
                                .render(26.),
                        )
                        .child(
                            div().debug_selector(|| "choose-role".to_owned()).child(
                                Button::new("route", label)
                                    .disabled(!local || attached)
                                    .size(ButtonSize::Compact)
                                    .label_size(LabelSize::Small)
                                    .when(local, |b| {
                                        b.end_icon(
                                            Icon::new(IconName::ChevronDown).size(IconSize::XSmall),
                                        )
                                    })
                                    .tooltip(Tooltip::text(
                                        "Choose a specialist, reviewer or quick chat",
                                    ))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.command.expanded = !this.command.expanded;
                                        cx.notify();
                                    })),
                            ),
                        )
                        .child(div().flex_1())
                        .child(chat_images::picker(&self.images, cx))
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
        if self.command.actions && !quick {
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
        if attached || !local || !self.command.expanded {
            return panel.into_any_element();
        }
        panel = panel.child(
            h_flex()
                .gap_1()
                .border_t_1()
                .border_color(colors.border_variant)
                .pt_1()
                .child(
                    Button::new("auto", "Auto")
                        .toggle_state(!quick && !self.command.actions && self.command.lead.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command = Default::default();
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
                        .toggle_state(self.command.actions && self.command.lead==Some(Role::Strategy))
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
                            "Open a conversation with matching Brain notes",
                        ))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.command = Composer {
                                quick_chat: true,
                                ..Default::default()
                            };
                            window.focus(&this.editor.focus_handle(cx), cx);
                            cx.notify();
                        })),
                ),
        );
        let mut roles = v_flex().gap_1();
        for role in Role::ALL {
            let selected = plan.lead == role && !quick && !self.command.actions;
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
                                this.command = Composer {
                                    lead: Some(role),
                                    ..Default::default()
                                };
                                window.focus(&this.editor.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .when(
                        !selected && !quick && !self.command.actions && role.check().is_some(),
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
                Label::new(if self.command.actions {
                    "Manage connected sources in Crew settings."
                } else if quick {
                    "Quick chat can use matching Brain notes."
                } else if plan.reviewer.is_some() {
                    "If needed, a second run checks one passage against your request."
                } else {
                    "Uses your text and role instructions. No Brain search or connectors."
                })
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .into_any_element()
    }
}
