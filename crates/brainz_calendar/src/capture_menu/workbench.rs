use super::*;
use crate::{
    avatar_projects::{Change, checked_target},
    dot_work::{Status, Work},
};

fn action(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id, label)
        .tab_index(0_isize)
        .size(ButtonSize::Compact)
        .label_size(LabelSize::Small)
}

fn small(text: impl Into<SharedString>) -> Label {
    Label::new(text).size(LabelSize::XSmall).color(Color::Muted)
}

fn workspace_for(
    brain: &Path,
    cx: &App,
) -> Option<(
    gpui::WindowHandle<workspace::MultiWorkspace>,
    Entity<workspace::Workspace>,
)> {
    cx.windows().into_iter().find_map(|handle| {
        let window = handle.downcast::<workspace::MultiWorkspace>()?;
        let workspace = window.read(cx).ok()?.workspace().clone();
        let matches = workspace
            .read(cx)
            .visible_worktrees(cx)
            .any(|tree| tree.read(cx).abs_path().as_ref() == brain);
        matches.then_some((window, workspace))
    })
}

impl MenuView {
    fn ask_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.ask.read(cx);
        let running = state.running();
        let mut panel = v_flex()
            .gap_1()
            .w_full()
            .pb_1()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .child(
                h_flex()
                    .gap_1()
                    .h(px(32.))
                    .child(div().flex_1().min_w_0().child(self.editor.clone()))
                    .when_else(
                        running,
                        |row| {
                            row.child(
                                action("ask-stop", "Stop")
                                    .aria_label("Stop answering")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ask.update(cx, |ask, cx| ask.stop(cx))
                                    })),
                            )
                        },
                        |row| {
                            row.child(
                                action("ask-submit", "Ask")
                                    .disabled(!state.configured())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.ask_question(window, cx)
                                    })),
                            )
                        },
                    )
                    .child(
                        IconButton::new("close-flyout", IconName::Close)
                            .tab_index(0_isize)
                            .aria_label("Close avatar and clear Ask Brainz")
                            .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                    ),
            );
        if state.account.is_none() && !state.connecting {
            panel = panel.child(
                h_flex().child(
                    action("ask-connect", "Continue with ChatGPT")
                        .style(ButtonStyle::Filled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ask.update(cx, |ask, cx| ask.connect("login", cx))
                        })),
                ),
            );
        } else if state.welcome {
            panel = panel.child(
                v_flex().p_2().rounded_md().bg(cx.theme().colors().element_background)
                    .child(Label::new("Welcome to Ask Brainz").size(LabelSize::Small))
                    .child(small("Questions use your ChatGPT plan or credits. Manage usage in Settings → AI → Ask Brainz."))
                    .child(action("ask-welcome", "Got it").on_click(cx.listener(|this, _, _, cx| {
                        this.ask.update(cx, |ask, cx| ask.connect("ack", cx))
                    }))),
            );
        }
        if self.brain.is_some() && state.configured() {
            panel = panel.child(self.brain_row(cx));
        }
        if running && state.answer.is_empty() {
            panel = panel.child(small("Answering…"));
        }
        if !state.answer.is_empty() {
            panel = panel.child(self.answer.clone()).child(
                h_flex()
                    .justify_between()
                    .child(small("Cleared here on close · provider policy applies"))
                    .child(
                        action("ask-copy", "Copy")
                            .aria_label("Copy full answer")
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    this.ask.read(cx).answer.clone(),
                                ));
                            })),
                    ),
            );
        }
        if let Some(message) = state.error {
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(div().flex_1().child(small(message).color(Color::Error)))
                    .when(state.retry.is_some() && state.configured(), |row| {
                        row.child(action("ask-retry", "Retry").on_click(cx.listener(
                            |this, _, _, cx| {
                                if !this.same_brain(cx) {
                                    this.error = Some("Brain changed. Reopen the avatar.".into());
                                    cx.notify();
                                    return;
                                }
                                this.ask.update(cx, |ask, cx| {
                                    if let Some(question) = ask.retry.clone() {
                                        ask.ask(question, cx)
                                    }
                                });
                            },
                        )))
                    }),
            );
        }
        panel
    }

    fn edit_projects(&mut self, change: Change, cx: &mut Context<Self>) {
        self.error = self
            .projects
            .edit(change)
            .err()
            .map(|error| error.to_string());
        self.composing = false;
        self.task_note = None;
        cx.notify();
    }

    fn save_active(&mut self, new: bool, cx: &mut Context<Self>) {
        let current = || -> Result<PathBuf> {
            let root = self.brain.as_deref().context("Open a Brain first.")?;
            let (_, workspace) = workspace_for(root, cx).context("Open this Brain in Brainz.")?;
            let workspace = workspace.read(cx);
            let path = workspace
                .active_item(cx)
                .and_then(|item| item.project_path(cx))
                .and_then(|path| workspace.project().read(cx).absolute_path(&path, cx))
                .context("Select a saved note or canvas first.")?;
            let relative = path.strip_prefix(root)?;
            checked_target(root, relative)?;
            Ok(relative.into())
        };
        match current() {
            Ok(path) => self.edit_projects(
                if new {
                    Change::Pin(path)
                } else {
                    Change::Target(path)
                },
                cx,
            ),
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn resume(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let root = self.brain.as_deref().context("Open this Brain first.")?;
        let target = self
            .projects
            .selected_pin()
            .and_then(|pin| pin.target.as_deref())
            .context("Save a note or canvas first.")?;
        let path = checked_target(root, target)?;
        let (window, workspace) =
            workspace_for(root, cx).context("Open this Brain in Brainz first.")?;
        window.update(cx, |_, window, cx| {
            window.activate_window();
            workspace.update(cx, |workspace, cx| {
                workspace
                    .open_abs_path(path, workspace::OpenOptions::default(), window, cx)
                    .detach_and_log_err(cx);
            });
        })?;
        Ok(())
    }

    fn project_row(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = self.projects.selected.as_deref();
        let mut row = tile_strip("project-pills").gap_0p5().child(
            action("projects-all", "All")
                .toggle_state(active.is_none())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.projects.selected = None;
                    this.composing = false;
                    this.task_note = None;
                    this.dot_detail = None;
                    cx.notify();
                })),
        );
        for pin in &self.projects.pins {
            let id = pin.id.clone();
            let selected = active == Some(id.as_str());
            row = row.child(
                action(SharedString::from(format!("pin-{id}")), pin.name.clone())
                    .start_icon(
                        Icon::new(IconName::Circle)
                            .size(IconSize::XSmall)
                            .color(Color::Custom(gpui::rgb(pin.rgb()).into())),
                    )
                    .toggle_state(selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.selected = Some(id.clone());
                        this.composing = false;
                        this.task_note = None;
                        this.dot_detail = None;
                        cx.notify();
                    })),
            );
        }
        let mut panel = v_flex().gap_0p5().child(
            h_flex().child(div().min_w_0().flex_1().child(row)).child(
                action(
                    "edit-pins",
                    if self.projects.editing {
                        "Done"
                    } else {
                        "Edit"
                    },
                )
                .aria_label("Edit pinned projects")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.projects.editing = !this.projects.editing;
                    cx.notify();
                })),
            ),
        );
        if self.projects.editing {
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        action("pin-active", "Pin current")
                            .on_click(cx.listener(|this, _, _, cx| this.save_active(true, cx))),
                    )
                    .when(active.is_some(), |row| {
                        row.child(action("pin-color", "Color").on_click(
                            cx.listener(|this, _, _, cx| this.edit_projects(Change::Color, cx)),
                        ))
                        .child(action("pin-first", "Move first").on_click(
                            cx.listener(|this, _, _, cx| this.edit_projects(Change::First, cx)),
                        ))
                        .child(action("pin-remove", "Unpin").on_click(
                            cx.listener(|this, _, _, cx| this.edit_projects(Change::Remove, cx)),
                        ))
                    }),
            );
        }
        if let Some(pin) = self.projects.selected_pin() {
            let next = self
                .dot_inbox
                .as_ref()
                .and_then(|inbox| {
                    inbox
                        .items
                        .iter()
                        .filter(|work| self.projects.includes(work.project_id.as_deref()))
                        .find_map(|work| {
                            let link = work
                                .review_url
                                .as_deref()
                                .and_then(dot_work::external)
                                .or_else(|| work.url.as_deref().and_then(dot_work::chatgpt_link));
                            (link.is_some()
                                || (work.status == Status::Ready && inbox.mode == DotMode::Codex))
                                .then(|| (work.title.clone(), link, Some(work.id)))
                        })
                })
                .or_else(|| {
                    self.events
                        .iter()
                        .filter(|event| {
                            event.end > Local::now()
                                && (self.projects.matches(&event.title)
                                    || event
                                        .notes
                                        .as_deref()
                                        .is_some_and(|notes| self.projects.matches(notes)))
                        })
                        .find_map(|event| {
                            avatar_help::document_link(event)
                                .map(|(_, link)| (event.title.to_string(), Some(link), None))
                        })
                });
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .when_some(pin.target.as_ref(), |row, path| {
                        row.child(
                            action("resume-project", "Resume workspace")
                                .tooltip(ui::Tooltip::text(path.display().to_string()))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Err(error) = this.resume(cx) {
                                        this.error = Some(error.to_string());
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when(pin.target.is_none() || self.projects.editing, |row| {
                        row.child(
                            action("pin-target", "Save current tab")
                                .aria_label(format!("Save current note or canvas for {}", pin.name))
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.save_active(false, cx)),
                                ),
                        )
                    })
                    .when_some(
                        next.filter(|_| !self.projects.editing),
                        |row, (title, link, id)| {
                            let short: String = title.chars().take(17).collect();
                            row.child(
                                action("project-next", format!("Next · {short}"))
                                    .aria_label(format!("Open {title}"))
                                    .tooltip(ui::Tooltip::text(title))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(link) = &link {
                                            cx.open_url(link.as_str());
                                        } else {
                                            this.dot_expanded = true;
                                            this.ready_expanded = true;
                                            this.dot_detail = id;
                                            cx.notify();
                                        }
                                    })),
                            )
                        },
                    ),
            );
        }
        panel
    }

    pub(super) fn compose(
        &mut self,
        id: Option<uuid::Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = true;
        self.selected_connectors.clear();
        if id.is_none()
            && self.brain.is_some()
            && self
                .dot_inbox
                .as_ref()
                .is_some_and(|inbox| inbox.mode == DotMode::Codex)
        {
            self.connectors = codex_work::tools::available(&self.dot_root);
        }
        self.task_note = None;
        self.steering = id;
        self.dot_expanded = true;
        self.dot_editor
            .update(cx, |editor, cx| editor.set_text("", window, cx));
        window.focus(&self.dot_editor.focus_handle(cx), cx);
        cx.notify();
    }

    fn project_name(&self, work: &Work) -> String {
        self.projects
            .pins
            .iter()
            .find(|pin| Some(&pin.id) == work.project_id.as_ref())
            .map(|pin| pin.name.clone())
            .unwrap_or_else(|| "Unassigned".into())
    }

    fn failed_action(&mut self, id: uuid::Uuid, delete: bool, cx: &mut Context<Self>) {
        if self.dot_submitting {
            return;
        }
        let root = self.dot_root.clone();
        if !delete && self.brain.is_some() && !self.same_brain(cx) {
            self.error = Some("Brain changed. Reopen the avatar.".into());
            cx.notify();
            return;
        }
        let brain = self.brain.clone();
        self.delete_task = None;
        self.dot_submitting = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if delete {
                        codex_work::delete_failed(&root, id)
                    } else {
                        codex_work::retry_failed(&root, id, brain)
                    }
                })
                .await;
            if let Some(this) = this.upgrade() {
                this.update(cx, |menu, cx| {
                    menu.dot_submitting = false;
                    menu.error = result.err().map(|error| error.to_string());
                    if delete
                        && menu.error.is_none()
                        && let Some(inbox) = &mut menu.dot_inbox
                    {
                        inbox.items.retain(|item| item.id != id);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn work_actions(&self, work: &Work, busy: bool, cx: &Context<Self>) -> impl IntoElement {
        let id = work.id;
        let pending = self.dot_pending_stops.contains(&id) || work.status == Status::Stopping;
        let link = work
            .review_url
            .as_deref()
            .and_then(dot_work::external)
            .or_else(|| work.url.as_deref().and_then(dot_work::chatgpt_link));
        let codex = self
            .dot_inbox
            .as_ref()
            .is_some_and(|inbox| inbox.mode == DotMode::Codex);
        if codex && work.status == Status::Failed && work.temporary_until.is_none() {
            let confirm = self.delete_task == Some(id);
            let connector = work
                .worker
                .as_deref()
                .is_some_and(|worker| worker.starts_with("Codex · "));
            return h_flex()
                .gap_1()
                .child(
                    action(
                        SharedString::from(format!("retry-{id}")),
                        if confirm { "Cancel" } else { "Retry" },
                    )
                    .disabled(!confirm && busy)
                    .aria_label(format!(
                        "{} {}",
                        if confirm {
                            "Cancel deletion of"
                        } else {
                            "Retry"
                        },
                        work.title
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if confirm {
                            this.delete_task = None;
                            cx.notify();
                        } else if connector {
                            this.compose(Some(id), window, cx);
                        } else {
                            this.failed_action(id, false, cx);
                        }
                    })),
                )
                .child(
                    action(
                        SharedString::from(format!("delete-{id}")),
                        if confirm { "Delete?" } else { "Delete" },
                    )
                    .aria_label(format!(
                        "{} {}",
                        if confirm {
                            "Confirm deletion of"
                        } else {
                            "Delete"
                        },
                        work.title
                    ))
                    .disabled(self.dot_submitting)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if confirm {
                            this.failed_action(id, true, cx);
                        } else {
                            this.delete_task = Some(id);
                            cx.notify();
                        }
                    })),
                );
        }
        h_flex()
            .gap_0p5()
            .when(work.temporary_until.is_some(), |row| {
                row.child(
                    action(SharedString::from(format!("dismiss-{id}")), "Dismiss")
                        .aria_label(format!("Dismiss {}", work.title))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(error) = proactive::dismiss(&this.dot_root, id) {
                                this.error = Some(error.to_string())
                            }
                            cx.notify();
                        })),
                )
            })
            .when(
                codex
                    && work.meeting_id.is_none()
                    && matches!(
                        work.status,
                        Status::Ready | Status::Failed | Status::Stopped
                    ),
                |row| {
                    row.child(
                        action(
                            SharedString::from(format!("revise-{id}")),
                            if work.status == Status::Ready {
                                "Revise"
                            } else {
                                "Retry"
                            },
                        )
                        .disabled(busy)
                        .aria_label(format!("Revise {}", work.title))
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.compose(Some(id), window, cx),
                        )),
                    )
                },
            )
            .when(work.status.active(), |row| {
                row.child(
                    action(SharedString::from(format!("steer-{id}")), "Steer")
                        .aria_label(format!("Steer {}", work.title))
                        .disabled(busy || pending)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.compose(Some(id), window, cx)
                        })),
                )
                .child(
                    action(SharedString::from(format!("stop-{id}")), "Stop")
                        .aria_label(format!("Stop {}", work.title))
                        .disabled(busy || pending)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.queue_dot_command(Some(id), true, window, cx)
                        })),
                )
            })
            .when(
                link.is_some() || (codex && work.status == Status::Ready),
                |row| {
                    row.child(
                        action(
                            SharedString::from(format!("open-{id}")),
                            if self.dot_detail == Some(id) {
                                "Close"
                            } else {
                                "Open"
                            },
                        )
                        .aria_label(format!("Open {}", work.title))
                        .tooltip(ui::Tooltip::text(
                            link.as_ref()
                                .map(|url| url.to_string())
                                .unwrap_or_else(|| "Open Codex result".into()),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(link) = &link {
                                cx.open_url(link.as_str())
                            } else {
                                this.dot_detail = (this.dot_detail != Some(id)).then_some(id);
                                cx.notify();
                            }
                        })),
                    )
                },
            )
    }

    fn background_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = self.background.prep || self.background.followups;
        let colors = cx.theme().colors();
        let heading = action(
            "background-settings",
            if self.background_edit {
                "▾ Background work"
            } else {
                "▸ Background work"
            },
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.background_edit = !this.background_edit;
            if this.background_edit {
                match codex_work::grants::Grants::load(&this.dot_root) {
                    Ok(grants) => {
                        this.research_sources = grants.sources(&this.dot_root);
                        this.grants = grants;
                    }
                    Err(error) => this.error = Some(error.to_string()),
                }
            }
            cx.notify();
        }));
        let mut panel = v_flex()
            .gap_1()
            .child(h_flex().justify_between().child(heading).child(
                small(if active { "On" } else { "Off" }).color(if active {
                    Color::Accent
                } else {
                    Color::Muted
                }),
            ));
        if !self.background_edit {
            return panel;
        }
        let group = || {
            v_flex()
                .w_full()
                .rounded_lg()
                .bg(colors.element_background)
                .px_2()
                .py_1()
        };
        panel = panel.child(
            group().child(self.background_switch(true, cx)).child(
                div()
                    .border_t_1()
                    .border_color(colors.border_variant)
                    .child(self.background_switch(false, cx)),
            ),
        );
        if self.background.followups {
            panel = panel.child(self.followup_preferences(cx));
        }
        panel = panel.child(
            h_flex()
                .justify_between()
                .child(
                    action(
                        "manage-research",
                        if self.show_research {
                            "▾ Follow-up connectors"
                        } else {
                            "▸ Follow-up connectors"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_research = !this.show_research;
                        cx.notify();
                    })),
                )
                .child(small(format!(
                        "{} enabled",
                        self.research_sources
                            .iter()
                            .filter(|(name, available)| *available
                                && self.grants.access(name).is_some())
                            .count()
                    ))),
        );
        if self.show_research {
            panel = panel.child(group().gap_1().child(self.research_controls(cx)));
        }
        if let Some((runs, tokens, limit)) =
            self.dot_inbox.as_ref().and_then(|inbox| inbox.run_usage)
        {
            let cap = limit.map_or_else(
                || "No limit".to_string(),
                |limit| format!("{limit} per day"),
            );
            panel = panel.child(
                group().child(
                    h_flex()
                        .justify_between()
                        .child(
                            v_flex()
                                .child(
                                    Label::new(format!(
                                        "{runs} {} today",
                                        if runs == 1 { "run" } else { "runs" }
                                    ))
                                    .size(LabelSize::Small),
                                )
                                .child(small(format!("{tokens} reported tokens"))),
                        )
                        .child(
                            action("daily-run-cap", cap)
                                .style(ButtonStyle::Filled)
                                .aria_label("Change daily Codex run limit")
                                .tooltip(ui::Tooltip::text(
                                    "Every attempt counts. Resets at local midnight.",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match codex_work::durability::Usage::cycle(&this.dot_root) {
                                        Ok(_) => this.error = None,
                                        Err(error) => this.error = Some(error.to_string()),
                                    }
                                    cx.notify();
                                })),
                        ),
                ),
            );
        }
        panel.child(
            h_flex()
                .justify_between()
                .child(small("This Brain · Uses Codex"))
                .child(
                    action("open-myman-meeting", "MyMan notes ↗")
                        .aria_label("Open latest MyMan meeting notes")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let brain = this.brain.clone();
                            cx.spawn(async move |this, cx| {
                                let path = cx
                                    .background_spawn(async move {
                                        MyMan::detect_for(brain.as_deref())
                                            .context("Set up the MyMan export folder first.")?
                                            .latest_transcript()
                                    })
                                    .await;
                                this.update(cx, |this, cx| {
                                    match path {
                                        Ok(path) => cx.open_with_system(&path),
                                        Err(error) => this.error = Some(error.to_string()),
                                    }
                                    cx.notify();
                                })
                                .log_err();
                            })
                            .detach();
                        })),
                ),
        )
    }

    fn research_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        use codex_work::grants::{Access, Grants};
        let mut panel = v_flex().gap_1().child(small(
            "Review asks before each call. Auto-read allows short queries. Changes always ask.",
        ));
        if self.research_sources.is_empty() {
            panel = panel.child(small("Connect a server in Codex to enable research."));
        }
        for (name, available) in &self.research_sources {
            let current = self.grants.access(name);
            let mut row = h_flex().gap_0p5().child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(name.clone()).size(LabelSize::Small).truncate()),
            );
            for (label, access) in [
                ("Off", None),
                ("Review", Some(Access::Review)),
                ("Auto-read", Some(Access::Research)),
            ] {
                if !available && access.is_some() {
                    continue;
                }
                let name = name.clone();
                row = row.child(
                    action(SharedString::from(format!("grant-{name}-{label}")), label)
                        .aria_label(format!("{name} · {label}"))
                        .toggle_state(current == access)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match Grants::set(&this.dot_root, &name, access) {
                                Ok(grants) => {
                                    this.research_sources = grants.sources(&this.dot_root);
                                    this.grants = grants;
                                    this.error = None;
                                }
                                Err(error) => this.error = Some(error.to_string()),
                            }
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(row);
        }
        panel
    }

    fn background_switch(&self, prep: bool, cx: &Context<Self>) -> impl IntoElement {
        let (name, icon, active, detail) = if prep {
            (
                "Auto-prep",
                IconName::BrainzCalendar,
                self.background.prep,
                "10 min before meetings · Title, time and Brain excerpts. Clears at meeting end.",
            )
        } else {
            (
                "Meeting follow-ups",
                IconName::Sparkle,
                self.background.followups,
                "Draft from up to 3,500 characters of notes. Ask when unsure. Clears in 24h.",
            )
        };
        h_flex()
            .py_2()
            .gap_2()
            .child(Icon::new(icon).size(IconSize::Small).color(if active {
                Color::Accent
            } else {
                Color::Muted
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(name).size(LabelSize::Small))
                    .child(small(detail)),
            )
            .child(
                ui::Switch::new(name, active.into())
                    .tab_index(0_isize)
                    .aria_label(name)
                    .aria_description(detail)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match proactive::Settings::toggle(&this.dot_root, prep) {
                            Ok(settings) => {
                                this.background = settings;
                                this.error = None;
                            }
                            Err(error) => this.error = Some(error.to_string()),
                        }
                        cx.notify();
                    })),
            )
    }

    fn apply_preference(&mut self, choice: proactive::Choice, cx: &mut Context<Self>) {
        match proactive::Settings::change(&self.dot_root, choice) {
            Ok(settings) => {
                self.background = settings;
                self.error = None;
                self.dot_feedback = Some("Follow-up settings saved for this Brain.");
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify()
    }

    fn followup_preferences(&self, cx: &Context<Self>) -> impl IntoElement {
        use proactive::Choice;
        let prefs = &self.background.preferences;
        v_flex()
            .child(small("Follow-ups per day · Local quiet hours"))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        action("suggestion-cap", format!("Limit · {}", prefs.limit())).on_click(
                            cx.listener(|this, _, _, cx| this.apply_preference(Choice::Limit, cx)),
                        ),
                    )
                    .child(
                        action("quiet", format!("Quiet · {}", prefs.quiet_label())).on_click(
                            cx.listener(|this, _, _, cx| this.apply_preference(Choice::Hours, cx)),
                        ),
                    )
                    .child(action("clear-rules", "Reset learning").on_click(
                        cx.listener(|this, _, _, cx| this.apply_preference(Choice::Reset, cx)),
                    )),
            )
    }

    fn pattern_controls(&self, work: &Work, cx: &Context<Self>) -> impl IntoElement {
        use proactive::{Choice, Rule};
        let id = work.id;
        v_flex()
            .child(small("Similar requests · Future private drafts only"))
            .child(
                h_flex().gap_1().children(
                    [
                        ("Always draft", Rule::Always),
                        ("Ask first", Rule::Ask),
                        ("Never suggest", Rule::Never),
                    ]
                    .into_iter()
                    .map(|(label, rule)| {
                        action(SharedString::from(format!("{label}-{id}")), label)
                            .aria_label(format!("{label} for requests like {}", work.title))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.apply_preference(Choice::Set(id, rule), cx)
                            }))
                    }),
                ),
            )
    }

    fn permission_row(&self, work: &Work, busy: bool, cx: &Context<Self>) -> impl IntoElement {
        let id = work.id;
        let mut panel = v_flex().gap_1();
        if let Some((token, arguments)) = &work.approval {
            let token = *token;
            let suggestion = work.temporary_until.is_some() && arguments.is_empty();
            if !arguments.is_empty() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("arguments-{id}")))
                        .max_h(px(130.))
                        .overflow_y_scroll()
                        .child(small(arguments.clone()).color(Color::Default)),
                );
            }
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        action(
                            SharedString::from(format!("permit-{id}")),
                            if suggestion {
                                "Start draft"
                            } else {
                                "Allow once"
                            },
                        )
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Err(error) = codex_work::approve(&this.dot_root, id, token) {
                                this.error = Some(error.to_string())
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        action(
                            SharedString::from(format!("deny-{id}")),
                            if suggestion { "Dismiss" } else { "Deny" },
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if suggestion {
                                    if let Err(error) = proactive::dismiss(&this.dot_root, id) {
                                        this.error = Some(error.to_string())
                                    }
                                } else {
                                    this.queue_dot_command(Some(id), true, window, cx)
                                }
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
        panel
    }

    pub(super) fn render_workbench(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut panel = v_flex()
            .gap_1()
            .w_full()
            .child(self.ask_panel(cx))
            .child(self.project_row(cx));
        if let Some(error) = &self.dot_error {
            panel = panel.child(small(error.clone()).color(Color::Error));
        }
        let Some(inbox) = &self.dot_inbox else {
            return panel.child(small("Checking work connection…"));
        };
        let busy = self.dot_submitting || self.dot_error.is_some() || !self.dot_online;
        let tasks: Vec<_> = inbox
            .items
            .iter()
            .filter(|work| self.projects.includes(work.project_id.as_deref()))
            .collect();
        let count = |status| tasks.iter().filter(|work| work.status == status).count();
        let codex = inbox.mode == DotMode::Codex;
        let face_for = |work: &Work| {
            let face = cx.try_global::<MenuState>()?.worker_faces.get(work.id)?;
            let motion = self.worker_motion.filter(|motion| {
                motion.id == work.id
                    && work.status == Status::Working
                    && self.dot_online
                    && !cx.reduce_motion()
            });
            Some(face.portrait(motion))
        };
        let running = self.running_workers(cx);
        const CARD_WIDTH: Pixels = px(163.);
        const CARD_GAP: Pixels = px(4.);
        let mut crew = h_flex().gap_1();
        let state = cx.try_global::<MenuState>();
        for (slot, face) in worker_faces::FACES.into_iter().enumerate() {
            let portrait = face.portrait(None);
            let assignment = running.iter().enumerate().find(|(_, work)| {
                self.dot_online
                    && state.is_some_and(|state| state.worker_faces.position(work.id) == slot)
            });
            if let Some((index, work)) = assignment {
                let id = work.id;
                let label = portrait.label(work);
                crew = crew.child(
                    ui::ButtonLike::new(SharedString::from(format!("show-worker-{id}")))
                        .aria_label(label.clone())
                        .tooltip(ui::Tooltip::text(label))
                        .tab_index(0_isize)
                        .size(ButtonSize::None)
                        .width(px(28.))
                        .height(px(26.).into())
                        .toggle_state(self.selected_worker == Some(id) && self.dot_expanded)
                        .child(
                            portrait
                                .render(27.)
                                .debug_selector(move || format!("crew-portrait-{slot}")),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.dot_expanded = true;
                            // A collapsed strip has no layout yet. GPUI clamps the last card at the edge.
                            let x = (CARD_WIDTH + CARD_GAP) * index as f32;
                            this.worker_scroll.set_offset(gpui::point(-x, px(0.)));
                            this.selected_worker = Some(id);
                            cx.notify();
                        })),
                );
            } else {
                crew = crew.child(
                    h_flex()
                        .w(px(28.))
                        .h(px(26.))
                        .justify_center()
                        .opacity(0.48)
                        .debug_selector(move || format!("crew-idle-{slot}"))
                        .child(portrait.render(27.)),
                );
            }
        }
        let label = if self.dot_expanded {
            "▾ Crew"
        } else {
            "▸ Crew"
        };
        panel = panel
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        action("crew-toggle", label)
                            .aria_label("Toggle task list")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.dot_expanded = !this.dot_expanded;
                                cx.notify();
                            })),
                    )
                    .child(crew)
                    .child(action("new-task", "New task").disabled(busy).on_click(
                        cx.listener(|this, _, window, cx| this.compose(None, window, cx)),
                    )),
            )
            .when(!self.dot_online, |panel| {
                panel.child(small(if codex {
                    "Offline · Sign in via Chat"
                } else {
                    "Bridge offline · Last update"
                }))
            })
            .child(small(format!(
                "{} {} · {} needs you · {} ready{}",
                count(Status::Working),
                if self.dot_online {
                    "working"
                } else {
                    "last working"
                },
                count(Status::NeedsYou),
                count(Status::Ready),
                if count(Status::Queued) > 0 {
                    format!(" · {} queued", count(Status::Queued))
                } else {
                    String::new()
                }
            )));
        if codex && self.brain.is_some() {
            panel = panel.child(self.background_controls(cx));
        }
        if !self.dot_expanded {
            return panel;
        }
        if self.composing {
            let target = self
                .steering
                .and_then(|id| tasks.iter().find(|work| work.id == id));
            panel =
                panel
                    .child(small(
                        target
                            .map(|work| format!("Steer · {}", work.title))
                            .unwrap_or_else(|| {
                                format!(
                                    "New task · {}",
                                    self.projects
                                        .selected_pin()
                                        .map_or("Unassigned", |pin| pin.name.as_str())
                                )
                            }),
                    ))
                    .child(
                        h_flex()
                            .gap_1()
                            .child(div().flex_1().min_w_0().child(self.dot_editor.clone()))
                            .child(action("task-send", "Send").disabled(busy).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.queue_dot_command(this.steering, false, window, cx)
                                }),
                            ))
                            .child(action("task-cancel", "Cancel").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.composing = false;
                                    this.task_note = None;
                                    this.steering = None;
                                    cx.notify();
                                },
                            ))),
                    );
        }
        if codex
            && self.composing
            && self.steering.is_none()
            && self.task_note.is_none()
            && self.brain.is_some()
            && self.selected_connectors.is_empty()
        {
            panel = panel.child(small("Uses matching notes from this Brain."));
        }
        if codex && self.composing && self.steering.is_none() && !self.connectors.is_empty() {
            panel = panel
                .child(small(
                    "MCP · Optional for this task. Review each call in Needs you.",
                ))
                .child(
                    tile_strip("task-tools").children(self.connectors.iter().map(|name| {
                        let selected = self.selected_connectors.contains(name);
                        let name = name.clone();
                        action(
                            SharedString::from(format!("connector-{name}")),
                            format!("{} {name}", if selected { "✓" } else { "+" }),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if selected {
                                this.selected_connectors.retain(|other| other != &name);
                            } else {
                                this.selected_connectors.push(name.clone());
                            }
                            cx.notify();
                        }))
                    })),
                );
        }
        if codex
            && self.composing
            && self.steering.is_none()
            && let Some(note) = self
                .task_note
                .as_ref()
                .filter(|text| text.starts_with("Screenshot text\n"))
        {
            panel = panel
                .child(small(
                    "Review before Send · Only this text goes to Codex and task history",
                ))
                .child(
                    div()
                        .id("screenshot-preview")
                        .max_h(px(96.))
                        .overflow_y_scroll()
                        .child(small(note.clone()).color(Color::Default)),
                )
                .child(
                    action("remove-screenshot", "Remove screenshot text").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.task_note = None;
                            cx.notify();
                        },
                    )),
                );
        } else if codex
            && self.composing
            && self.steering.is_none()
            && let Some(path) = self
                .projects
                .selected_pin()
                .and_then(|pin| pin.target.as_ref())
            && path.extension().is_some_and(|ext| ext == "md")
        {
            let label = if self.task_note.is_some() {
                "Remove note"
            } else {
                "Attach saved note"
            };
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        action("task-attach", label)
                            .disabled(self.dot_submitting)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.task_note.take().is_none()
                                    && let Some(brain) = this.brain.as_deref()
                                    && let Some(target) = this
                                        .projects
                                        .selected_pin()
                                        .and_then(|pin| pin.target.as_deref())
                                {
                                    match crate::avatar_projects::note_text(brain, target) {
                                        Ok(text) => {
                                            this.task_note = Some(text);
                                            this.error = None;
                                        }
                                        Err(error) => this.error = Some(error.to_string()),
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(small(path.display().to_string()).truncate()),
                    ),
            );
            if let Some(text) = &self.task_note {
                panel = panel
                    .child(small("Included with this Codex task and its revisions"))
                    .child(
                        div()
                            .id("task-preview")
                            .max_h(px(92.))
                            .overflow_y_scroll()
                            .child(small(text.clone()).color(Color::Default)),
                    );
            }
        }
        if let Some(feedback) = self.dot_feedback {
            panel = panel.child(small(feedback));
        }
        let colors = cx.theme().colors();
        for work in tasks
            .iter()
            .filter(|work| work.status == Status::NeedsYou)
            .take(5)
        {
            let destination = if codex {
                "Answer via Steer"
            } else if work
                .review_url
                .as_deref()
                .and_then(dot_work::external)
                .is_some()
            {
                "Open review"
            } else {
                "Check source"
            };
            panel = panel.child(
                v_flex()
                    .border_l_2()
                    .border_color(colors.border)
                    .pl_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(face_for(work), |row, face| row.child(face.render(20.)))
                            .child(
                                small(format!(
                                    "Needs you · {} · {}",
                                    self.project_name(work),
                                    work.title
                                ))
                                .truncate(),
                            ),
                    )
                    .child(
                        Label::new(
                            work.decision
                                .clone()
                                .unwrap_or_else(|| work.milestone.clone()),
                        )
                        .size(LabelSize::Small),
                    )
                    .when_some(work.reason.clone(), |row, reason| row.child(small(reason)))
                    .child(self.permission_row(work, busy, cx))
                    .when(
                        work.temporary_until.is_some() && work.meeting_id.is_none(),
                        |row| row.child(self.pattern_controls(work, cx)),
                    )
                    .when(work.approval.is_none(), |row| {
                        row.child(
                            h_flex()
                                .justify_between()
                                .child(small(if self.dot_pending_stops.contains(&work.id) {
                                    "Stop requested"
                                } else {
                                    destination
                                }))
                                .child(self.work_actions(work, busy, cx)),
                        )
                    }),
            );
        }
        if codex && !self.composing && !inbox.highlights.is_empty() {
            panel = panel
                .child(small("From meetings · Check open items"))
                .children(
                    inbox
                        .highlights
                        .iter()
                        .map(|line| small(line.clone()).color(Color::Default).line_clamp(2)),
                );
        }
        let mut strip = tile_strip("workers")
            .gap(CARD_GAP)
            .track_scroll(&self.worker_scroll);
        let mut cards = 0;
        let queued = tasks
            .iter()
            .copied()
            .filter(|work| work.status == Status::Queued);
        let last_finished = tasks
            .iter()
            .copied()
            .find(|work| matches!(work.status, Status::Failed | Status::Stopped));
        for work in running.into_iter().chain(queued).chain(last_finished) {
            let card_index = cards;
            cards += 1;
            let status = if self.dot_pending_stops.contains(&work.id) {
                "Stop requested"
            } else if !self.dot_online && work.status.active() {
                "Offline"
            } else {
                work.status.label()
            };
            let milestone = if self.dot_changed.contains(&work.id) && !cx.reduce_motion() {
                dot_work::reveal(&work.milestone, self.dot_frame)
            } else {
                work.milestone.clone()
            };
            let project = self
                .projects
                .pins
                .iter()
                .find(|pin| Some(&pin.id) == work.project_id.as_ref());
            strip = strip.child(
                v_flex()
                    .debug_selector(move || format!("worker-card-{card_index}"))
                    .flex_none()
                    .w(CARD_WIDTH)
                    .rounded_lg()
                    .p_1p5()
                    .border_1()
                    .border_color(if self.selected_worker == Some(work.id) {
                        colors.text_accent
                    } else {
                        colors.border_variant
                    })
                    .bg(colors.element_background)
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(face_for(work), |row, face| row.child(face.render(34.)))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .when_some(project, |row, pin| {
                                                row.child(
                                                    div()
                                                        .flex_none()
                                                        .size(px(6.))
                                                        .rounded_full()
                                                        .bg(gpui::rgb(pin.rgb())),
                                                )
                                            })
                                            .child(small(self.project_name(work)).truncate()),
                                    )
                                    .child(
                                        small(work.worker.clone().unwrap_or_else(|| "Task".into()))
                                            .truncate(),
                                    ),
                            ),
                    )
                    .child(
                        Label::new(work.title.clone())
                            .size(LabelSize::Small)
                            .truncate(),
                    )
                    .child(
                        div()
                            .h(px(34.))
                            .overflow_hidden()
                            .child(small(milestone).color(Color::Default).line_clamp(2)),
                    )
                    .child(small(format!(
                        "{status} · {}",
                        age(work.updated_at.with_timezone(&Local), Local::now())
                    )))
                    .child(self.work_actions(work, busy, cx)),
            );
        }
        if cards > 0 {
            panel = panel.child(strip)
        }
        for work in tasks
            .iter()
            .filter(|work| work.status == Status::Ready && work.temporary_until.is_some())
        {
            if let Some(until) = work.temporary_until {
                panel = panel
                    .child(
                        h_flex()
                            .gap_1()
                            .when_some(face_for(work), |row, face| row.child(face.render(20.)))
                            .child(
                                small(format!(
                                    "{} · Until {}",
                                    work.title,
                                    until.with_timezone(&Local).format("%H:%M")
                                ))
                                .color(Color::Default),
                            ),
                    )
                    .child(self.work_actions(work, busy, cx));
                if self.dot_detail == Some(work.id) && work.meeting_id.is_none() {
                    panel = panel.child(self.pattern_controls(work, cx));
                }
                if self.dot_detail == Some(work.id)
                    && let Some(result) = work.result.clone()
                {
                    panel = panel
                        .child(
                            div()
                                .id(SharedString::from(format!("brief-{}", work.id)))
                                .max_h(px(190.))
                                .overflow_y_scroll()
                                .child(small(result.clone()).color(Color::Default)),
                        )
                        .child(
                            action(
                                SharedString::from(format!("copy-brief-{}", work.id)),
                                "Copy",
                            )
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(result.clone()))
                            }),
                        );
                }
            }
        }
        let tasks: Vec<_> = tasks
            .into_iter()
            .filter(|work| work.temporary_until.is_none())
            .collect();
        let count = |status| tasks.iter().filter(|work| work.status == status).count();
        if count(Status::Ready) > 0 {
            panel = panel.child(
                action(
                    "ready-list",
                    format!(
                        "{} Ready ({})",
                        if self.ready_expanded { "▾" } else { "▸" },
                        count(Status::Ready)
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ready_expanded = !this.ready_expanded;
                    cx.notify();
                })),
            );
            if self.ready_expanded {
                if count(Status::Ready) > 3 {
                    panel = panel.child(
                        action(
                            "all-ready",
                            if self.show_all_ready {
                                "Show latest three"
                            } else {
                                "Show all results"
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_all_ready = !this.show_all_ready;
                            cx.notify();
                        })),
                    );
                }
                for work in tasks
                    .iter()
                    .filter(|work| work.status == Status::Ready)
                    .take(if self.show_all_ready { tasks.len() } else { 3 })
                {
                    panel = panel.child(
                        h_flex()
                            .justify_between()
                            .gap_1()
                            .when_some(face_for(work), |row, face| row.child(face.render(20.)))
                            .child(
                                div().flex_1().min_w_0().child(
                                    small(format!("{} · {}", self.project_name(work), work.title))
                                        .truncate(),
                                ),
                            )
                            .child(self.work_actions(work, busy, cx)),
                    );
                    if self.dot_detail == Some(work.id) {
                        let result = work
                            .result
                            .clone()
                            .unwrap_or_else(|| work.milestone.clone());
                        panel = panel
                            .child(
                                div()
                                    .id(SharedString::from(format!("result-{}", work.id)))
                                    .max_h(px(165.))
                                    .overflow_y_scroll()
                                    .child(small(result.clone()).color(Color::Default)),
                            )
                            .child(
                                action(
                                    SharedString::from(format!("copy-{}", work.id)),
                                    "Copy result",
                                )
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(result.clone()))
                                }),
                            );
                    }
                }
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar_projects::Projects;
    use std::{cell::Cell, rc::Rc};

    #[gpui::test]
    async fn resume_reopens_the_saved_note_and_disconnected_prep_uses_the_workspace(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            cx.set_global(db::AppDatabase::test_new());
            workspace::AppState::test(cx);
            editor::init(cx);
        });
        let directory = tempfile::tempdir().expect("isolated settings");
        let brain = directory.path().canonicalize().expect("root");
        let notes = serde_json::json!({"Agenda.md":"Meeting","Draft.md":"Keep this draft"});
        let fs = project::FakeFs::new(cx.executor());
        fs.insert_tree(&brain, notes).await;
        std::fs::write(brain.join("Agenda.md"), "Meeting").expect("test note");
        let project = project::Project::test(fs, [brain.as_path()], cx).await;
        let mut host_app = cx.clone();
        let (host, host_cx) = host_app
            .add_window_view(|window, cx| workspace::MultiWorkspace::test_new(project, window, cx));
        let workspace = host.read_with(host_cx, |host, _| host.workspace().clone());
        let prompted = Rc::new(Cell::new(false));
        workspace.update(host_cx, |workspace, _| {
            let prompted = prompted.clone();
            workspace.register_action(move |_, _: &crate::prep::OpenClaudePrefilled, _, _| {
                prompted.set(true);
            });
        });
        let open = |name: &str, cx: &mut gpui::VisualTestContext| {
            workspace.update_in(cx, |workspace, window, cx| {
                workspace.open_abs_path(brain.join(name), Default::default(), window, cx)
            })
        };
        open("Agenda.md", host_cx).await.expect("agenda");
        let (menu, menu_cx) = cx.add_window_view(|window, cx| {
            MenuView::new(
                Some(brain.clone()),
                vec![],
                vec![],
                vec![],
                brain.join("dot-work"),
                false,
                false,
                window,
                cx,
            )
        });
        menu.update(menu_cx, |menu, cx| {
            menu.projects = Projects::load(&brain, Some(&brain)).expect("load pins");
            menu.projects.selected = Some("growth".into());
            menu.save_active(false, cx);
            assert!(menu.error.is_none(), "{:?}", menu.error);
        });
        open("Draft.md", host_cx).await.expect("other tab");
        menu.update(menu_cx, |menu, cx| {
            menu.projects = Projects::load(&brain, Some(&brain)).expect("reload pins");
            menu.projects.selected = Some("growth".into());
            menu.resume(cx).expect("resume");
        });
        menu_cx.run_until_parked();
        workspace.read_with(host_cx, |workspace, cx| {
            let path = workspace
                .active_item(cx)
                .and_then(|item| item.project_path(cx))
                .expect("active note");
            assert_eq!(
                workspace.project().read(cx).absolute_path(&path, cx),
                Some(brain.join("Agenda.md"))
            );
        });
        menu.update_in(menu_cx, |menu, window, cx| {
            menu.steps.push(NextStep {
                key: "prep-demo".into(),
                title: "Sample".into(),
                why: "Meeting".into(),
                button: "Prep",
                action: StepAction::Prep {
                    event_id: "codex".into(),
                    prompt: "Sample prep".into(),
                },
            });
            menu.run_step(0, window, cx);
        });
        menu_cx.run_until_parked();
        assert!(prompted.get());
        assert!(!brain.join("dot-work/outbox").exists());
    }
}
