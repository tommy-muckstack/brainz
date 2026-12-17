use super::*;
use crate::{codex_work::integrations, sticky_links};

#[derive(Default)]
pub(super) struct Attachments {
    event: Option<CalendarEvent>,
    invite: integrations::Invite,
    notes: Vec<sticky_links::Link>,
    expanded: bool,
    lookup: Option<gpui::Task<()>>,
}

impl AgentArtifact {
    pub(in crate::capture_menu::result_note) fn load_attachments(
        &mut self,
        root: &Path,
        cx: &mut Context<ResultNote>,
    ) {
        if self.task() || self.running.is_some() || self.review.is_some() {
            return;
        }
        let meeting = self.meeting.clone();
        let event = cx
            .try_global::<MenuState>()
            .and_then(|menu| {
                menu.events
                    .iter()
                    .find(|event| proactive::key(event) == meeting.key)
            })
            .cloned()
            .or_else(|| meeting.event.as_deref().cloned());
        self.attachments.event = event.clone();
        let brain = crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned());
        let root = root.to_owned();
        self.attachments.lookup = Some(cx.spawn(async move |this, cx| {
            let notes_root = root.clone();
            let title = meeting.title.clone();
            let notes = cx
                .background_spawn(async move {
                    let brain = brain.filter(|brain| {
                        proactive::route(brain).ok().flatten().as_ref() == Some(&notes_root)
                    })?;
                    proactive::meeting_links(&brain, &title).log_err()
                })
                .await
                .unwrap_or_default();
            if this
                .update(cx, |this, cx| {
                    if let Some(brief) = &mut this.brief
                        && brief.meeting.key == meeting.key
                    {
                        brief.attachments.notes = notes;
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            if let Some(event) = event
                && let Some(invite) = cx
                    .background_spawn(
                        async move { integrations::meeting_invite(&root, &event).await },
                    )
                    .await
            {
                this.update(cx, |this, cx| {
                    if let Some(brief) = &mut this.brief
                        && brief.meeting.key == meeting.key
                    {
                        brief.attachments.invite = invite;
                        cx.notify();
                    }
                })
                .log_err();
            }
        }));
    }
}

#[derive(Default)]
struct Links {
    seen: HashSet<String>,
    entries: Vec<(String, String, IconName)>,
}

impl Links {
    fn add(&mut self, link: &str, name: Option<&str>) {
        let Ok(url) = url::Url::parse(link) else {
            return;
        };
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return;
        }
        let mut key = url.to_string();
        if url.host_str() == Some("docs.google.com")
            && let Some((kind, tail)) = url.path().split_once("/d/")
            && let Some(id) = tail.split('/').next().filter(|id| !id.is_empty())
        {
            key = format!("{kind}/{id}");
        }
        if !self.seen.insert(key) {
            return;
        }
        let (site, label) = sticky_links::label(link, name);
        self.entries.push((label, url.to_string(), site.icon()));
    }
    fn extract(&mut self, text: &str) {
        for link in sticky_links::find(&text.replace("&amp;", "&")) {
            self.add(&link.url, link.name.as_deref());
        }
    }
}

impl ResultNote {
    pub(super) fn attachment_rows(
        &self,
        mut nav: gpui::Stateful<gpui::Div>,
        brief: &AgentArtifact,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let files = &brief.attachments;
        let mut links = Links::default();
        let mut invite = files.invite.url.clone();
        if let Some(event) = &files.event {
            if let Some(url) = &event.url {
                links.add(url, None);
            }
            if let Some(notes) = &event.notes {
                links.extract(notes);
            }
            if let Some(location) = &event.location {
                links.extract(location);
            }
            if invite.is_none() {
                invite = links
                    .entries
                    .iter()
                    .find(|(_, link, _)| {
                        link.starts_with("https://calendar.google.com/calendar/")
                            && (link.contains("eid=") || link.contains("/eventedit/"))
                    })
                    .map(|(_, url, _)| url.clone());
            }
        }
        let mut all = Links::default();
        for (label, url) in &files.invite.files {
            all.add(url, Some(label));
        }
        for (label, url, _) in links.entries {
            if Some(&url) != invite.as_ref() {
                all.add(&url, Some(&label));
            }
        }
        for link in &files.notes {
            all.add(&link.url, link.name.as_deref());
        }
        for part in &brief.parts {
            if part.key == brief.selected {
                all.extract(&brief.markdown(self.last_text.clone()));
            } else {
                all.extract(&part.body);
            }
        }
        if all.entries.is_empty() && files.event.is_none() {
            return nav;
        }
        nav = nav.child(
            div()
                .mt_4()
                .mb_2()
                .text_size(px(12.))
                .text_color(rgb(MUTED))
                .child("Attachments"),
        );
        let row = |index: usize, label: String, icon: IconName| {
            h_flex()
                .id(("brief-link", index))
                .gap_2()
                .rounded_md()
                .py_1()
                .px_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(TINT)))
                .text_color(rgb(INK))
                .text_size(px(13.))
                .tooltip(Tooltip::text(label.clone()))
                .child(Icon::new(icon).size(IconSize::Small).color(ink(MUTED)))
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        if let Some(event) = &files.event {
            nav = nav.child(
                row(0, "Calendar invite".into(), IconName::BrainzCalendar).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(url) = &invite {
                            cx.open_url(url);
                        } else if let Some(brief) = &mut this.brief {
                            brief.attachments.expanded = !brief.attachments.expanded;
                            cx.notify();
                        }
                    },
                )),
            );
            if files.expanded {
                let mut details = vec![
                    event.title.to_string(),
                    event.start.format("%b %-d · %-I:%M %p").to_string(),
                    event.calendar.to_string(),
                    event.attendee_names.join(", "),
                ];
                details.extend(event.notes.clone());
                let day = event
                    .start
                    .format("https://calendar.google.com/calendar/r/day/%Y/%m/%d")
                    .to_string();
                nav = nav.child(
                    v_flex()
                        .gap_1()
                        .bg(rgb(TINT))
                        .p_2()
                        .rounded_md()
                        .text_size(px(12.))
                        .text_color(rgb(INK))
                        .children(
                            details
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .map(|s| div().child(s)),
                        )
                        .child(
                            Button::new("calendar-day", "Open day")
                                .color(ink(0x3959ad))
                                .on_click(move |_, _, cx| cx.open_url(&day)),
                        ),
                );
            }
        }
        for (index, (name, url, icon)) in all.entries.into_iter().enumerate() {
            let host = url::Url::parse(&url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            let tooltip = format!("{name}\n{host}");
            nav = nav.child(
                row(index + 1, name, icon)
                    .tooltip(Tooltip::text(tooltip))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
            );
        }
        nav
    }
}

#[test]
fn attachments_preserve_labels_and_reject_non_web_targets() {
    let mut links = Links::default();
    links.extract("[Agenda](https://docs.google.com/document/d/a/edit?usp=sharing)");
    links.extract("https://docs.google.com/document/d/a/");
    links.add("file:///tmp/test", None);
    links.add("https://example.com@other.example.com/", None);
    assert_eq!(links.entries.len(), 1);
    assert_eq!(links.entries[0].0, "Agenda");
}
