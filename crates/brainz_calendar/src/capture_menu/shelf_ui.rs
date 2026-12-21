use super::shelf::{self, DAY, Entry, Kind, Source, State};
use super::workbench::small;
use super::*;

#[derive(Default)]
pub(super) struct Shelf {
    pub state: State,
    pub settings: bool,
    pub preview: Option<String>,
    pub undo: Option<String>,
    pub query: String,
    pub related: HashSet<String>,
    pub ranking: Option<gpui::Task<()>>,
    pub unavailable: bool,
    pub pairing: bool,
    pub offer: Option<(String, usize)>,
}

fn relevance(query: &str, label: &str) -> usize {
    let query = query.to_lowercase();
    let label = label.to_lowercase();
    let terms = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| {
                w.len() >= 4
                    && !matches!(
                        *w,
                        "document"
                            | "report"
                            | "this"
                            | "that"
                            | "what"
                            | "dashboard"
                            | "home"
                            | "untitled"
                            | "look"
                            | "https"
                            | "github"
                            | "google"
                            | "please"
                            | "make"
                            | "shorter"
                            | "about"
                            | "with"
                            | "from"
                            | "have"
                            | "would"
                            | "should"
                            | "changed"
                            | "thanks"
                            | "could"
                            | "there"
                            | "team"
                            | "rewrite"
                            | "summarize"
                            | "issue"
                            | "review"
                            | "your"
                            | "when"
                            | "some"
                            | "they"
                            | "which"
                            | "more"
                            | "than"
                            | "link"
                            | "doing"
                    )
            })
            .map(str::to_owned)
            .collect::<HashSet<_>>()
    };
    let common = terms(&query).intersection(&terms(&label)).count();
    if common > 0 && query.contains(&label) && label.len() >= 8 {
        100
    } else {
        common
    }
}

impl MenuView {
    fn pair_tabs(&mut self, disconnect: bool, cx: &mut Context<Self>) {
        let Some(file) = self.projects.recent_path() else {
            return;
        };
        if !self.same_brain(cx) {
            return;
        }
        let project = self.projects.selected.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if disconnect {
                        super::work_tabs::disconnect().map(|_| None)
                    } else {
                        super::work_tabs::setup(&file, project).map(Some)
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(Some(code)) => {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
                        this.shelf.pairing = true;
                    }
                    Ok(None) => {
                        this.shelf.pairing = false;
                        this.refresh_recent(cx);
                    }
                    Err(_) => this.error = Some(
                        "Check the installed Brainz app and disconnect any previous pairing first."
                            .into(),
                    ),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(super) fn refresh_recent(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.projects.recent_path() else {
            return;
        };
        let project = self.projects.selected.clone();
        let root = self.dot_root.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move {
                    let now = chrono::Utc::now().timestamp();
                    let mut state = shelf::read(&file, now)?;
                    let mut offer = None;
                    for (id, item) in state.ranked(&project, now).into_iter().take(4) {
                        if let Some(count) = state.offer(&id, now)
                            && codex_work::actions::notification::can_offer(
                                &root,
                                &item.source.value,
                            )
                        {
                            offer = Some((id, count));
                            break;
                        }
                    }
                    state.prune(now);
                    Ok::<_, anyhow::Error>((state, offer))
                })
                .await;
            this.update(cx, |this, cx| {
                match loaded {
                    Ok((state, offer)) if this.shelf.state.revision <= state.revision => {
                        this.shelf.state = state;
                        if offer.is_some() && this.allow_offer(cx) {
                            this.shelf.offer = offer;
                            this.change_recent(
                                |s| {
                                    s.offered = shelf::local_day(chrono::Utc::now().timestamp());
                                    Ok(())
                                },
                                cx,
                            );
                        }
                    }
                    Err(_) => this.shelf.unavailable = true,
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(super) fn change_recent(
        &mut self,
        change: impl FnOnce(&mut State) -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.projects.recent_path() else {
            return;
        };
        if !self.same_brain(cx) {
            self.error = Some("Brain changed. Reopen Quick Actions.".into());
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { shelf::update(&file, change) })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(state) if state.revision >= this.shelf.state.revision => {
                        this.shelf.state = state;
                        this.shelf.preview = None;
                    }
                    Err(_) => {
                        this.error = Some(
                            "Couldn’t update Recent. Check storage or site permissions.".into(),
                        )
                    }
                    _ => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
    pub(super) fn keep_source(&mut self, source: Source, cx: &mut Context<Self>) {
        if source
            .site()
            .is_some_and(|site| self.shelf.state.blocked.contains(&site))
        {
            self.error = Some("Unblock this site in Recent settings first.".into());
            cx.notify();
            return;
        }
        let project = self.projects.selected.clone();
        self.change_recent(
            move |s| s.keep(source, project, chrono::Utc::now().timestamp()),
            cx,
        );
        self.selection = None;
    }

    pub(super) fn rank_recent(&mut self, cx: &mut Context<Self>) {
        self.shelf.related.clear();
        self.shelf.ranking = None;
        if self.shelf.state.items.is_empty() {
            return;
        }
        let query = self.editor.read(cx).text(cx);
        self.shelf.query.clear();
        self.shelf.preview = None;
        let project = self.projects.selected.clone();
        let generation = self.shelf.state.generation;
        let labels: Vec<_> = self
            .shelf
            .state
            .ranked(&project, chrono::Utc::now().timestamp())
            .into_iter()
            .filter(|(_, item)| item.project.is_some() && item.label.is_some())
            .take(12)
            .map(|(_, item)| item.title())
            .collect();
        self.shelf.ranking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(300))
                .await;
            let q = query.chars().take(350).collect::<String>();
            let related = if labels.is_empty()
                || q.split_whitespace().count() < 3
                || relevance(&q, &q) == 0
            {
                HashSet::default()
            } else {
                cx.background_spawn(async move {
                    let strings = std::iter::once(q)
                        .chain(labels.iter().cloned())
                        .collect::<Vec<_>>();
                    let mask = crate::desktop::related_labels(&strings);
                    labels
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, label)| (mask & (1 << i) != 0).then_some(label))
                        .collect()
                })
                .await
            };
            this.update(cx, |this, cx| {
                if !this.closing
                    && this.shelf.state.generation == generation
                    && this.projects.selected == project
                    && this.editor.read(cx).text(cx) == query
                {
                    this.shelf.related = related;
                    this.shelf.query = query;
                    cx.notify();
                }
            })
            .ok();
        }));
    }
    pub(super) fn note_activity(&self, path: &Path, attached: bool, cx: &Context<Self>) {
        let Some(file) = self.projects.recent_path() else {
            return;
        };
        let Some(brain) = self.brain.clone() else {
            return;
        };
        if !self.shelf.state.enabled || !self.same_brain(cx) {
            return;
        }
        let project = self.projects.selected.clone();
        let relative = path.to_owned();
        let generation = self.shelf.state.generation;
        cx.background_spawn(async move {
            let Some(note) = proactive::shelf_note(&brain, &relative) else {
                return;
            };
            if shelf::update(&file, |s| {
                if !s.enabled || s.generation != generation {
                    return Ok(());
                }
                let now = chrono::Utc::now().timestamp();
                // Corroborate only an existing approved resource. Never add
                // unrelated links found in the note to the passive shelf.
                for entry in s
                    .items
                    .values_mut()
                    .filter(|e| e.project == project && e.source.site().is_some())
                {
                    if note
                        .split(|c: char| c.is_whitespace() || "()[]<>".contains(c))
                        .any(|word| Source::link(word).as_ref() == Some(&entry.source))
                    {
                        entry.buckets.entry(now / 60 * 60).or_default().linked = true;
                    }
                }
                let source = Source {
                    kind: Kind::Note,
                    value: relative.to_string_lossy().into_owned(),
                };
                let id = source.key(&project);
                if s.dismissed.contains_key(&id) {
                    return Ok(());
                }
                let entry = s.items.entry(id).or_insert(Entry {
                    source,
                    project,
                    last: 0,
                    keep: 0,
                    label: None,
                    buckets: Default::default(),
                });
                let returned = now - entry.last >= 30;
                let bucket = entry.buckets.entry(now / 60 * 60).or_default();
                bucket.edit |= attached;
                if returned {
                    bucket.visits += 1;
                }
                entry.last = now;
                Ok(())
            })
            .is_err()
            {
                log::warn!("Could not save Recent activity");
            }
        })
        .detach();
    }

    fn allow_offer(&self, cx: &App) -> bool {
        self.selection.is_none()
            && !self.composing
            && self.task_meeting.is_none()
            && self.editor.read(cx).text(cx).is_empty()
            && !native_capture::recording(cx)
            && !crate::desktop::dispatch(crate::desktop::PRESENTING, &[])
            && !self.dot_inbox.as_ref().is_some_and(|inbox| {
                inbox
                    .items
                    .iter()
                    .any(|w| w.status == dot_work::Status::NeedsYou)
            })
    }
    pub(super) fn recent_panel(&self, all: bool, cx: &Context<Self>) -> Option<AnyElement> {
        if (!all
            && !self.shelf.settings
            && self.shelf.state.items.is_empty()
            && self.shelf.undo.is_none())
            || self.brain.is_none()
            || self.selection.is_some()
            || self.composing
            || crate::desktop::dispatch(crate::desktop::PRESENTING, &[])
        {
            return None;
        }
        let mut body = v_flex()
            .w_full()
            .gap_1()
            .p_1()
            .rounded_md()
            .bg(cx.theme().colors().element_background);
        if self.shelf.settings {
            let enabled = self.shelf.state.enabled;
            body = body.child(
                h_flex()
                    .child(Label::new("Recent settings"))
                    .child(div().flex_1())
                    .child(Button::new("done-recent", "Done").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.shelf.settings = false;
                            cx.notify();
                        },
                    ))),
            );
            if self.shelf.unavailable {
                return Some(
                    body.child(small("Local data unavailable. Original file preserved."))
                        .into_any_element(),
                );
            }
            body = body
                .child(small(
                    "Use activity on notes you open or attach in this Brain.",
                ))
                .child(
                    Button::new(
                        "toggle-recent",
                        if enabled {
                            "Turn off and clear note activity"
                        } else {
                            "Suggest from Brain notes"
                        },
                    )
                    .tab_index(0_isize)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_recent(
                            move |s| {
                                s.enabled = !enabled;
                                if enabled {
                                    s.clear_notes(chrono::Utc::now().timestamp());
                                }
                                Ok(())
                            },
                            cx,
                        )
                    })),
                )
                .child(
                    Button::new(
                        "clear-recent",
                        "Clear activity · Keep saved items and watches",
                    )
                    .tab_index(0_isize)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.change_recent(
                            |s| {
                                s.clear(chrono::Utc::now().timestamp());
                                Ok(())
                            },
                            cx,
                        )
                    })),
                );
            let connected = self.shelf.state.tabs || self.shelf.pairing;
            body=body.child(small("Suggest from work tabs · Share approved links, labels and active time with this Brain and project. Example · Onboarding prototype."))
                .child(Button::new("work-tabs",if connected{"Disconnect Chrome and clear tab activity"}else{"Register Chrome host and copy pairing code"}).on_click(cx.listener(move |this,_,_,cx|this.pair_tabs(connected,cx))));
            if !connected {
                body = body.child(
                    Button::new("reset-pairing", "Remove previous Chrome pairing")
                        .on_click(cx.listener(|this, _, _, cx| this.pair_tabs(true, cx))),
                );
            }
            if self.shelf.pairing && !self.shelf.state.tabs {
                body = body.child(small(
                    "Paste the code in Brainz Work Tabs within 5 minutes. Reopen after pairing.",
                ));
            }
            let off = self.shelf.state.offers_off;
            body = body.child(
                Button::new(
                    "watch-off",
                    if off {
                        "Suggest watches"
                    } else {
                        "Don’t suggest watches"
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.shelf.offer = None;
                    this.change_recent(
                        move |s| {
                            s.offers_off = !off;
                            s.returns.clear();
                            Ok(())
                        },
                        cx,
                    );
                })),
            );
            for (i, site) in self.shelf.state.blocked.iter().cloned().enumerate() {
                body = body.child(
                    Button::new(("unblock", i), format!("Unblock {site}")).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let site = site.clone();
                            this.change_recent(
                                move |s| {
                                    s.blocked.remove(&site);
                                    Ok(())
                                },
                                cx,
                            );
                        },
                    )),
                );
            }
            return Some(body.into_any_element());
        }
        let now = chrono::Utc::now().timestamp();
        let mut entries = self.shelf.state.ranked(&self.projects.selected, now);
        let typing = !all && !self.editor.read(cx).text(cx).trim().is_empty();
        if typing {
            let score = |item: &Entry| {
                relevance(&self.shelf.query, &item.title()) * 2
                    + usize::from(self.shelf.related.contains(&item.title()))
            };
            entries.retain(|(_, item)| {
                score(item) > 0
                    && self
                        .command
                        .sources
                        .selection_index(&item.source.excerpt())
                        .is_none()
            });
            entries.sort_by_key(|(_, item)| std::cmp::Reverse(score(item)));
            entries.truncate(3);
        } else if !all {
            entries.truncate(4);
        }
        if !all && entries.is_empty() && self.shelf.undo.is_none() {
            return None;
        }
        let open = all || typing || self.shelf.state.expanded || self.shelf.offer.is_some();
        let heading = if typing {
            "Suggested context"
        } else {
            "Recently working on"
        };
        let label = if let Some((_, first)) = entries.first() {
            format!(
                "{heading} · {}{}",
                first.title().chars().take(19).collect::<String>(),
                if entries.len() > 1 {
                    format!(" +{}", entries.len() - 1)
                } else {
                    String::new()
                }
            )
        } else {
            heading.into()
        };
        let mut header = h_flex().child(
            Button::new("expand-recent", label)
                .tab_index(0_isize)
                .size(ButtonSize::Compact)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.change_recent(
                        |s| {
                            s.expanded = !s.expanded;
                            Ok(())
                        },
                        cx,
                    )
                })),
        );
        if all {
            header = header.child(
                Button::new("recent-setup", "Settings").on_click(cx.listener(
                    |this, _, window, cx| {
                        this.dismiss_add_menu(window, cx);
                        this.shelf.settings = true;
                        cx.notify();
                    },
                )),
            );
        }
        if let Some(id) = self.shelf.undo.clone() {
            header = header.child(Button::new("undo-shelf", "Undo").on_click(cx.listener(
                move |this, _, _, cx| {
                    let id = id.clone();
                    this.shelf.undo = None;
                    this.change_recent(
                        move |s| {
                            s.dismissed.remove(&id);
                            Ok(())
                        },
                        cx,
                    );
                },
            )));
        }
        body = body.child(header);
        if !open {
            return Some(body.into_any_element());
        }
        let mut list = v_flex()
            .id("recent-rows")
            .max_h(px(240.))
            .overflow_y_scroll()
            .gap_1();
        if entries.is_empty() {
            list = list.child(small("Keep a selection or enable suggestions in Settings."));
        }
        for (index, (id, entry)) in entries.into_iter().enumerate() {
            let key = id.clone();
            let item = entry.source.clone();
            let name = entry.title();
            let mut row = v_flex()
                .flex_none()
                .gap_1()
                .p_1()
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Icon::new(if item.kind == Kind::Note {
                                IconName::FileMarkdown
                            } else {
                                IconName::Link
                            })
                            .size(IconSize::Small),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Button::new(
                                    ("recent-item", index),
                                    name.chars().take(29).collect::<String>(),
                                )
                                .aria_label(name)
                                .tab_index(0_isize)
                                .size(ButtonSize::Compact)
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        if item.kind == Kind::Note {
                                            this.open_brain_file(Path::new(&item.value), cx)
                                                .log_err();
                                        } else if item.site().is_some() {
                                            cx.open_url(&item.value);
                                        } else {
                                            this.dismiss_add_menu(window, cx);
                                            this.preview_selection(
                                                item.value.clone(),
                                                false,
                                                window,
                                                cx,
                                            );
                                        }
                                    },
                                )),
                            ),
                        )
                        .child(
                            Button::new(("recent-review", index), "Review")
                                .tab_index(0_isize)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.shelf.preview =
                                        if this.shelf.preview.as_ref() == Some(&key) {
                                            None
                                        } else {
                                            Some(key.clone())
                                        };
                                    cx.notify();
                                })),
                        ),
                )
                .child(small(format!(
                    "{} · {}",
                    entry.source.kind.label(),
                    entry.reason(now)
                )));
            if let Some((offer, count)) = &self.shelf.offer
                && offer == &id
                && !all
                && self.allow_offer(cx)
            {
                let source = entry.source.clone();
                let key = id.clone();
                row = row
                    .child(small(format!("Checked {count} times this week. Watch it?")))
                    .child(
                        h_flex()
                            .child(Button::new("offer-watch", "Set a target").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.shelf.offer = None;
                                    this.configure_watch(source.clone(), window, cx);
                                }),
                            ))
                            .child(Button::new("hide-watch", "Dismiss").on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let key = key.clone();
                                    this.shelf.offer = None;
                                    this.change_recent(
                                        move |s| {
                                            s.declined.insert(key, now + 30 * DAY);
                                            Ok(())
                                        },
                                        cx,
                                    );
                                },
                            ))),
                    );
            }
            if self.shelf.preview.as_ref() == Some(&id) {
                let item = entry.source.clone();
                let target = item.clone();
                let saved = entry.keep > now;
                let mut controls = h_flex().gap_1().child(
                    Button::new(("use-recent", index), "Use selected context")
                        .size(ButtonSize::Compact)
                        .tab_index(0_isize)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.dismiss_add_menu(window, cx);
                            if item.kind == Kind::Note {
                                if let Some(raw) = this.brain.as_deref().and_then(|brain| {
                                    proactive::shelf_note(brain, Path::new(&item.value))
                                }) {
                                    this.preview_selection(raw.clone(), false, window, cx);
                                    if let Some(preview) = &mut this.selection {
                                        preview.origin = Some((item.value.clone(), raw));
                                    }
                                } else {
                                    this.error =
                                        Some("Note unavailable. Reopen the picker.".into());
                                }
                            } else {
                                this.stage_source(&item, "", window, cx);
                            }
                        })),
                );
                if target.kind.can_watch() {
                    controls = controls.child(
                        Button::new(("watch-recent", index), "Watch this")
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.dismiss_add_menu(window, cx);
                                this.configure_watch(target.clone(), window, cx);
                            })),
                    )
                }
                let key = id.clone();
                let mut actions = h_flex().child(
                    Button::new(
                        ("remove-recent", index),
                        if saved { "Remove" } else { "Dismiss" },
                    )
                    .size(ButtonSize::Compact)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let key = key.clone();
                        if !saved {
                            this.shelf.undo = Some(key.clone());
                        }
                        this.change_recent(
                            move |s| {
                                if saved {
                                    s.items.remove(&key);
                                } else {
                                    s.dismissed.insert(key, now + 7 * DAY);
                                }
                                Ok(())
                            },
                            cx,
                        );
                    })),
                );
                let source = entry.source.clone();
                actions = actions.child(
                    Button::new(
                        ("keep-recent", index),
                        if saved { "Extend 7d" } else { "Keep for later" },
                    )
                    .size(ButtonSize::Compact)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.keep_source(source.clone(), cx)),
                    ),
                );
                if let Some(site) = entry.source.site() {
                    actions = actions.child(
                        Button::new(("block-site", index), "Never suggest site")
                            .size(ButtonSize::Compact)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let site = site.clone();
                                this.change_recent(
                                    move |s| {
                                        s.forget_site(&site, now);
                                        s.blocked.insert(site);
                                        Ok(())
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                row = row
                    .child(div().text_size(px(12.)).child(entry.source.excerpt()))
                    .child(controls)
                    .child(actions);
            }
            list = list.child(row);
        }
        Some(body.child(list).into_any_element())
    }
}

#[test]
fn relevance_requires_distinctive_terms() {
    assert!(
        relevance(
            "How did the activation experiment do?",
            "Activation experiment report"
        ) > 0
    );
    assert_eq!(relevance("What changed?", "Weekly report"), 0);
    assert_eq!(
        relevance("Can you make this shorter?", "Activation dashboard"),
        0
    );
}
