use super::*;
use crate::{
    avatar_projects::{Change, checked_target},
    dot_work::{Status, Work},
};

enum RunAction {
    Retry,
    DeleteFailed,
    DeleteReady(DateTime<chrono::Utc>),
}

fn action(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>) -> Button {
    Button::new(id, label)
        .tab_index(0_isize)
        .size(ButtonSize::Compact)
        .label_size(LabelSize::Small)
}

fn small(text: impl Into<SharedString>) -> Label {
    Label::new(text).size(LabelSize::Small).color(Color::Muted)
}

fn request_summary(arguments: &str) -> String {
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_str(arguments) else {
        return arguments.into();
    };
    let mut lines = Vec::new();
    for key in [
        "to",
        "channel",
        "channel_id",
        "issueIdOrKey",
        "project",
        "repo",
        "url",
        "assignee",
        "title",
        "summary",
        "text",
        "body",
    ] {
        if let Some(value) = fields.remove(key) {
            lines.push(format!("{key}   {value}"));
        }
    }
    lines.extend(
        fields
            .into_iter()
            .map(|(key, value)| format!("{key}   {value}")),
    );
    if lines.is_empty() {
        return arguments.into();
    }
    lines.join("\n")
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
    pub(super) fn open_meeting_note(&self, note: &Path, cx: &mut Context<Self>) -> Result<()> {
        let root = self.brain.as_deref().context("Open this Brain first.")?;
        let relative = note.strip_prefix(root.canonicalize()?)?;
        self.open_brain_file(relative, cx)
    }

    pub(super) fn pinned_composer(&self, cx: &Context<Self>) -> AnyElement {
        if !self.composing {
            return self.command_center(cx);
        }
        let inbox = self.dot_inbox.as_ref();
        let full = inbox.is_some_and(|inbox| {
            inbox
                .items
                .iter()
                .filter(|work| worker_faces::running(work))
                .count()
                >= worker_faces::FACES.len()
        });
        let busy =
            self.dot_submitting || self.dot_error.is_some() || !self.dot_online || inbox.is_none();
        let slack = inbox.is_some_and(|inbox| inbox.mode == DotMode::Codex)
            && codex_work::mentions_slack(&self.dot_editor.read(cx).text(cx));
        let target = self.steering.and_then(|id| {
            inbox
                .into_iter()
                .flat_map(|inbox| &inbox.items)
                .find(|work| work.id == id)
        });
        v_flex()
            .gap_1()
            .w_full()
            .child(small(
                target
                    .map(|work| format!("Steer · {}", work.title))
                    .unwrap_or_else(|| {
                        format!(
                            "{} · {}",
                            self.requested_slot
                                .and_then(|slot| worker_faces::FACES.get(slot))
                                .map(|face| face.name())
                                .unwrap_or_else(|| if full {
                                    "Queue task".into()
                                } else {
                                    "Next available".into()
                                }),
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
                    .child(
                        action(
                            "task-send",
                            if full && self.steering.is_none() {
                                "Queue"
                            } else if slack {
                                "Draft"
                            } else if self.steering.is_some() {
                                "Update"
                            } else {
                                "Start"
                            },
                        )
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.queue_dot_command(this.steering, false, window, cx)
                        })),
                    )
                    .child(action("task-cancel", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.composing = false;
                            this.task_note = None;
                            this.task_meeting = None;
                            this.steering = None;
                            cx.notify();
                        },
                    ))),
            )
            .into_any_element()
    }

    pub(super) fn ask_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.ask.read(cx);
        let mut panel = v_flex().gap_1().w_full();
        if state.account.is_none()
            && !state.connecting
            && (!self.dot_online || self.command.quick_chat)
        {
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        action("ask-connect-claude", "Connect Claude")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(error) = brainz_ai::AvatarProvider::Claude.select() {
                                    this.error = Some(error.to_string());
                                    cx.notify();
                                    return;
                                }
                                this.ask.update(cx, |ask, cx| {
                                    ask.provider = brainz_ai::AvatarProvider::Claude;
                                    ask.connect("login", cx);
                                });
                            })),
                    )
                    .child(
                        action("ask-connect-codex", "Connect ChatGPT")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Err(error) = brainz_ai::AvatarProvider::Codex.select() {
                                    this.error = Some(error.to_string());
                                    cx.notify();
                                    return;
                                }
                                this.ask.update(cx, |ask, cx| {
                                    ask.provider = brainz_ai::AvatarProvider::Codex;
                                    ask.connect("login", cx);
                                });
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
        if let Some(message) = state.error {
            panel = panel.child(small(message).color(Color::Error));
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
        self.command.sources = Default::default();
        self.task_note = None;
        self.task_meeting = None;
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
        let target = self
            .projects
            .selected_pin()
            .and_then(|pin| pin.target.as_deref())
            .context("Save a note or canvas first.")?;
        self.open_brain_file(target, cx)
    }

    fn open_brain_file(&self, target: &std::path::Path, cx: &mut Context<Self>) -> Result<()> {
        let root = self.brain.as_deref().context("Open this Brain first.")?;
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
                    this.command.sources = Default::default();
                    this.composing = false;
                    this.task_note = None;
                    this.task_meeting = None;
                    this.assigning_project = None;
                    this.followup_options = None;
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
                        this.command.sources = Default::default();
                        this.composing = false;
                        this.task_note = None;
                        this.task_meeting = None;
                        this.assigning_project = None;
                        this.followup_options = None;
                        cx.notify();
                    })),
            );
        }
        let mut panel = v_flex()
            .debug_selector(|| "project-settings".into())
            .gap_0p5()
            .child(small("Projects"))
            .child(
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
                    .when(pin.target.is_some(), |row| {
                        row.child(action("resume-project", "Resume workspace").on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Err(error) = this.resume(cx) {
                                    this.error = Some(error.to_string());
                                    cx.notify();
                                }
                            }),
                        ))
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
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(link) = &link {
                                            cx.open_url(link.as_str());
                                        } else if let Some(id) = id {
                                            this.open_result(id, window, cx);
                                        }
                                    })),
                            )
                        },
                    ),
            );
        }
        panel
    }

    fn crew_suggestions(&self, cx: &Context<Self>) -> impl IntoElement {
        let mut row = tile_strip("crew-suggestions").gap_1();
        for (index, step) in self
            .steps
            .iter()
            .enumerate()
            .filter(|(_, step)| !matches!(step.action, StepAction::Prep { .. }))
            .take(2)
        {
            let title = step.title.clone();
            let key = step.key.clone();
            let instruction = match &step.action {
                StepAction::Claude { prompt } => prompt.clone(),
                _ => format!(
                    "Draft a first pass for this to-do using relevant Brain context. Keep the result private and leave the original to-do open. Task: {title}"
                ),
            };
            row = row.child(
                h_flex()
                    .flex_none()
                    .rounded_md()
                    .bg(cx.theme().colors().element_background)
                    .child(
                        ui::ButtonLike::new(("suggest-work", index))
                            .aria_label(format!("Review suggested task {title}"))
                            .tab_index(0_isize)
                            .size(ButtonSize::Compact)
                            .child(
                                h_flex()
                                    .debug_selector(move || format!("suggested-task-{index}"))
                                    .max_w(px(125.))
                                    .gap_1()
                                    .child(
                                        Icon::new(IconName::Sparkle)
                                            .size(IconSize::XSmall)
                                            .color(Color::Accent),
                                    )
                                    .child(div().min_w_0().child(
                                        Label::new(title).size(LabelSize::Small).truncate(),
                                    )),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.choose_worker(None, window, cx);
                                this.suggestion_key = Some(key.clone());
                                this.dot_editor.update(cx, |editor, cx| {
                                    editor.insert(&instruction, window, cx)
                                });
                            })),
                    )
                    .child(
                        IconButton::new(("skip-suggestion", index), IconName::Close)
                            .icon_size(IconSize::XSmall)
                            .tab_index(0_isize)
                            .aria_label(format!("Dismiss suggestion {}", step.title))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.dismiss_step(index, cx)),
                            ),
                    ),
            );
        }
        row
    }

    fn choose_worker(&mut self, slot: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composing {
            self.compose(None, window, cx);
        } else if self.steering.is_some() {
            return;
        }
        self.dot_expanded = true;
        self.requested_slot = slot;
        window.focus(&self.dot_editor.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn compose(
        &mut self,
        id: Option<uuid::Uuid>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.suggestion_key = None;
        self.composing = true;
        self.requested_slot = None;
        self.task_note = None;
        self.task_meeting = None;
        self.steering = id;
        self.dot_expanded = true;
        self.dot_editor
            .update(cx, |editor, cx| editor.set_text("", window, cx));
        window.focus(&self.dot_editor.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn project_name(&self, work: &Work) -> String {
        self.projects
            .pins
            .iter()
            .find(|pin| Some(&pin.id) == work.project_id.as_ref())
            .map(|pin| pin.name.clone())
            .unwrap_or_else(|| {
                if let Some(meeting) = &work.meeting
                    && !work.sections.is_empty()
                {
                    if meeting.key.starts_with("topic:") {
                        "Topic".into()
                    } else if work
                        .sections
                        .iter()
                        .all(|section| section.kind() == "Pre-meeting brief")
                    {
                        "Pre-meeting brief".into()
                    } else {
                        "Meeting brief".into()
                    }
                } else if work.is_live() {
                    "From the call".into()
                } else if work.prep_key.is_some()
                    || work.meeting_id.is_some()
                    || work.title.starts_with("Brief · ")
                {
                    "Meeting brief".into()
                } else if work.temporary_until.is_some() {
                    "Follow-up".into()
                } else {
                    "Task".into()
                }
            })
    }

    fn project_label(&self, work: &Work) -> impl IntoElement {
        let project = self
            .projects
            .pins
            .iter()
            .find(|pin| Some(&pin.id) == work.project_id.as_ref());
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
            .child(
                small(self.project_name(work))
                    .color(Color::Default)
                    .truncate(),
            )
    }

    fn assign_project(&mut self, id: uuid::Uuid, project: Option<String>, cx: &mut Context<Self>) {
        if !self.same_brain(cx) {
            self.error = Some("Brain changed. Reopen the avatar.".into());
        } else if let Err(error) = codex_work::assign_project(&self.dot_root, id, project.clone()) {
            self.error = Some(format!("Couldn't save project. {error}"));
        } else {
            self.assigning_project = None;
            if !self.projects.includes(project.as_deref()) {
                self.projects.selected = project.clone();
            }
            if let Some(inbox) = &mut self.dot_inbox {
                let series = inbox
                    .items
                    .iter()
                    .find(|work| work.id == id)
                    .and_then(|work| work.series_key.clone());
                for work in &mut inbox.items {
                    if work.id == id || series.is_some() && work.series_key == series {
                        work.project_id = project.clone();
                    }
                }
            }
        }
        cx.notify();
    }

    fn project_picker(&self, work: &Work, cx: &Context<Self>) -> impl IntoElement {
        let id = work.id;
        let mut choices = tile_strip("ready-projects").gap_0p5();
        for pin in &self.projects.pins {
            let project = pin.id.clone();
            choices = choices.child(
                action(
                    SharedString::from(format!("assign-{project}")),
                    pin.name.clone(),
                )
                .start_icon(
                    Icon::new(IconName::Circle)
                        .size(IconSize::XSmall)
                        .color(Color::Custom(gpui::rgb(pin.rgb()).into())),
                )
                .toggle_state(work.project_id.as_ref() == Some(&project))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.assign_project(id, Some(project.clone()), cx)
                })),
            );
        }
        v_flex()
            .gap_0p5()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div().min_w_0().flex_1().child(
                            small(format!(
                                "{} · {}",
                                if work.series_key.is_some() {
                                    "Meeting series"
                                } else {
                                    "This result"
                                },
                                work.title.strip_prefix("Brief · ").unwrap_or(&work.title)
                            ))
                            .color(Color::Default)
                            .truncate(),
                        ),
                    )
                    .child(action("cancel-project", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.assigning_project = None;
                            cx.notify();
                        },
                    ))),
            )
            .child(
                choices.child(action("clear-project", "No project").on_click(
                    cx.listener(move |this, _, _, cx| this.assign_project(id, None, cx)),
                )),
            )
    }

    fn run_action(&mut self, id: uuid::Uuid, action: RunAction, cx: &mut Context<Self>) {
        if self.dot_submitting {
            return;
        }
        let root = self.dot_root.clone();
        let delete = !matches!(action, RunAction::Retry);
        self.delete_ready = None;
        if !self.same_brain(cx) {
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
                .background_spawn({
                    let root = root.clone();
                    async move {
                        match action {
                            RunAction::DeleteReady(version) => {
                                codex_work::delete_ready(&root, id, version)
                            }
                            RunAction::DeleteFailed => codex_work::delete_failed(&root, id),
                            RunAction::Retry => codex_work::retry_failed(&root, id, brain),
                        }
                    }
                })
                .await;
            if delete && result.is_ok() {
                cx.update(|cx| result_note::close_deleted(&root, id, cx));
            }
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
        // Failed and stopped tasks, and one stuck stopping, can be retried
        // or deleted; a stuck one can only be deleted.
        if codex
            && matches!(
                work.status,
                Status::Failed | Status::Stopped | Status::Stopping
            )
            && work.temporary_until.is_none()
            && work.meeting_id.is_none()
        {
            let confirm = self.delete_task == Some(id);
            let stuck = work.status == Status::Stopping;
            let failed = work.status == Status::Failed;
            let connector = work.worker.as_deref().is_some_and(|worker| {
                worker.starts_with("Codex · ") || worker.starts_with("Claude · ")
            });
            return h_flex()
                .gap_1()
                .when(!stuck || confirm, |row| {
                    row.child(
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
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if confirm {
                                    this.delete_task = None;
                                    cx.notify();
                                } else if connector || !failed {
                                    this.compose(Some(id), window, cx);
                                } else {
                                    this.run_action(id, RunAction::Retry, cx);
                                }
                            },
                        )),
                    )
                })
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
                            this.run_action(id, RunAction::DeleteFailed, cx);
                        } else {
                            this.delete_task = Some(id);
                            cx.notify();
                        }
                    })),
                );
        }
        h_flex()
            .gap_0p5()
            .when(
                (work.temporary_until.is_some() || work.meeting_id.is_some())
                    && work.status != Status::Ready,
                |row| {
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
                },
            )
            .when(
                codex
                    && (work.meeting_id.is_none() || work.status == Status::Ready)
                    && matches!(
                        work.status,
                        Status::Ready | Status::Failed | Status::Stopped
                    ),
                |row| {
                    let ready = work.status == Status::Ready;
                    row.child(
                        action(
                            SharedString::from(format!("open-result-{id}")),
                            if ready { "Open" } else { "Retry" },
                        )
                        .start_icon(
                            Icon::new(if ready {
                                IconName::FileMarkdown
                            } else {
                                IconName::Pencil
                            })
                            .size(IconSize::XSmall),
                        )
                        .disabled(!ready && busy)
                        .aria_label(format!(
                            "{} {}",
                            if ready { "Open" } else { "Retry" },
                            work.title
                        ))
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                if ready {
                                    this.open_result(id, window, cx)
                                } else {
                                    this.compose(Some(id), window, cx)
                                }
                            },
                        )),
                    )
                },
            )
            .when(work.status.active(), |row| {
                row.child(
                    action(
                        SharedString::from(format!("steer-{id}")),
                        if work.status == Status::NeedsYou {
                            "Answer"
                        } else {
                            "Steer"
                        },
                    )
                    .start_icon(Icon::new(IconName::Pencil).size(IconSize::XSmall))
                    .aria_label(format!("Steer {}", work.title))
                    .disabled(busy || pending)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.compose(Some(id), window, cx)),
                    ),
                )
                .child(
                    action(SharedString::from(format!("stop-{id}")), "Stop")
                        .start_icon(Icon::new(IconName::Stop).size(IconSize::XSmall))
                        .aria_label(format!("Stop {}", work.title))
                        .disabled(busy || pending)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.queue_dot_command(Some(id), true, window, cx)
                        })),
                )
            })
            .when_some(
                link.filter(|_| work.status != Status::Ready),
                |row, link| {
                    row.child(
                        action(SharedString::from(format!("open-{id}")), "Open")
                            .aria_label(format!("Open {}", work.title))
                            .on_click(move |_, _, cx| cx.open_url(link.as_str())),
                    )
                },
            )
    }

    fn background_button(&self, cx: &Context<Self>) -> impl IntoElement {
        IconButton::new("background-settings", IconName::BrainzSettings)
            .tab_index(0_isize)
            .aria_label("Crew settings")
            .tooltip(ui::Tooltip::text("Projects, automation and access"))
            .toggle_state(self.background_edit)
            .on_click(cx.listener(|this, _, _, cx| {
                this.background_edit = !this.background_edit;
                this.library = false;
                if !this.background_edit {
                    this.projects.selected = None;
                    this.command.sources = Default::default();
                    this.projects.editing = false;
                } else if this
                    .dot_inbox
                    .as_ref()
                    .is_some_and(|inbox| inbox.mode == DotMode::Codex)
                {
                    match codex_work::grants::Grants::load(&this.dot_root) {
                        Ok(grants) => {
                            this.research_sources = grants.sources(&this.dot_root);
                            this.grants = grants;
                        }
                        Err(error) => this.error = Some(error.to_string()),
                    }
                }
                cx.notify();
            }))
    }

    fn background_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let colors = cx.theme().colors();
        let mut panel = v_flex().gap_1().child(small("Background work"));
        if self.brain.is_some()
            && self
                .dot_inbox
                .as_ref()
                .is_some_and(|inbox| inbox.mode == DotMode::Codex)
        {
            panel = panel.child(
                action("open-discovery", "Product discovery")
                    .end_icon(Icon::new(IconName::ChevronRight).size(IconSize::XSmall))
                    .tooltip(ui::Tooltip::text(
                        "Choose sources and priorities for this project",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let Some(brain) = this.brain.as_deref() else {
                            return;
                        };
                        if !this.same_brain(cx) {
                            return;
                        }
                        let opened = codex_work::meeting::discovery(
                            &this.dot_root,
                            brain,
                            this.projects.selected.clone(),
                        )
                        .and_then(|work| {
                            let key = work
                                .sections
                                .iter()
                                .find(|part| part.kind() == "Discovery")
                                .context("Missing focus")?
                                .key
                                .clone();
                            let id = work.id;
                            let face = cx
                                .default_global::<MenuState>()
                                .worker_faces
                                .result_face(id);
                            result_note::show_result(
                                this.dot_root.clone(),
                                work,
                                "Discovery".into(),
                                face,
                                true,
                                window.display(cx).map(|display| display.id()),
                                cx,
                            )?;
                            result_note::jump_to_section(&this.dot_root, id, &key, cx);
                            Ok(())
                        });
                        if let Err(error) = opened {
                            this.error = Some(error.to_string());
                        }
                        cx.notify();
                    })),
            );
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
                            "▾ Connector access"
                        } else {
                            "▸ Connector access"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_research = !this.show_research;
                        cx.notify();
                    })),
                )
                .child(small(if self.research_sources.is_empty() {
                    "None configured"
                } else if self
                    .research_sources
                    .iter()
                    .any(|(name, current)| !current || self.grants.access(name).is_none())
                {
                    "Custom"
                } else {
                    "From Brainz"
                })),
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
                                .aria_label("Change daily worker run limit")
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
                .child(small(format!(
                    "This Brain · {}",
                    brainz_ai::AvatarProvider::current().name()
                )))
                .child(
                    action("open-latest-meeting", "Meeting notes ↗")
                        .aria_label("Open latest local meeting notes")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let brain = this.brain.clone();
                            cx.spawn(async move |this, cx| {
                                let path = cx
                                    .background_spawn(async move {
                                        native_capture::latest_transcript(brain.as_deref())
                                            .context("No local meeting transcript yet.")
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
            "Auto-read covers limited reads. To write to GitHub or Jira, use Actions and approve each change in Needs you.",
        ));
        panel = panel.child(
            action("connected-prep", "Research before meetings")
                .toggle_state(self.background.connected_prep)
                .tooltip(ui::Tooltip::text(
                    "Allow up to three searches of Auto-read MCP sources using the meeting topic.",
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.same_brain(cx) {
                        this.apply_preference(proactive::Choice::ConnectedPrep, cx);
                    }
                })),
        );
        if !self
            .research_sources
            .iter()
            .any(|(name, _)| !name.starts_with("brainz:"))
        {
            panel = panel.child(small("Add sources in Brainz → Connectors for Codex."));
        }
        for (name, available) in &self.research_sources {
            let current = if *available {
                self.grants.access(name)
            } else {
                None
            };
            let mut row = h_flex().gap_0p5().child(
                div().flex_1().min_w_0().child(
                    Label::new(codex_work::integrations::label(name).to_owned())
                        .size(LabelSize::Small)
                        .truncate(),
                ),
            );
            for (label, access) in [
                ("Off", None),
                ("Review", Some(Access::Review)),
                ("Auto-read", Some(Access::Research)),
            ] {
                if (!available || name == "brainz:browser") && access == Some(Access::Research) {
                    continue;
                }
                let label = if !available && access == Some(Access::Review) {
                    "Reconnect"
                } else {
                    label
                };
                let name = name.clone();
                row = row.child(
                    action(SharedString::from(format!("grant-{name}-{label}")), label)
                        .aria_label(format!("{name} · {label}"))
                        .toggle_state(current == access)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.same_brain(cx) {
                                this.error = Some("Brain changed. Reopen the avatar.".into());
                                cx.notify();
                                return;
                            }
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
                "30 min before meetings · Title, time and Brain excerpts. Clears at meeting end.",
            )
        } else {
            (
                "Meeting follow-ups",
                IconName::Sparkle,
                self.background.followups,
                "New meeting notes · Up to 3,500 characters. Drafts expire in 24h.",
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
                div().debug_selector(move || name.into()).child(
                    ui::Switch::new(name, active.into())
                        .tab_index(0_isize)
                        .aria_label(name)
                        .aria_description(detail)
                        .on_click(cx.listener(move |this, state: &ui::ToggleState, _, cx| {
                            cx.stop_propagation();
                            if !this.same_brain(cx) {
                                this.error = Some("Brain changed. Reopen the avatar.".into());
                                cx.notify();
                                return;
                            }
                            match proactive::Settings::set_enabled(
                                &this.dot_root,
                                prep,
                                *state == ui::ToggleState::Selected,
                            ) {
                                Ok(settings) => {
                                    this.background = settings;
                                    this.error = None;
                                }
                                Err(error) => this.error = Some(error.to_string()),
                            }
                            cx.notify();
                        })),
                ),
            )
    }

    fn apply_preference(&mut self, choice: proactive::Choice, cx: &mut Context<Self>) {
        match proactive::Settings::change(&self.dot_root, choice) {
            Ok(settings) => {
                self.background = settings;
                self.error = None;
                self.dot_feedback = Some("Background settings saved for this Brain.");
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify()
    }

    fn followup_preferences(&self, cx: &Context<Self>) -> impl IntoElement {
        use proactive::Choice;
        let prefs = &self.background.preferences;
        v_flex()
            .child(small("Drafts appear in Ready. Questions go to Needs you."))
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        action("suggestion-cap", format!("{} per day", prefs.limit())).on_click(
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
            if !arguments.is_empty() {
                panel = panel.child(
                    div()
                        .id(SharedString::from(format!("arguments-{id}")))
                        .max_h(px(88.))
                        .overflow_y_scroll()
                        .rounded_lg()
                        .px_2()
                        .py_1()
                        .bg(cx.theme().colors().element_background)
                        .child(small(request_summary(arguments)).color(Color::Default)),
                );
            }
            let project = self.project_name(work);
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .child(
                        action(
                            SharedString::from(format!("permit-{id}-{token}")),
                            "Approve",
                        )
                        .style(ButtonStyle::Filled)
                        .aria_label(format!("Approve once for {}", work.title))
                        .disabled(busy)
                        .tooltip(ui::Tooltip::text("Approve this request once"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.same_brain(cx) {
                                this.error = Some("Switch back to the original Brain.".into());
                            } else if let Err(error) =
                                codex_work::approve(&this.dot_root, id, token)
                            {
                                this.error = Some(error.to_string());
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        action(SharedString::from(format!("deny-{id}-{token}")), "Deny")
                            .disabled(self.dot_submitting)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(error) = codex_work::deny(&this.dot_root, id, token) {
                                    this.error = Some(error.to_string());
                                }
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        action(SharedString::from(format!("open-{id}-{token}")), "Open")
                            .tooltip(ui::Tooltip::text(
                                "Review the full request in its agent artifact",
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if !this.same_brain(cx) {
                                    return;
                                }
                                let root = this.dot_root.clone();
                                let face = cx
                                    .default_global::<MenuState>()
                                    .worker_faces
                                    .result_face(id);
                                let display = window.display(cx).map(|display| display.id());
                                if let Err(error) = codex_work::approval_document(&root, id, token)
                                    .and_then(|work| {
                                        result_note::show_result(
                                            root,
                                            work,
                                            project.clone(),
                                            face,
                                            true,
                                            display,
                                            cx,
                                        )
                                    })
                                {
                                    this.error = Some(error.to_string());
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        panel
    }

    fn decision_card(
        &self,
        work: &Work,
        decisions: &[&Work],
        position: usize,
        busy: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let face = cx
            .try_global::<MenuState>()
            .and_then(|state| state.worker_faces.get(work.id))
            .map(|face| face.portrait(None));
        let colors = cx.theme().colors();
        let mut header = h_flex()
            .gap_1()
            .child(
                Label::new("Needs you")
                    .size(LabelSize::Small)
                    .color(Color::Accent),
            )
            .child(div().flex_1());
        if decisions.len() > 1 {
            header = header.child(small(format!("{} of {}", position + 1, decisions.len())));
            for (label, icon, target) in [
                (
                    "Previous",
                    IconName::ChevronLeft,
                    position
                        .checked_sub(1)
                        .and_then(|index| decisions.get(index))
                        .or_else(|| decisions.last()),
                ),
                (
                    "Next",
                    IconName::ChevronRight,
                    decisions.get(position + 1).or_else(|| decisions.first()),
                ),
            ] {
                let Some(target) = target else { continue };
                let target = target.id;
                header = header.child(
                    div()
                        .debug_selector(move || format!("decision-{label}"))
                        .child(
                            IconButton::new(SharedString::from(format!("decision-{label}")), icon)
                                .aria_label(format!("{label} decision"))
                                .tab_index(0_isize)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_decision = Some(target);
                                    cx.notify();
                                })),
                        ),
                );
            }
        }
        v_flex()
            .debug_selector(|| "decision-card".into())
            .id("needs-you")
            .anchor_scroll(Some(self.decision_anchor.clone()))
            .rounded(px(18.))
            .border_1()
            .border_color(colors.text_accent.opacity(0.23))
            .bg(colors.text_accent.opacity(0.07))
            .p_3()
            .gap_1()
            .child(header)
            .child(
                h_flex()
                    .gap_1()
                    .when_some(face, |row, face| row.child(face.render(20.)))
                    .child(div().min_w_0().flex_1().child(
                        small(format!("{} · {}", self.project_name(work), work.title)).truncate(),
                    )),
            )
            .child(
                Label::new(
                    work.decision
                        .clone()
                        .unwrap_or_else(|| work.milestone.clone()),
                )
                .size(LabelSize::Default)
                .weight(gpui::FontWeight::SEMIBOLD),
            )
            .when_some(work.reason.clone(), |row, reason| row.child(small(reason)))
            .child(self.permission_row(work, busy, cx))
            .when(
                self.show_cards && work.temporary_until.is_some() && work.meeting_id.is_none(),
                |row| row.child(self.pattern_controls(work, cx)),
            )
            .when(work.approval.is_none(), |row| {
                row.child(
                    h_flex()
                        .justify_between()
                        .when(self.dot_pending_stops.contains(&work.id), |row| {
                            row.child(small("Stop requested"))
                        })
                        .child(self.work_actions(work, busy, cx)),
                )
            })
    }

    fn recent_work(&self, tasks: &[&Work], cx: &Context<Self>) -> impl IntoElement {
        let mut list = v_flex().w_full().gap_1();
        let mut shown = 0;
        let mut more = false;
        // Running workers are in slot order, other groups in inbox order.
        let group = |status| tasks.iter().copied().filter(move |w| w.status == status);
        let slots = self
            .running_workers(cx)
            .into_iter()
            .chain(group(Status::Queued))
            .chain(group(Status::Waiting))
            .chain(
                tasks
                    .iter()
                    .copied()
                    .filter(|w| matches!(w.status, Status::Failed | Status::Stopped)),
            )
            .chain(group(Status::Ready))
            .enumerate()
            .map(|(index, work)| (work.id, index))
            .collect::<std::collections::HashMap<_, _>>();
        let mut meetings = HashSet::new();
        let mut conversations = HashSet::new();
        let unread = |work: &Work| {
            cx.try_global::<MenuState>().is_some_and(|state| {
                let version = (work.id, work.updated_at);
                state.attention.ready.contains(&version) && !state.viewed.contains(&version)
            })
        };
        let mut ordered = tasks
            .iter()
            .copied()
            .filter(|item| item.status != Status::NeedsYou)
            .collect::<Vec<_>>();
        ordered.sort_by_key(|work| {
            let priority = if work
                .sections
                .iter()
                .any(|part| part.watch.as_ref().is_some_and(|watch| watch.attention))
            {
                0
            } else if unread(work)
                || (work.status == Status::Failed
                    && work.updated_at > chrono::Utc::now() - chrono::Duration::hours(24))
            {
                1
            } else if work.status.active() {
                2
            } else {
                3
            };
            (priority, std::cmp::Reverse(work.updated_at))
        });
        for (i, work) in ordered.into_iter().enumerate() {
            // A reply and its document share one entry, even during a run.
            let mut open_id = work.id;
            if let Some(meeting) = &work.meeting {
                if !meetings.insert(&meeting.key) {
                    continue;
                }
                if let Some(parent) = tasks.iter().find(|p| codex_work::meeting::same(p, meeting)) {
                    open_id = parent.id;
                }
            }
            if !conversations.insert(open_id) {
                continue;
            }
            if !self.all_work && shown >= 3 {
                more = true;
                break;
            }
            shown += 1;
            let id = work.id;
            let ready = work.status == Status::Ready;
            let at = work.updated_at.with_timezone(&Local);
            let face = if work.meeting.is_some() {
                codex_work::specialists::Role::Meetings.face()
            } else {
                cx.try_global::<MenuState>()
                    .map(|state| state.worker_faces.result_face(id))
                    .unwrap_or(worker_faces::FACES[4])
            };
            let unread = unread(work);
            let signal = work.sections.iter().find_map(|part| {
                let watch = part.watch.as_ref()?;
                if watch.attention {
                    Some((
                        part.key.clone(),
                        watch
                            .findings
                            .iter()
                            .find(|finding| finding.priority)?
                            .theme
                            .clone(),
                    ))
                } else {
                    None
                }
            });
            let reviewer = work
                .worker
                .as_deref()
                .and_then(|worker| worker.split_once(" + "))
                .filter(|_| work.status == Status::Working || work.suggestion.is_some())
                .and_then(|(_, name)| {
                    codex_work::specialists::Role::ALL
                        .into_iter()
                        .find(|role| role.name() == name)
                });
            let title = work
                .meeting
                .as_ref()
                .map_or_else(|| work.title.clone(), |m| m.title.clone());
            let (title, caption) = if let Some((_, theme)) = &signal {
                (theme.clone(), format!("New signal · {title}"))
            } else if ready {
                let stamp = age(at, Local::now());
                (
                    title,
                    if unread {
                        format!("New · {stamp}")
                    } else {
                        stamp
                    },
                )
            } else if work.status == Status::Failed {
                (title, "Blocked · Review details".to_owned())
            } else {
                (
                    title,
                    format!("{} · {}", work.status.label(), work.milestone),
                )
            };
            let index = slots.get(&id).copied().unwrap_or(i);
            let details = move |this: &mut Self, cx: &mut Context<Self>| {
                this.show_cards = true;
                this.selected_worker = Some(id);
                this.worker_scroll
                    .set_offset(point(-px(167.) * (index as f32), px(0.)));
                cx.notify();
            };
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("recent-{id}")))
                    .debug_selector(move || format!("recent-{i}"))
                    .rounded_lg()
                    .p_2()
                    .gap_3()
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().colors().element_hover))
                    .child(
                        h_flex()
                            .w(px(40.))
                            .justify_center()
                            .child(face.portrait(None).render(if reviewer.is_some() {
                                26.
                            } else {
                                34.
                            }))
                            .when_some(reviewer, |row, role| {
                                row.child(
                                    div()
                                        .ml(px(-9.))
                                        .mt_2()
                                        .child(role.face().portrait(None).render(26.)),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Label::new(title)
                                    .weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate(),
                            )
                            .child(
                                small(caption)
                                    .when(work.status == Status::Failed, |label| {
                                        label.color(Color::Warning)
                                    })
                                    .truncate(),
                            ),
                    )
                    .when(
                        work.status == Status::Queued
                            || work.status == Status::Working
                            || work.status == Status::Failed,
                        |row| {
                            row.child(
                                Icon::new(match work.status {
                                    Status::Queued => IconName::Clock,
                                    Status::Failed => IconName::Warning,
                                    _ => IconName::ArrowRight,
                                })
                                .size(IconSize::XSmall)
                                .color(
                                    if work.status == Status::Failed {
                                        Color::Error
                                    } else {
                                        Color::Muted
                                    },
                                ),
                            )
                        },
                    )
                    .when(unread, |row| {
                        row.child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(cx.theme().colors().text_accent),
                        )
                    })
                    .child(
                        IconButton::new(("details", i), IconName::Ellipsis)
                            .aria_label("Show work details")
                            .tooltip(ui::Tooltip::text("Show details and actions"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                details(this, cx);
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if ready || open_id != id {
                            this.open_result(open_id, window, cx);
                            if let Some((key, _)) = &signal {
                                result_note::jump_to_section(&this.dot_root, open_id, key, cx);
                            }
                        } else {
                            details(this, cx);
                        }
                    })),
            );
        }
        if more || self.all_work && shown > 3 {
            list = list.child(
                action(
                    "more-work",
                    if self.all_work {
                        "Show less"
                    } else {
                        "All work"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.all_work = !this.all_work;
                    cx.notify();
                })),
            );
        }
        list
    }

    fn decision_history(&self, tasks: &[&Work], cx: &Context<Self>) -> Option<AnyElement> {
        let today = Local::now().date_naive();
        let mut records = tasks
            .iter()
            .filter(|work| work.status == Status::Ready)
            .flat_map(|work| {
                work.sections.iter().filter_map(move |part| {
                    part.review_on.map(|day| (part.done, day, work.id, part))
                })
            })
            .collect::<Vec<_>>();
        if records.is_empty() {
            return None;
        }
        records.sort_by_key(|(done, day, _, part)| {
            (
                *done,
                !part.watch.as_ref().is_some_and(|watch| watch.attention),
                *day,
            )
        });
        let changes = records
            .iter()
            .filter(|(_, _, _, part)| part.watch.as_ref().is_some_and(|watch| watch.attention))
            .count();
        let due = records
            .iter()
            .filter(|(done, day, _, _)| !done && *day <= today)
            .count();
        let title = if changes > 0 {
            format!("Decisions · {changes} with new signals")
        } else if due > 0 {
            format!("Decisions · {due} due")
        } else {
            format!("Decisions · {}", records.len())
        };
        let mut panel = v_flex().gap_1().child(
            h_flex().child(
                action("history-toggle", title)
                    .start_icon(Icon::new(IconName::HistoryRerun).size(IconSize::Small))
                    .end_icon(
                        Icon::new(if self.show_decisions {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(IconSize::XSmall),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_decisions = !this.show_decisions;
                        cx.notify();
                    })),
            ),
        );
        if self.show_decisions {
            for (done, day, id, part) in records {
                let key = part.key.clone();
                let date = if part.watch.as_ref().is_some_and(|watch| watch.attention) {
                    "New signal".into()
                } else if done {
                    "Reviewed".into()
                } else if part.watch.as_ref().is_some_and(|watch| watch.blocked()) {
                    "Blocked".into()
                } else if day <= today {
                    "Due".into()
                } else {
                    day.format("%b %-d").to_string()
                };
                let label = part
                    .body
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && !line.starts_with('#'))
                    .unwrap_or(&part.title)
                    .chars()
                    .take(100)
                    .collect::<String>();
                panel = panel.child(
                    h_flex()
                        .id(SharedString::from(format!("decision-{key}")))
                        .gap_2()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .hover(|style| style.bg(cx.theme().colors().element_hover))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .child(Label::new(label).truncate().size(LabelSize::Small)),
                        )
                        .child(small(date))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this.same_brain(cx) {
                                return;
                            }
                            this.open_result(id, window, cx);
                            result_note::jump_to_section(&this.dot_root, id, &key, cx);
                        })),
                );
            }
        }
        Some(panel.into_any_element())
    }

    fn local_start(&self, cx: &Context<Self>) -> impl IntoElement {
        let sample = action("sample-note", "Try a sample note").on_click(cx.listener(|this,_,window,cx|{
            let text = "Pilot check-in\n\nDecision: Start with two teams.\n\n- [ ] Choose a launch date\n- [ ] Review feedback on Friday";
            crate::sticky::add_with_text(text.to_owned(),cx);
            this.close(window,cx);
        }));
        let open =
            action("open-brain", "Open a Brain").on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
                in_workspace(cx, |window, cx| {
                    window.dispatch_action(Box::new(workspace::Open::default()), cx)
                });
            }));
        v_flex()
            .debug_selector(|| "local-start".into())
            .p_3()
            .gap_2()
            .rounded_xl()
            .bg(cx.theme().colors().element_background)
            .child(Label::new("Start on this Mac").weight(gpui::FontWeight::SEMIBOLD))
            .child(small("Notes and captures work without an account."))
            .child(h_flex().gap_1().child(sample).child(open))
    }

    pub(super) fn render_workbench(&mut self, cx: &Context<Self>) -> impl IntoElement {
        let mut panel = v_flex().gap_1().w_full();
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
        let compact_list = codex && !self.show_cards;
        // Inbox snapshots change order when other workers report progress.
        // Keep the current question in place until it leaves this filter.
        let decisions: Vec<_> = tasks
            .iter()
            .copied()
            .filter(|work| work.status == Status::NeedsYou)
            .collect();
        let position = decisions
            .iter()
            .position(|work| Some(work.id) == self.selected_decision)
            .unwrap_or_default();
        let current = decisions.get(position).copied();
        self.selected_decision = current.map(|work| work.id);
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
        if let Some(work) = current {
            panel = panel.child(self.decision_card(work, &decisions, position, busy, cx));
        }
        let running = self.running_workers(cx);
        const CARD_WIDTH: Pixels = px(163.);
        const CARD_GAP: Pixels = px(4.);
        // Faces sit close so five workers, the queue button and the folder fit in one row.
        let mut crew = h_flex().gap_0();
        let state = cx.try_global::<MenuState>();
        for (slot, face) in worker_faces::FACES.into_iter().enumerate() {
            use gpui::{Animation, AnimationExt as _};
            let face = state
                .and_then(|state| {
                    running
                        .iter()
                        .find(|w| state.worker_faces.position(w.id) == slot)
                        .and_then(|w| state.worker_faces.get(w.id))
                })
                .unwrap_or(face);
            let icon = |busy: bool, active: bool| {
                let hovered = self.hovered_crew == Some(slot) && !cx.reduce_motion();
                let role = if active { "portrait" } else { "idle" };
                div()
                    .id(("crew-hover", slot))
                    .debug_selector(move || format!("crew-{role}-{slot}"))
                    .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                        if *over && !cx.reduce_motion() {
                            this.hovered_crew = Some(slot);
                        } else if this.hovered_crew == Some(slot) {
                            this.hovered_crew = None;
                        } else {
                            return;
                        }
                        cx.notify();
                    }))
                    .child(if hovered {
                        div()
                            .with_animation(
                                ("crew-greeting", slot),
                                Animation::new(std::time::Duration::from_millis(460)),
                                move |frame, phase| {
                                    frame.child(face.greeting(phase).render_tinted(29., busy))
                                },
                            )
                            .into_any_element()
                    } else {
                        face.portrait(None)
                            .render_tinted(29., busy)
                            .into_any_element()
                    })
            };
            let assignment = running.iter().enumerate().find(|(_, work)| {
                self.dot_online
                    && state.is_some_and(|state| state.worker_faces.position(work.id) == slot)
            });
            if let Some((index, work)) = assignment {
                let id = work.id;
                crew = crew.child(
                    ui::ButtonLike::new(SharedString::from(format!("show-worker-{id}")))
                        .aria_label(face.portrait(None).label(work))
                        .cursor_style(gpui::CursorStyle::PointingHand)
                        .tab_index(0_isize)
                        .size(ButtonSize::None)
                        .width(px(32.))
                        .height(px(30.).into())
                        .toggle_state(self.selected_worker == Some(id) && self.dot_expanded)
                        .child(icon(true, true))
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
                let occupied = inbox.items.iter().any(|work| {
                    worker_faces::running(work)
                        && state.is_some_and(|state| state.worker_faces.position(work.id) == slot)
                });
                let label = if occupied {
                    format!("{} is busy in another project", face.name())
                } else {
                    format!("Start a task with {}", face.name())
                };
                crew = crew.child(
                    ui::ButtonLike::new(SharedString::from(format!("choose-worker-{slot}")))
                        .aria_label(label)
                        .cursor_style(gpui::CursorStyle::PointingHand)
                        .tab_index(0_isize)
                        .size(ButtonSize::None)
                        .width(px(32.))
                        .height(px(30.).into())
                        .toggle_state(self.composing && self.requested_slot == Some(slot))
                        .disabled(occupied || busy || (self.composing && self.steering.is_some()))
                        .child(icon(occupied || busy, false))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.choose_worker(Some(slot), window, cx)
                        })),
                );
            }
        }
        let full = inbox
            .items
            .iter()
            .filter(|work| worker_faces::running(work))
            .count()
            >= worker_faces::FACES.len();
        let activities = if compact_list {
            codex_work::activities(&self.dot_root)
                .into_iter()
                .filter(|stage| self.projects.includes(stage.project.as_deref()))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        if compact_list {
            let watches = tasks
                .iter()
                .flat_map(|work| &work.sections)
                .filter_map(|part| part.watch.as_deref())
                .filter(|watch| watch.active())
                .collect::<Vec<_>>();
            let blocked = watches.iter().filter(|watch| watch.blocked()).count();
            let mut labels = Vec::new();
            let working = running.len()
                + watches
                    .iter()
                    .filter(|watch| watch.status == "Checking")
                    .count();
            if working > 0 {
                labels.push(format!("{working} working"));
            }
            if blocked > 0 {
                labels.push(format!("{blocked} blocked"));
            } else if !watches.is_empty() && working == 0 {
                labels.push(format!("{} watching", watches.len()));
            }
            if count(Status::Queued) > 0 {
                labels.push(format!("{} queued", count(Status::Queued)));
            } else if count(Status::Waiting) > 0 {
                labels.push(format!("{} waiting", count(Status::Waiting)));
            }
            crew = h_flex().flex_1().min_w_0().gap_1();
            for work in running.iter().take(2) {
                if let Some(face) = face_for(work) {
                    crew = crew.child(face.render(20.));
                }
            }
            crew = crew.child(div().min_w_0().flex_1().child(
                small(labels.into_iter().take(2).collect::<Vec<_>>().join(" · ")).truncate(),
            ));
        } else if codex && running.is_empty() {
            crew = h_flex().gap_1().child(div().flex_1());
        }
        // Kept outside the faces row so a full crew can't push it under the buttons.
        let mut queue = None;
        if !compact_list && (full || (codex && running.is_empty())) {
            queue = Some(
                ui::ButtonLike::new("queue-task")
                    .aria_label("New task with Brain sources")
                    .tooltip(ui::Tooltip::text("New task with Brain sources"))
                    .tab_index(0_isize)
                    .size(ButtonSize::None)
                    .width(px(26.))
                    .height(px(30.).into())
                    .disabled(busy || (self.composing && self.steering.is_some()))
                    .child(
                        h_flex()
                            .debug_selector(|| "queue-task-plus".into())
                            .size(px(24.))
                            .justify_center()
                            .rounded_full()
                            .border_1()
                            .border_dashed()
                            .border_color(cx.theme().colors().text_muted)
                            .child(Icon::new(IconName::Plus).size(IconSize::XSmall)),
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.choose_worker(None, window, cx)),
                    ),
            );
        }
        let disclosure = |expanded| {
            Icon::new(if expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            })
            .size(IconSize::XSmall)
            .color(Color::Muted)
        };
        panel = panel
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        action(
                            "crew-toggle",
                            if compact_list {
                                "Brainz"
                            } else if codex {
                                "Details"
                            } else {
                                "Crew"
                            },
                        )
                        .start_icon(Icon::new(IconName::BrainzWork).size(IconSize::Small))
                        .end_icon(disclosure(self.dot_expanded))
                        .aria_label("Toggle task list")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.dot_expanded = !this.dot_expanded;
                            this.library = false;
                            cx.notify();
                        })),
                    )
                    .child(
                        div()
                            .id("inspect-crew")
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(crew)
                            .when(!activities.is_empty(), |row| {
                                let first = activities.first().map(|stage| stage.id);
                                row.cursor_pointer()
                                    .tooltip(ui::Tooltip::text("See what’s running"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.observing = if this.observing.is_some() {
                                            None
                                        } else {
                                            first
                                        };
                                        cx.notify();
                                    }))
                            }),
                    )
                    .children(queue)
                    .when(codex, |row| {
                        row.child(
                            div().debug_selector(|| "work-view".into()).child(
                                IconButton::new(
                                    "show-work",
                                    if compact_list {
                                        IconName::Ellipsis
                                    } else {
                                        IconName::ListTree
                                    },
                                )
                                .aria_label("Toggle work details")
                                .tooltip(ui::Tooltip::text(if compact_list {
                                    "Show details and actions"
                                } else {
                                    "Back to list"
                                }))
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.show_cards = !this.show_cards;
                                        this.dot_expanded = true;
                                        cx.notify();
                                    },
                                )),
                            ),
                        )
                    })
                    .child(
                        div().debug_selector(|| "library-toggle".into()).child(
                            IconButton::new("library", IconName::Folder)
                                .aria_label("Calendar, stickies and captures")
                                .tooltip(ui::Tooltip::text("Calendar, stickies and captures"))
                                .toggle_state(self.library)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.library = !this.library;
                                    if this.library {
                                        this.dot_expanded = this.composing;
                                        this.background_edit = false;
                                    } else {
                                        this.dot_expanded = true;
                                    }
                                    cx.notify();
                                })),
                        ),
                    )
                    .when(!compact_list, |row| {
                        row.child(
                            IconButton::new("activity", IconName::HistoryRerun)
                                .tab_index(0_isize)
                                .aria_label("Open local activity")
                                .tooltip(ui::Tooltip::text("Activity on this Mac"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_activity(window, cx)
                                })),
                        )
                    })
                    .when(
                        codex || self.brain.is_some() || !self.projects.pins.is_empty(),
                        |row| row.child(self.background_button(cx)),
                    ),
            )
            .when_some(self.observing.filter(|_| compact_list), |panel, id| {
                let colors = cx.theme().colors();
                let mut bar = h_flex().gap_1().px_2().py_1();
                for (index, stage) in activities.iter().enumerate() {
                    let target = stage.id;
                    let face = cx
                        .try_global::<MenuState>()
                        .and_then(|state| state.worker_faces.get(target));
                    bar = bar.child(
                        ui::ButtonLike::new(("inspect-agent", index))
                            .aria_label(format!("Inspect {} worker {}", stage.agent, index + 1))
                            .toggle_state(target == id)
                            .child(
                                face.unwrap_or(
                                    worker_faces::FACES
                                        .get(stage.slot.unwrap_or(index))
                                        .copied()
                                        .unwrap_or(worker_faces::FACES[0]),
                                )
                                .portrait(None)
                                .render(18.),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.observing = Some(target);
                                cx.notify();
                            })),
                    );
                }
                bar = bar.child(div().flex_1()).child(
                    IconButton::new("close-monitor", IconName::Close)
                        .aria_label("Close monitor")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.observing = None;
                            cx.notify();
                        })),
                );
                let mut screen = v_flex()
                    .w_full()
                    .rounded_lg()
                    .border_1()
                    .border_color(colors.border_variant)
                    .bg(colors.element_background)
                    .child(bar);
                if let Some(stage) = activities.iter().find(|stage| stage.id == id) {
                    let mut content = h_flex().gap_2().p_3().justify_center();
                    if let Some(source) = stage.source
                        && let Some(path) = crate::mcp::logo_for(source)
                    {
                        content = content.child(
                            gpui::img(path.to_owned())
                                .size(px(28.))
                                .object_fit(gpui::ObjectFit::Contain),
                        );
                    }
                    screen = screen.child(
                        content.child(
                            v_flex()
                                .child(Label::new(stage.source.unwrap_or(stage.step)))
                                .child(small(if stage.source.is_some() {
                                    format!("{} · {}", stage.agent, stage.step)
                                } else {
                                    stage.agent.into()
                                })),
                        ),
                    );
                } else {
                    screen = screen.child(div().p_2().child(small("Worker finished")));
                }
                panel.child(screen)
            })
            .when(!self.dot_online && !codex, |panel| {
                panel.child(small("Bridge offline · Last update"))
            })
            .when(
                !self.dot_online
                    && codex
                    && self.ask.read(cx).configured()
                    && !self.command.quick_chat,
                |panel| {
                    panel.child(
                        action("use-quick-chat", "Use Quick chat")
                            .tooltip(ui::Tooltip::text(
                                "Task worker offline. Sign in from Chat to run specialist tasks.",
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.command.quick_chat = true;
                                window.focus(&this.editor.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                },
            )
            .when(
                self.brain.is_none()
                    && tasks.is_empty()
                    && !self.library
                    && !self.composing
                    && self.captures.is_empty()
                    && crate::sticky::list(cx).is_empty(),
                |panel| panel.child(self.local_start(cx)),
            )
            .when(
                !compact_list && !self.dot_expanded && !self.library,
                |panel| {
                    let counts = [
                        (Status::Working, "working"),
                        (Status::NeedsYou, "needs you"),
                        (Status::Queued, "queued"),
                    ]
                    .into_iter()
                    .filter(|(status, _)| count(*status) > 0)
                    .map(|(status, label)| format!("{} {label}", count(status)))
                    .collect::<Vec<_>>();
                    panel.when(!counts.is_empty(), |panel| {
                        panel.child(small(counts.join(" · ")))
                    })
                },
            );
        if self.background_edit {
            panel = panel.child(self.project_row(cx));
            if codex {
                panel = panel.child(self.background_controls(cx));
            }
        }
        if !self.dot_expanded {
            return panel;
        }
        panel = panel.children(self.decision_history(&tasks, cx));
        if self.prep_in_crew()
            && !self.composing
            && !self.background_edit
            && !busy
            && self.projects.selected.is_none()
            && self
                .steps
                .iter()
                .any(|step| !matches!(step.action, StepAction::Prep { .. }))
        {
            panel = panel.child(self.crew_suggestions(cx));
        }
        let instruction = self.dot_editor.read(cx).text(cx);
        let slack = codex && self.composing && codex_work::mentions_slack(&instruction);
        if self.composing {
            if codex && self.steering.is_none() && self.task_note.is_none() && self.brain.is_some()
            {
                panel = panel.child(
                    action("new-topic", "New topic")
                        .aria_label("Use the task text as a new topic title")
                        .on_click(cx.listener(|this, _, window, cx| {
                            let Some(brain) = &this.brain else { return };
                            if !this.same_brain(cx) {
                                this.error = Some("Brain changed. Reopen the avatar.".into());
                                cx.notify();
                                return;
                            }
                            let title = this.dot_editor.read(cx).text(cx);
                            let opened =
                                codex_work::meeting::new_topic(&this.dot_root, brain, title.trim())
                                    .and_then(|work| {
                                        let face = cx
                                            .default_global::<MenuState>()
                                            .worker_faces
                                            .result_face(work.id);
                                        result_note::show_result(
                                            this.dot_root.clone(),
                                            work,
                                            "Topic".into(),
                                            face,
                                            true,
                                            window.display(cx).map(|display| display.id()),
                                            cx,
                                        )
                                    });
                            match opened {
                                Ok(()) => {
                                    this.composing = false;
                                    this.dot_editor
                                        .update(cx, |editor, cx| editor.set_text("", window, cx));
                                }
                                Err(error) => this.error = Some(error.to_string()),
                            }
                            cx.notify();
                        })),
                );
            }
            if slack {
                panel = panel.child(
                    h_flex()
                        .gap_1()
                        .child(slack_logo())
                        .child(small("Slack draft only · No connectors or delivery")),
                );
            } else if codex && self.steering.is_none() && instruction.trim().is_empty() {
                panel = panel.child(slack_button("draft-slack", "Draft Slack message").on_click(
                    cx.listener(|this, _, window, cx| {
                        this.dot_editor.update(cx, |editor, cx| {
                            editor.insert("Draft a Slack message to ", window, cx)
                        });
                        window.focus(&this.dot_editor.focus_handle(cx), cx);
                        cx.notify();
                    }),
                ));
            }
            if self.steering.is_none()
                && instruction.trim().is_empty()
                && self.task_note.is_none()
                && let Some((index, title)) = self.prep_shortcut()
            {
                let short = title.chars().take(38).collect::<String>();
                panel = panel.child(
                    action("crew-prep", short)
                        .aria_label(title)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.dot_editor.read(cx).text(cx).trim().is_empty() {
                                this.run_step(index, window, cx);
                            } else {
                                this.error = Some(
                                    "Clear the instruction before starting meeting prep.".into(),
                                );
                                cx.notify();
                            }
                        })),
                );
            }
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
                    "Review before starting · Only this text goes to the worker and task history",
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
                            this.task_meeting = None;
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
                    .child(small("Included with this task and its revisions"))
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
        if codex && !self.composing && !self.background_edit && self.background.followups {
            let reminders = inbox
                .highlights
                .iter()
                .filter(|item| !state.is_some_and(|state| state.dismissed.contains(&item.key)))
                .take(2);
            for (index, item) in reminders.enumerate() {
                let key = item.key.clone();
                let source = item.source.clone();
                panel = panel.child(
                    h_flex()
                        .gap_1()
                        .p_1()
                        .rounded_md()
                        .bg(colors.element_background)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(small(format!("{} · {}", item.due, item.meeting)).truncate())
                                .child(
                                    small(item.task.clone()).color(Color::Default).line_clamp(2),
                                ),
                        )
                        .child(
                            action(("open-reminder", index), "Open note")
                                .aria_label(format!("Open meeting note for {}", item.task))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if !this.same_brain(cx) {
                                        this.error =
                                            Some("Reopen the avatar in the original Brain.".into());
                                    } else if let Err(error) = this.open_brain_file(&source, cx) {
                                        this.error = Some(error.to_string());
                                    } else {
                                        this.close(window, cx);
                                        return;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            IconButton::new(("dismiss-reminder", index), IconName::Close)
                                .aria_label(format!("Dismiss reminder for {}", item.task))
                                .tab_index(0_isize)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.dismiss_key(key.clone(), cx)
                                })),
                        ),
                );
            }
        }
        if compact_list {
            return panel.child(self.recent_work(&tasks, cx));
        }
        let mut strip = tile_strip("workers")
            .gap(CARD_GAP)
            .track_scroll(&self.worker_scroll);
        let mut cards = 0;
        let queued = tasks
            .iter()
            .copied()
            .filter(|work| matches!(work.status, Status::Queued | Status::Waiting));
        let last_finished = tasks
            .iter()
            .copied()
            .filter(|work| matches!(work.status, Status::Failed | Status::Stopped));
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
                                    .child(self.project_label(work))
                                    .child(
                                        small(
                                            if codex
                                                && matches!(
                                                    work.worker.as_deref(),
                                                    Some("Codex" | "Claude")
                                                )
                                            {
                                                format!(
                                                    "{status} · {}",
                                                    age(
                                                        work.updated_at.with_timezone(&Local),
                                                        Local::now()
                                                    )
                                                )
                                            } else {
                                                work.worker.clone().unwrap_or_else(|| "Task".into())
                                            },
                                        )
                                        .color(Color::Custom(colors.text.opacity(0.84)))
                                        .truncate(),
                                    ),
                            ),
                    )
                    .child(
                        Label::new(work.title.clone())
                            .size(LabelSize::Default)
                            .weight(gpui::FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(
                        div()
                            .h(gpui::rems(39. / 16.))
                            .overflow_hidden()
                            .child(small(milestone).color(Color::Default).line_clamp(2)),
                    )
                    .when(
                        !codex || !matches!(work.worker.as_deref(), Some("Codex" | "Claude")),
                        |card| {
                            card.child(small(format!(
                                "{status} · {}",
                                age(work.updated_at.with_timezone(&Local), Local::now())
                            )))
                        },
                    )
                    .child(self.work_actions(work, busy, cx)),
            );
        }
        let mut ready: Vec<_> = tasks
            .iter()
            .copied()
            .filter(|work| work.status == Status::Ready)
            .collect();
        ready.sort_by_key(|work| std::cmp::Reverse(work.updated_at));
        // Finished work sits in the same row as the crew, marked with a check.
        {
            {
                if codex
                    && let Some(work) = ready
                        .iter()
                        .find(|work| self.assigning_project == Some(work.id))
                {
                    panel = panel.child(self.project_picker(work, cx));
                }
                for (index, work) in ready.iter().enumerate() {
                    let id = work.id;

                    let face = cx
                        .try_global::<MenuState>()
                        .map(|state| state.worker_faces.result_face(id))
                        .unwrap_or(worker_faces::FACES[0]);
                    let label = work
                        .temporary_until
                        .map(|until| {
                            format!("Until {}", until.with_timezone(&Local).format("%-I:%M %p"))
                        })
                        .unwrap_or_else(|| {
                            if work.edited_result.is_some() {
                                "Edited".to_owned()
                            } else {
                                age(work.updated_at.with_timezone(&Local), Local::now())
                            }
                        });
                    let preview = work
                        .sections
                        .last()
                        .map(|part| part.body.as_str())
                        .or(work.edited_result.as_deref())
                        .or(work.result.as_deref())
                        .unwrap_or(&work.milestone);
                    let unread = cx.try_global::<MenuState>().is_some_and(|state| {
                        let version = (id, work.updated_at);
                        state.attention.ready.contains(&version) && !state.viewed.contains(&version)
                    });
                    strip = strip.child(
                        v_flex()
                            .w(CARD_WIDTH)
                            .flex_none()
                            .rounded_lg()
                            .border_1()
                            .border_color(if unread {
                                cx.theme().status().success.opacity(0.55)
                            } else {
                                colors.border_variant
                            })
                            .bg(colors.element_background)
                            .group(SharedString::from(format!("ready-card-{id}")))
                            .debug_selector(move || format!("ready-card-{index}"))
                            .child(
                                ui::ButtonLike::new(SharedString::from(format!("open-ready-{id}")))
                                    .aria_label(format!("Open result for {}", work.title))
                                    .cursor_style(gpui::CursorStyle::PointingHand)
                                    .size(ButtonSize::None)
                                    .width(CARD_WIDTH - px(2.))
                                    .height(gpui::rems(121. / 16.).into())
                                    .tab_index(0_isize)
                                    .child(
                                        v_flex()
                                            .text_align(gpui::TextAlign::Left)
                                            .size_full()
                                            .p_1p5()
                                            .gap_0p5()
                                            .child(
                                                h_flex()
                                                    .gap_1()
                                                    .child(face.portrait(None).render(28.))
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .child(self.project_label(work))
                                                            .child(small(label).color(
                                                                Color::Custom(
                                                                    colors.text.opacity(0.84),
                                                                ),
                                                            )),
                                                    )
                                                    .child(
                                                        Icon::new(IconName::Check)
                                                            .size(IconSize::XSmall)
                                                            .color(if unread {
                                                                Color::Success
                                                            } else {
                                                                Color::Muted
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                Label::new(
                                                    work.title
                                                        .strip_prefix("Brief · ")
                                                        .unwrap_or(&work.title)
                                                        .to_owned(),
                                                )
                                                .size(LabelSize::Default)
                                                .weight(gpui::FontWeight::SEMIBOLD)
                                                .truncate(),
                                            )
                                            .child(
                                                div()
                                                    .h(gpui::rems(39. / 16.))
                                                    .overflow_hidden()
                                                    .child(
                                                        small(
                                                            preview
                                                                .chars()
                                                                .take(160)
                                                                .collect::<String>(),
                                                        )
                                                        .color(Color::Default)
                                                        .line_clamp(2),
                                                    ),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_result(id, window, cx)
                                    })),
                            )
                            .when(codex, |card| {
                                let version = work.updated_at;
                                if self.delete_ready == Some((id, version)) {
                                    return card.child(
                                        h_flex()
                                            .px_1()
                                            .pb_1()
                                            .justify_between()
                                            .child(
                                                action(
                                                    SharedString::from(format!(
                                                        "cancel-delete-{id}"
                                                    )),
                                                    "Cancel",
                                                )
                                                .aria_label(format!("Keep {}", work.title))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.delete_ready = None;
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                action(
                                                    SharedString::from(format!(
                                                        "confirm-delete-{id}"
                                                    )),
                                                    if self.result_is_open(id, cx) {
                                                        "Close & delete run"
                                                    } else {
                                                        "Delete run"
                                                    },
                                                )
                                                .aria_label(format!(
                                                    "Confirm deletion of {}",
                                                    work.title
                                                ))
                                                .disabled(self.dot_submitting)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.run_action(
                                                        id,
                                                        RunAction::DeleteReady(version),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    );
                                }
                                // Actions stay out of sight until the pointer is on this
                                // card, unless one of its own choices is open.
                                let choosing = self.assigning_project == Some(id)
                                    || self.followup_options == Some(id);
                                card.child(
                                    h_flex()
                                        .px_1()
                                        .pb_1()
                                        .when(!choosing, |row| {
                                            row.visible_on_hover(SharedString::from(format!(
                                                "ready-card-{id}"
                                            )))
                                        })
                                        .child(self.work_actions(work, busy, cx))
                                        .child(div().flex_1())
                                        .when(
                                            !self.projects.pins.is_empty()
                                                && (work.temporary_until.is_none()
                                                    || work.meeting_id.is_some()),
                                            |row| {
                                                row.child(
                                                    IconButton::new(
                                                        SharedString::from(format!("project-{id}")),
                                                        IconName::Folder,
                                                    )
                                                    .aria_label(format!(
                                                        "Change project for {}",
                                                        work.title
                                                    ))
                                                    .tab_index(0_isize)
                                                    .toggle_state(
                                                        self.assigning_project == Some(id),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.assigning_project =
                                                            (this.assigning_project != Some(id))
                                                                .then_some(id);
                                                        this.followup_options = None;
                                                        cx.notify();
                                                    })),
                                                )
                                            },
                                        )
                                        .when(
                                            work.temporary_until.is_some()
                                                && work.meeting_id.is_none(),
                                            |row| {
                                                row.child(
                                                    IconButton::new(
                                                        SharedString::from(format!("options-{id}")),
                                                        IconName::BrainzSettings,
                                                    )
                                                    .aria_label(format!(
                                                        "Follow-up rules for {}",
                                                        work.title
                                                    ))
                                                    .tab_index(0_isize)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.followup_options =
                                                            (this.followup_options != Some(id))
                                                                .then_some(id);
                                                        cx.notify();
                                                    })),
                                                )
                                            },
                                        )
                                        .child(
                                            IconButton::new(
                                                SharedString::from(format!("delete-ready-{id}")),
                                                IconName::Trash,
                                            )
                                            .aria_label(format!("Delete run for {}", work.title))
                                            .tab_index(0_isize)
                                            .disabled(
                                                self.dot_submitting || self.steering == Some(id),
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.delete_ready = Some((id, version));
                                                    this.assigning_project = None;
                                                    this.followup_options = None;
                                                    cx.notify();
                                                }),
                                            ),
                                        ),
                                )
                            }),
                    );
                }
                if cards > 0 || !ready.is_empty() {
                    panel = panel.child(strip);
                }
                if let Some(work) = ready.iter().find(|work| {
                    Some(work.id) == self.followup_options
                        && work.temporary_until.is_some()
                        && work.meeting_id.is_none()
                }) {
                    panel = panel.child(self.pattern_controls(work, cx));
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
    fn decision_queue_keeps_the_review_target_and_reaches_every_task(
        cx: &mut gpui::TestAppContext,
    ) {
        use uuid::Uuid;
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
            editor::init(cx);
            cx.set_reduce_motion(true);
        });
        let directory = tempfile::tempdir().expect("isolated tasks");
        let (menu, cx) = cx.add_window_view(|window, cx| {
            MenuView::new(
                None,
                vec![],
                vec![],
                vec![],
                directory.path().into(),
                false,
                false,
                window,
                cx,
            )
        });
        cx.simulate_resize(gpui::size(MENU_WIDTH, MENU_HEIGHT));
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            let items = (1..=7).map(|number| serde_json::json!({
                "id": Uuid::from_u128(number), "title": format!("Review {number}"),
                "status":"needs_you", "milestone":"Waiting", "decision":"Which date should I use?",
                "reason":"The launch email needs a date.", "updated_at":"2026-12-15T10:00:00Z",
                "project_id": if number == 7 { "brainz" } else { "growth" }
            })).collect::<Vec<_>>();
            let inbox = serde_json::json!({"version":1, "mode":"codex", "items":items});
            menu.dot_inbox = Some(serde_json::from_value(inbox).expect("sample decisions"));
            menu.dot_expanded = false;
            menu.dot_online = true;
            cx.notify();
        });
        cx.run_until_parked();
        let card = cx
            .debug_bounds("decision-card")
            .expect("visible even with Crew collapsed");
        assert!(card.left() >= px(0.) && card.right() <= MENU_WIDTH);
        assert!(card.bottom() <= MENU_HEIGHT);
        for number in 1..=7 {
            menu.read_with(cx, |menu, _| {
                assert_eq!(menu.selected_decision, Some(Uuid::from_u128(number)))
            });
            let next = cx.debug_bounds("decision-Next").expect("next decision");
            cx.simulate_click(next.center(), Default::default());
            cx.run_until_parked();
        }
        menu.read_with(cx, |menu, _| {
            assert_eq!(menu.selected_decision, Some(Uuid::from_u128(1)))
        });
        let previous = cx
            .debug_bounds("decision-Previous")
            .expect("previous decision");
        cx.simulate_click(previous.center(), Default::default());
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            assert_eq!(menu.selected_decision, Some(Uuid::from_u128(7)));
            menu.dot_inbox.as_mut().expect("tasks").items.rotate_left(2);
            cx.notify();
        });
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            assert_eq!(menu.selected_decision, Some(Uuid::from_u128(7)));
            menu.projects.selected = Some("growth".into());
            cx.notify();
        });
        cx.run_until_parked();
        menu.update(cx, |menu, cx| {
            assert_eq!(menu.selected_decision, Some(Uuid::from_u128(3)));
            for task in &mut menu.dot_inbox.as_mut().expect("tasks").items {
                if task.project_id.as_deref() == Some("growth") {
                    task.status = Status::Ready;
                }
            }
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("decision-card").is_none());
        cx.cx
            .update(|cx| show_decisions(Bounds::default(), None, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("decision-card").is_some());
        assert!(cx.debug_bounds("decision-Next").is_none());
        menu.read_with(cx, |menu, _| {
            assert!(menu.projects.selected.is_none());
            assert_eq!(menu.selected_decision, Some(Uuid::from_u128(7)));
            assert!(!menu.closing);
        });
        menu.update_in(cx, |menu, window, cx| {
            menu.projects.selected = Some("brainz".into());
            menu.compose(Some(Uuid::from_u128(7)), window, cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("d r a f t");
        cx.cx
            .update(|cx| show_decisions(Bounds::default(), None, cx));
        cx.run_until_parked();
        menu.read_with(cx, |menu, cx| {
            assert_eq!(menu.projects.selected.as_deref(), Some("brainz"));
            assert_eq!(menu.steering, Some(Uuid::from_u128(7)));
            assert_eq!(menu.dot_editor.read(cx).text(cx), "draft");
        });
        assert!(!directory.path().join("outbox").exists());
    }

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
