use super::shelf::{Kind, Source};
use super::workbench::small;
use super::*;
use crate::codex_work::actions::notification::{self, Target};

pub(super) struct Setup {
    source: Source,
    input: Entity<Editor>,
    comparison: usize,
    hourly: bool,
}
const CONDITIONS: [(&str, &str); 4] = [
    ("≥", "at_least"),
    (">", "above"),
    ("≤", "at_most"),
    ("<", "below"),
];
impl MenuView {
    pub(super) fn configure_watch(
        &mut self,
        source: Source,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.error = match source.kind {
            Kind::Thread => {
                Some("Reply metadata isn’t available. Open the thread or keep it instead.".into())
            }
            Kind::Issue => Some(
                "No verified status reader for this Jira site. Open the issue or keep it.".into(),
            ),
            Kind::Report => Some(
                "Select the saved Look link behind this tile. Dashboard filters won’t carry over."
                    .into(),
            ),
            _ if self.brain.is_none()
                || !self
                    .dot_inbox
                    .as_ref()
                    .is_some_and(|b| b.mode == DotMode::Codex) =>
            {
                Some("Connect this Brain to Actions first.".into())
            }
            _ => {
                let input = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder_text(
                        if source.kind == Kind::Pr {
                            "Optional full SHA to check instead"
                        } else {
                            "Target number"
                        },
                        window,
                        cx,
                    );
                    editor
                });
                if self.selection.is_none() {
                    self.preview_selection(source.value.clone(), false, window, cx);
                }
                if let Some(preview) = self.selection.as_mut() {
                    window.focus(&input.focus_handle(cx), cx);
                    preview.watch = Some(Setup {
                        source,
                        input,
                        comparison: 0,
                        hourly: false,
                    });
                }
                None
            }
        };
        cx.notify();
    }
    pub(super) fn watch_panel(&self, setup: &Setup, cx: &Context<Self>) -> AnyElement {
        let metric = setup.source.kind == Kind::Look;
        let mut panel=v_flex().gap_1().child(Label::new("Notify me once")).child(small(setup.source.label()))
            .child(small(if metric{"One numeric field · Check units and filters at review. Data freshness depends on Looker."}else{"Merged · Or paste a commit SHA for checks passed. Stays on that SHA."}));
        if metric {
            let mut row = h_flex().gap_1();
            for (i, (sign, _)) in CONDITIONS.iter().enumerate() {
                row = row.child(
                    Button::new(("comparison", i), *sign)
                        .toggle_state(setup.comparison == i)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = this.selection.as_mut().and_then(|p| p.watch.as_mut())
                            {
                                s.comparison = i;
                            }
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(row.child(
                Button::new("frequency", if setup.hourly { "Hourly" } else { "Daily" }).on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(s) = this.selection.as_mut().and_then(|p| p.watch.as_mut()) {
                            s.hourly = !s.hourly;
                        }
                        cx.notify();
                    }),
                ),
            ));
        }
        panel
            .child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(cx.theme().colors().element_background)
                    .child(setup.input.clone()),
            )
            .child(small(if metric {
                "Expires in 7 days · Review before starting"
            } else {
                "Every 15 min for 7 days · While Brainz is available"
            }))
            .child(
                h_flex()
                    .gap_1()
                    .child(Button::new("back-watch", "Back").on_click(cx.listener(
                        |this, _, window, cx| {
                            if let Some(p) = this.selection.as_mut() {
                                p.watch = None;
                                window.focus(&p.editor.focus_handle(cx), cx);
                            }
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("baseline", "Review one-time read")
                            .disabled(self.dot_submitting)
                            .on_click(cx.listener(|this, _, _, cx| this.review_watch(cx))),
                    ),
            )
            .into_any_element()
    }
    fn review_watch(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.selection else { return };
        let Some(setup) = &p.watch else { return };
        let Some(brain) = self.brain.clone() else {
            return;
        };
        if !self.same_brain(cx) || self.projects.selected != p.project || self.dot_submitting {
            return;
        }
        let raw = setup.input.read(cx).text(cx);
        let target = if setup.source.kind == Kind::Pr {
            if raw.trim().is_empty() {
                Target::Merge
            } else {
                Target::Checks(raw.trim().to_lowercase())
            }
        } else if let Ok(threshold) = raw.trim().parse::<i64>() {
            Target::Metric {
                threshold,
                comparison: CONDITIONS[setup.comparison].1.into(),
                hourly: setup.hourly,
            }
        } else {
            self.error = Some("Enter a whole-number target.".into());
            cx.notify();
            return;
        };
        let root = self.dot_root.clone();
        let project = p.project.clone();
        let url = setup.source.value.clone();
        let id = p.editor.entity_id();
        self.dot_submitting = true;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    notification::start(&root, &brain, project, url, target)
                })
                .await;
            this.update(cx, |this, cx| {
                this.dot_submitting = false;
                if this
                    .selection
                    .as_ref()
                    .is_some_and(|p| p.editor.entity_id() == id)
                {
                    match result {
                        Ok(()) => {
                            this.selection = None;
                            this.error = None;
                            this.dot_feedback = Some("Review the one-time check in Needs you.");
                        }
                        Err(e) => this.error = Some(e.to_string()),
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
    pub(super) fn watch_controls(
        &self,
        id: uuid::Uuid,
        index: usize,
        paused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut row = h_flex().gap_1();
        for (label, pause) in [
            (if paused { "Resume" } else { "Pause" }, Some(!paused)),
            ("Check now", None),
        ] {
            if paused && pause.is_none() {
                continue;
            }
            row = row.child(
                Button::new((label, index), label)
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let root = this.dot_root.clone();
                        cx.spawn(async move |this, cx| {
                            if cx
                                .background_spawn(
                                    async move { notification::control(&root, id, pause) },
                                )
                                .await
                                .is_err()
                            {
                                this.update(cx, |this, cx| {
                                    this.error =
                                        Some("Watch changed. Reopen it to continue.".into());
                                    cx.notify();
                                })
                                .ok();
                            }
                        })
                        .detach();
                    })),
            );
        }
        row.into_any_element()
    }
}
