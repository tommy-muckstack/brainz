use super::*;
use crate::{
    codex_work::away::{self, Candidate, LIMIT},
    dot_work::{Status, Work},
};
use workbench::small;

pub(super) struct Picker {
    project: Option<String>,
    items: Vec<Candidate>,
    selected: HashSet<usize>,
    pending: bool,
    error: Option<String>,
}

impl MenuView {
    fn load_away(&mut self, cx: &mut Context<Self>) {
        let Some(brain) = self.brain.clone() else {
            return;
        };
        if !self.same_brain(cx) {
            return;
        }
        let project = self.projects.selected.clone();
        self.away = Some(Picker {
            project: project.clone(),
            items: Vec::new(),
            selected: HashSet::new(),
            pending: true,
            error: None,
        });
        let root = self.dot_root.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { away::preview(&root, &brain, project.as_deref()) })
                .await;
            this.update(cx, |this, cx| {
                let Some(picker) = &mut this.away else {
                    return;
                };
                picker.pending = false;
                match result {
                    Ok(items) => {
                        picker.selected = (0..items.len().min(LIMIT)).collect();
                        picker.items = items;
                    }
                    Err(error) => picker.error = Some(error.to_string()),
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn start_away(&mut self, cx: &mut Context<Self>) {
        let Some(brain) = self.brain.clone() else {
            return;
        };
        if !self.same_brain(cx) {
            self.error = Some("Brain changed. Reopen Work.".into());
            cx.notify();
            return;
        }
        let Some(picker) = self.away.as_mut() else {
            return;
        };
        if picker.pending || picker.project != self.projects.selected {
            return;
        }
        let items = picker
            .items
            .iter()
            .enumerate()
            .filter(|(index, _)| picker.selected.contains(index))
            .map(|(_, item)| item.clone())
            .collect::<Vec<_>>();
        let project = picker.project.clone();
        let root = self.dot_root.clone();
        picker.pending = true;
        self.dot_submitting = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { away::start(&root, &brain, project.as_deref(), &items) },
                )
                .await;
            this.update(cx, |this, cx| {
                this.dot_submitting = false;
                match result {
                    Ok(()) => {
                        this.away = None;
                        this.show_away = true;
                        this.dot_feedback = Some("Private work queued. You can close the drawer.");
                    }
                    Err(error) => {
                        if let Some(picker) = &mut this.away {
                            picker.pending = false;
                            picker.error = Some(error.to_string());
                        }
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    pub(super) fn away_panel(&self, tasks: &[&Work], busy: bool, cx: &Context<Self>) -> AnyElement {
        let latest = tasks
            .iter()
            .filter_map(|work| {
                work.away
                    .as_ref()
                    .map(|(batch, _)| (work.updated_at, *batch))
            })
            .max();
        let mut panel = v_flex().gap_1().w_full();
        let button = |name: &'static str, label: &str| {
            Button::new(name, label.to_owned())
                .size(ButtonSize::Compact)
                .label_size(LabelSize::Small)
        };
        if let Some(picker) = &self.away {
            panel = panel
                .p_2()
                .rounded_lg()
                .bg(cx.theme().colors().element_background)
                .child(
                    h_flex()
                        .justify_between()
                        .child(small("Work while I’m away").color(Color::Default))
                        .child(
                            button("close-away", "Cancel")
                                .disabled(picker.pending)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.away = None;
                                    cx.notify();
                                })),
                        ),
                );
            if picker.pending {
                return panel
                    .child(small(if self.dot_submitting {
                        "Starting private work…"
                    } else {
                        "Checking open tasks…"
                    }))
                    .into_any_element();
            }
            if let Some(error) = &picker.error {
                panel = panel.child(small(error.clone()).color(Color::Error));
            }
            if picker.project != self.projects.selected {
                panel = panel.child(small("Project changed. Refresh this list."));
            } else if picker.items.is_empty() {
                panel = panel.child(small(
                    "No new drafts or analyses in Today or recent meeting commitments.",
                ));
            } else {
                let mut list = v_flex()
                    .id("away-tasks")
                    .max_h(px(222.))
                    .overflow_y_scroll()
                    .gap_1();
                for (index, item) in picker.items.iter().enumerate() {
                    let checked = picker.selected.contains(&index);
                    let locked = !checked && picker.selected.len() >= LIMIT;
                    list = list.child(
                        h_flex()
                            .id(("away-task", index))
                            .debug_selector(move || format!("away-task-{index}"))
                            .gap_2()
                            .rounded_md()
                            .px_1()
                            .py_1()
                            .cursor_pointer()
                            .hover(|style| style.bg(cx.theme().colors().element_hover))
                            .child(
                                Icon::new(if checked {
                                    IconName::Check
                                } else {
                                    IconName::Plus
                                })
                                .size(IconSize::Small)
                                .color(if checked {
                                    Color::Accent
                                } else {
                                    Color::Muted
                                }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        small(item.title.clone())
                                            .color(if locked {
                                                Color::Muted
                                            } else {
                                                Color::Default
                                            })
                                            .line_clamp(2),
                                    )
                                    .child(small(item.source.clone()).truncate()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(picker) = &mut this.away
                                    && !picker.pending
                                {
                                    if !picker.selected.remove(&index)
                                        && picker.selected.len() < LIMIT
                                    {
                                        picker.selected.insert(index);
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                }
                let count = picker.selected.len();
                panel = panel
                    .child(list)
                    .child(small(
                        "Choose up to four drafts. Auto-read includes matching Brain notes.",
                    ))
                    .child(small("Nothing is sent or checked off."))
                    .child(
                        button("start-away", &format!("Let Brainz work · {count}"))
                            .style(ButtonStyle::Filled)
                            .disabled(busy || count == 0)
                            .on_click(cx.listener(|this, _, _, cx| this.start_away(cx))),
                    );
            }
            panel = panel.child(
                button("refresh-away", "Refresh")
                    .on_click(cx.listener(|this, _, _, cx| this.load_away(cx))),
            );
        } else {
            panel = panel.child(
                button("plan-away", "Work while I’m away")
                    .start_icon(Icon::new(IconName::Sparkle).size(IconSize::Small))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.load_away(cx))),
            );
            if let Some((updated, batch)) = latest
                && updated > chrono::Utc::now() - chrono::Duration::days(7)
            {
                let batch = tasks
                    .iter()
                    .filter(|work| work.away.as_ref().is_some_and(|(id, _)| *id == batch))
                    .collect::<Vec<_>>();
                let ready = batch
                    .iter()
                    .filter(|work| work.status == Status::Ready)
                    .count();
                panel = panel.child(
                    button(
                        "toggle-away",
                        &format!(
                            "{} Away work · {ready} of {} ready",
                            if self.show_away { "▾" } else { "▸" },
                            batch.len()
                        ),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_away = !this.show_away;
                        cx.notify();
                    })),
                );
                if !self.show_away {
                    return panel.into_any_element();
                }
                for item in batch {
                    let id = item.id;
                    let status = item.status;
                    panel = panel.child(
                        h_flex()
                            .gap_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(small(item.title.clone()).truncate()),
                            )
                            .child(
                                Button::new(
                                    SharedString::from(format!("away-result-{id}")),
                                    if status == Status::Ready {
                                        "Review"
                                    } else {
                                        status.label()
                                    },
                                )
                                .size(ButtonSize::Compact)
                                .label_size(LabelSize::Small)
                                .disabled(status != Status::Ready)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        if this.same_brain(cx) {
                                            this.open_result(id, window, cx)
                                        }
                                    },
                                )),
                            ),
                    );
                }
            }
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
#[gpui::test]
fn batch_picker_and_teaching_fit_the_work_drawer(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let settings = settings::SettingsStore::test(cx);
        cx.set_global(settings);
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
        cx.set_reduce_motion(true);
    });
    let directory = tempfile::tempdir().expect("test directory");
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
        menu.brain = Some(directory.path().to_owned());
        menu.dot_inbox = Some(
            serde_json::from_value(serde_json::json!({"version":1,"mode":"codex","items":[]}))
                .expect("inbox"),
        );
        menu.dot_online = true;
        menu.dot_expanded = true;
        menu.away = Some(Picker {
            items: away::sample_items(),
            project: None,
            pending: false,
            selected: HashSet::from([0]),
            error: None,
        });
        cx.notify();
    });
    cx.run_until_parked();
    for name in ["away-task-0", "away-task-1"] {
        let bounds = cx.debug_bounds(name).expect("task row");
        assert!(bounds.left() >= px(0.) && bounds.right() <= MENU_WIDTH);
    }
    menu.update_in(cx, |menu, window, cx| {
        menu.away = None;
        menu.background_edit = true;
        menu.teacher = Some(
            teach::Teacher::open(
                directory.path().to_owned(),
                "Exclude internal trials.".into(),
                true,
                window,
                cx,
            )
            .expect("open teacher"),
        );
        cx.notify();
    });
    cx.run_until_parked();
    let bounds = cx.debug_bounds("lesson-editor").expect("editor");
    assert!(bounds.left() >= px(0.) && bounds.right() <= MENU_WIDTH);
    assert!(
        crate::codex_work::lessons::load(directory.path())
            .expect("instructions")
            .is_empty()
    );
}
