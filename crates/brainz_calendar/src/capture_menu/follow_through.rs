use super::*;
use crate::codex_work::{
    follow_through::{self, Review},
    meeting,
};

fn ratio(accepted: usize, total: usize) -> String {
    if total == 0 {
        return "No responses yet".into();
    }
    format!("{accepted}/{total} · {}%", accepted * 100 / total)
}

impl MenuView {
    fn review_change(
        &mut self,
        id: uuid::Uuid,
        key: &str,
        change: meeting::Change,
        cx: &mut Context<Self>,
    ) {
        if !self.same_brain(cx) {
            return;
        }
        match meeting::edit(&self.dot_root, id, key, change) {
            Ok(section) => {
                if let Some(part) = self
                    .dot_inbox
                    .as_mut()
                    .and_then(|inbox| inbox.items.iter_mut().find(|work| work.id == id))
                    .and_then(|work| work.sections.iter_mut().find(|part| part.key == key))
                {
                    *part = section;
                }
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn follow_through_panel(&self, tasks: &[&Work], cx: &Context<Self>) -> AnyElement {
        let summary = follow_through::overview(tasks, chrono::Utc::now());
        let colors = cx.theme().colors();
        let ready = summary.ready.len();
        let waiting = summary.waiting.len();
        let label = if ready > 0 {
            format!("Ready for review · {ready}")
        } else {
            "Follow-through".into()
        };
        let mut panel = v_flex()
            .debug_selector(|| "follow-through-panel".into())
            .gap_1()
            .w_full()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        action("follow-through", label)
                            .end_icon(
                                Icon::new(if self.show_follow_through {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(IconSize::XSmall),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_follow_through = !this.show_follow_through;
                                if this.show_follow_through
                                    && let Some(settings) =
                                        proactive::Settings::load(&this.dot_root).log_err()
                                {
                                    this.background = settings;
                                }
                                cx.notify();
                            })),
                    )
                    .child(small(if waiting > 0 {
                        format!("{waiting} waiting · Impact")
                    } else {
                        "Impact".to_owned()
                    })),
            );
        if !self.show_follow_through {
            return panel.into_any_element();
        }
        let group = || {
            v_flex()
                .w_full()
                .gap_1()
                .p_2()
                .rounded_lg()
                .bg(colors.element_background)
        };
        let open = |id: uuid::Uuid, key: String, label: &str, index: usize| {
            action(
                SharedString::from(format!("open-follow-up-{id}-{key}-{label}-{index}")),
                label.to_owned(),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.same_brain(cx) {
                    this.open_result(id, window, cx);
                    result_note::jump_to_section(&this.dot_root, id, &key, cx);
                }
            }))
        };
        if ready > 0 {
            let mut drafts = group()
                .debug_selector(|| "follow-through-ready".into())
                .child(small("Ready for review · Last 7 days"));
            for (index, (work, part)) in summary.ready.iter().take(3).enumerate() {
                let id = work.id;
                let mut card = v_flex().gap_1().child(
                    h_flex()
                        .gap_1()
                        .child(
                            div().flex_1().min_w_0().child(
                                small(part.title.clone())
                                    .color(Color::Default)
                                    .line_clamp(2),
                            ),
                        )
                        .child(open(id, part.key.clone(), "Review", index)),
                );
                if let Some(draft) = &part.draft
                    && !draft.sources.is_empty()
                {
                    card = card
                        .child(small(format!("Checked {}", draft.sources.join(", "))).truncate());
                }
                let mut row = h_flex().gap_1().flex_wrap();
                for (label, review) in [
                    ("Used", Review::Used),
                    ("Saved 15m", Review::Saved15),
                    ("Saved 30m", Review::Saved30),
                    ("Skip", Review::Skip),
                ] {
                    let key = part.key.clone();
                    row=row.child(action(SharedString::from(format!("review-{index}-{label}")),label)
                        .tooltip(ui::Tooltip::text("Record feedback and any time saved. Leaves the underlying task open."))
                        .on_click(cx.listener(move|this,_,_,cx|this.review_change(id,&key,meeting::Change::Reviewed(review),cx))));
                }
                drafts = drafts.child(card.child(row));
            }
            panel = panel.child(drafts);
        }
        if waiting > 0 {
            let mut list = group()
                .debug_selector(|| "follow-through-waiting".into())
                .child(small("Waiting on others · Last 30 days"));
            for (index, entry) in summary.waiting.iter().take(3).enumerate() {
                let id = entry.work.id;
                let item = entry.item.clone();
                let key = entry.section.key.clone();
                let quote = format!("{}\n“{}”", entry.work.title, item.quote);
                let mut row = v_flex().gap_1().child(
                    div()
                        .id(("waiting-quote", index))
                        .tooltip(ui::Tooltip::text(quote))
                        .child(
                            small(format!("{} · {}", item.owner, item.task))
                                .color(Color::Default)
                                .line_clamp(2),
                        ),
                );
                if let Some(reply) = entry.reply {
                    row = row.child(small(format!("Possible delivery · “{reply}”")).line_clamp(2));
                }
                list =
                    list.child(
                        row.child(
                            h_flex()
                                .gap_1()
                                .child(open(id, key.clone(), "Open recap", index))
                                .child(action(("received", index), "Received").on_click(
                                    cx.listener(move |this, _, _, cx| {
                                        this.review_change(
                                            id,
                                            &key,
                                            meeting::Change::Received(item.clone()),
                                            cx,
                                        );
                                    }),
                                )),
                        ),
                    );
            }
            panel = panel.child(list);
        }
        let times = &summary.resolution_hours;
        let median = times
            .get(times.len() / 2)
            .zip(times.get(times.len().saturating_sub(1) / 2))
            .map(|(upper, lower)| (upper + lower) / 2)
            .map_or_else(
                || "—".to_owned(),
                |hours| {
                    if hours == 0 {
                        "<1h".into()
                    } else {
                        format!("{hours}h")
                    }
                },
            );
        let (added, total) = self.background.acceptance();
        let metric = |label: &str, value: String| {
            h_flex()
                .justify_between()
                .child(small(label.to_owned()))
                .child(small(value).color(Color::Default))
        };
        panel = panel.child(
            group()
                .debug_selector(|| "follow-through-impact".into())
                .child(small("Impact · Last 30 days").color(Color::Accent))
                .child(metric(
                    "Drafts prepared automatically",
                    format!("{} of {}", summary.autonomous, summary.drafts),
                ))
                .child(metric(
                    "Drafts used",
                    ratio(summary.accepted, summary.reviewed),
                ))
                .child(metric(
                    "Time saved · self-reported",
                    format!("{}h {}m", summary.minutes / 60, summary.minutes % 60),
                ))
                .child(metric("Recap tasks completed", times.len().to_string()))
                .child(metric("Median meeting to completion", median))
                .child(metric("To-dos added · whole Brain", ratio(added, total)))
                .child(metric(
                    "Revenue signals · retained",
                    format!("{} of {} validated", summary.validated, summary.revenue),
                )),
        );
        if let Some(topic) = &self.background.weekly_topic {
            panel = panel.child(
                group()
                    .child(small(format!("Friday report · {topic}")))
                    .child(
                        action("stop-weekly", "Stop weekly report").on_click(cx.listener(
                            |this, _, _, cx| {
                                if this.same_brain(cx) {
                                    this.apply_preference(proactive::Choice::Weekly(None), cx);
                                }
                            },
                        )),
                    ),
            );
        } else if let Some(topic) = summary.workflow {
            panel=panel.child(group().child(small(format!("Repeated report · {topic}")).color(Color::Default))
                .child(small("Use matching notes across this Brain to draft a private report on Fridays at 3 PM."))
                .child(action("add-weekly","Schedule weekly report").on_click(cx.listener(move|this,_,_,cx|{
                    if this.same_brain(cx){this.apply_preference(proactive::Choice::Weekly(Some(topic.clone())),cx);}
                }))));
        }
        panel.into_any_element()
    }
}
