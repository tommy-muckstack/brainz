use super::*;
use crate::{codex_work::integrations, sticky_links};
use chrono::{Datelike, NaiveDate};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Attachments {
    event: Option<CalendarEvent>,
    speakers: Vec<String>,
    invite: integrations::Invite,
    notes: Vec<proactive::MeetingLink>,
    titles: HashMap<String, String>,
    show_all: bool,
    transcripts_open: bool,
    expanded: bool,
    lookup: Option<gpui::Task<()>>,
}

fn recorded_speakers(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let Some((_, transcript)) = text.rsplit_once("# Meeting transcript\n\n") else {
        return names;
    };
    for paragraph in transcript.split("\n\n") {
        if let Some((label, _)) = paragraph
            .strip_prefix("**")
            .and_then(|line| line.split_once("**  "))
            && let Some((name, _)) = label.split_once(" · ")
            && !matches!(name, "Me" | "You" | "Call" | "")
            && !names.iter().any(|existing| existing == name)
        {
            names.push(name.to_owned());
        }
    }
    names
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
            let capture = meeting.capture;
            let (notes, speakers) = cx
                .background_spawn(async move {
                    let brain = brain.filter(|brain| {
                        proactive::route(brain).ok().flatten().as_ref() == Some(&notes_root)
                    })?;
                    let speakers = capture
                        .and_then(|id| native_capture::recording_text(&brain, id))
                        .map(|text| recorded_speakers(&text))
                        .unwrap_or_default();
                    Some((
                        proactive::meeting_links(&brain, &title)
                            .log_err()
                            .unwrap_or_default(),
                        speakers,
                    ))
                })
                .await
                .unwrap_or_default();
            if this
                .update(cx, |this, cx| {
                    if let Some(brief) = &mut this.brief
                        && brief.meeting.key == meeting.key
                    {
                        brief.attachments.notes = notes;
                        brief.attachments.speakers = speakers;
                        cx.notify();
                    }
                })
                .is_err()
            {
                return;
            }
            let invite = if let Some(event) = event {
                let root = root.clone();
                cx.background_spawn(
                    async move { integrations::meeting_invite(&root, &event).await },
                )
                .await
            } else {
                None
            };
            let Ok(Some(documents)) = this.update(cx, |this, cx| {
                let brief = this
                    .brief
                    .as_mut()
                    .filter(|brief| brief.meeting.key == meeting.key)?;
                if let Some(invite) = invite {
                    brief.attachments.invite = invite;
                    cx.notify();
                }
                Some(Links::for_meeting(&brief.attachments).missing_titles())
            }) else {
                return;
            };
            for id in documents {
                let root = root.clone();
                let document = id.clone();
                if let Some(title) = cx
                    .background_spawn(async move {
                        integrations::document_title(&root, &document).await
                    })
                    .await
                {
                    this.update(cx, |this, cx| {
                        if let Some(brief) = &mut this.brief
                            && brief.meeting.key == meeting.key
                        {
                            brief.attachments.titles.insert(id, title);
                            cx.notify();
                        }
                    })
                    .log_err();
                }
            }
        }));
    }
}

#[derive(Default)]
struct Links {
    invite: Option<String>,
    entries: Vec<Attachment>,
    indices: HashMap<String, usize>,
}

struct Attachment {
    url: String,
    label: String,
    icon: IconName,
    document: Option<String>,
    named: bool,
    transcript: Option<&'static str>,
    date: Option<NaiveDate>,
}

fn transcript_source(host: &str, name: &str) -> Option<&'static str> {
    match host {
        "notes.wisprflow.ai" => Some("Wispr Flow"),
        "notes.granola.ai" | "app.granola.ai" => Some("Granola"),
        "app.fireflies.ai" => Some("Fireflies"),
        "docs.google.com" if name.to_lowercase().contains("notes by gemini") => Some("Google Meet"),
        _ if name
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word == "transcript") =>
        {
            Some(
                if host == "docs.google.com" || name.starts_with("Google Meet") {
                    "Google Meet"
                } else {
                    "Transcript"
                },
            )
        }
        _ => None,
    }
}

impl Links {
    fn add(&mut self, link: &str, name: Option<&str>, date: Option<NaiveDate>) {
        let Ok(url) = url::Url::parse(link) else {
            return;
        };
        let Some(host) = url.host_str() else { return };
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || matches!(host, "meet.google.com" | "tel.meet")
            || (host == "g.co" && url.path().starts_with("/meet"))
            || (host == "support.google.com" && url.path().starts_with("/meet/"))
        {
            return;
        }
        if host == "calendar.google.com"
            && (url.query_pairs().any(|(k, _)| k == "eid") || url.path().contains("/eventedit/"))
        {
            self.invite.get_or_insert_with(|| url.to_string());
            return;
        }

        let file = integrations::google_file(link);
        let key = file
            .as_ref()
            .map_or_else(|| url.to_string(), |(kind, id)| format!("{kind}/{id}"));
        let document = file.and_then(|(kind, id)| (kind == integrations::DRIVE).then_some(id));
        let (site, generic) = sticky_links::describe(link);
        let useful = |label: &str| {
            !label.is_empty()
                && !label.contains("://")
                && label != generic
                && label != host
                && !matches!(
                    label.to_ascii_lowercase().as_str(),
                    "attachment"
                        | "link"
                        | "here"
                        | "transcript"
                        | "meeting transcript"
                        | "google meet transcript"
                        | "meeting agenda"
                )
        };
        let name = name.map(str::trim).unwrap_or_default();
        let label = if useful(name) {
            name.to_owned()
        } else {
            let cached = sticky_links::label(link, None).1;
            if !useful(&cached) && name == "Meeting agenda" {
                name.to_owned()
            } else {
                cached
            }
        };
        let named = useful(&label);
        let transcript = transcript_source(host, name).or_else(|| transcript_source(host, &label));
        if let Some(entry) = self
            .indices
            .get(&key)
            .and_then(|index| self.entries.get_mut(*index))
        {
            entry.transcript = entry.transcript.or(transcript);
            entry.date = entry.date.or(date);
            if !entry.named && (named || label == "Meeting agenda") {
                entry.label = label;
                entry.named = named;
            }
            return;
        }
        self.indices.insert(key, self.entries.len());
        self.entries.push(Attachment {
            label,
            named,
            url: url.to_string(),
            icon: site.icon(),
            document,
            transcript,
            date,
        });
    }

    fn extract(&mut self, text: &str, date: Option<NaiveDate>) {
        for link in sticky_links::find(&text.replace("&amp;", "&")) {
            self.add(&link.url, link.name.as_deref(), date);
        }
    }

    fn for_meeting(files: &Attachments) -> Self {
        let mut links = Self {
            invite: files.invite.url.clone(),
            ..Default::default()
        };
        let date = files.event.as_ref().map(|event| event.start.date_naive());
        for (label, url) in &files.invite.files {
            links.add(url, Some(label), date);
        }
        if let Some(event) = &files.event {
            if let Some(url) = &event.url {
                links.add(url, None, date);
            }
            if let Some(notes) = &event.notes {
                links.extract(notes, date);
            }
            if let Some(location) = &event.location {
                links.extract(location, date);
            }
        }
        let invite = links.invite.take();
        for link in &files.notes {
            links.add(&link.url, link.name.as_deref(), link.date);
        }
        // A calendar URL in a past note must never replace the current event.
        links.invite = invite;
        links
    }

    fn collect(brief: &AgentArtifact, text: &str) -> Self {
        let files = &brief.attachments;
        let mut links = Self::for_meeting(files);
        let invite = links.invite.take();
        for part in &brief.parts {
            if part.key == brief.selected {
                links.extract(&brief.markdown(text.to_owned()), None);
            } else {
                links.extract(&part.body, None);
            }
        }
        links.invite = invite;
        for entry in &mut links.entries {
            if let Some(title) = entry.document.as_ref().and_then(|id| files.titles.get(id)) {
                entry.label = title.clone();
                entry.named = true;
                entry.transcript = entry
                    .transcript
                    .or_else(|| transcript_source("docs.google.com", title));
            }
        }
        links
    }

    fn missing_titles(self) -> Vec<String> {
        self.entries
            .into_iter()
            .filter(|entry| !entry.named && entry.transcript.is_none())
            .filter_map(|entry| entry.document)
            .take(3)
            .collect()
    }
}

fn short_date(date: NaiveDate) -> String {
    date.format(if date.year() == Local::now().year() {
        "%b %-d"
    } else {
        "%b %-d, %Y"
    })
    .to_string()
}

impl Attachment {
    fn caption(&self) -> (String, Option<String>) {
        let date = self.date.map(short_date);
        if let Some(source) = self.transcript {
            let byline = match date {
                Some(date) => format!("{source} · {date}"),
                None => source.to_owned(),
            };
            if self.named {
                return (self.label.clone(), Some(byline));
            }
            return (byline, None);
        }
        (
            self.label.clone(),
            if !self.named && self.document.is_some() {
                date
            } else {
                None
            },
        )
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
        let frame = cx
            .try_global::<MenuState>()
            .and_then(|state| state.recorder.captions_for(&self.root, &brief.meeting, cx));
        let mut speakers = Vec::new();
        if let Some(frame) = frame {
            // Keep assigned turns accessible after they leave the rolling caption window.
            for (name, time) in frame
                .lines
                .iter()
                .chain(&frame.partials)
                .filter(|line| line.speaker == "Call")
                .map(|line| (frame.speakers.remote(&line.time), line.time.clone()))
                .chain(
                    frame
                        .first_remote
                        .iter()
                        .map(|time| (frame.speakers.remote(time), time.clone())),
                )
                .chain(frame.speakers.assigned())
            {
                if !speakers.iter().any(|(label, _)| label == name) {
                    speakers.push((name.to_owned(), Some((frame.session, time))));
                }
            }
        } else {
            speakers.extend(files.speakers.iter().cloned().map(|name| (name, None)));
        }
        if !speakers.is_empty() {
            nav = nav.child(
                div()
                    .mt_4()
                    .mb_2()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .child("Speakers"),
            );
            for (index, (name, action)) in speakers.into_iter().enumerate() {
                nav = nav.child(
                    h_flex()
                        .id(("brief-speaker", index))
                        .debug_selector(|| "brief-speaker".into())
                        .min_w_0()
                        .w_full()
                        .flex_none()
                        .gap_1()
                        .p_1()
                        .rounded_md()
                        .text_size(px(13.))
                        .text_color(rgb(INK))
                        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .when_some(action, |row, (session, time)| {
                            row.cursor_pointer()
                                .hover(|s| s.bg(rgb(TINT)))
                                .aria_label(format!("Assign speaker {name}"))
                                .tooltip(Tooltip::text(format!("Assign speaker · {name} · {time}")))
                                .child(
                                    Icon::new(IconName::ChevronDown)
                                        .size(IconSize::XSmall)
                                        .color(ink(MUTED)),
                                )
                                .on_click(move |_, _, cx| {
                                    native_capture::assign_speaker(session, &time, cx)
                                })
                        }),
                );
            }
        }
        let links = Links::collect(brief, &self.last_text);
        let invite = links.invite;
        if links.entries.is_empty() && files.event.is_none() {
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
        let row = |index: usize, label: String, icon: IconName, detail: Option<String>| {
            h_flex()
                .id(("brief-link", index))
                .w_full()
                .min_w_0()
                .flex_none()
                .gap_2()
                .rounded_md()
                .py_1()
                .px_1()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(TINT)))
                .text_color(rgb(INK))
                .text_size(px(13.))
                .child(Icon::new(icon).size(IconSize::Small).color(ink(MUTED)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .child(label.split_whitespace().collect::<Vec<_>>().join(" ")),
                        )
                        .when_some(detail, |column, detail| {
                            column.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .w_full()
                                    .truncate()
                                    .child(detail),
                            )
                        }),
                )
        };
        if let Some(event) = &files.event {
            nav = nav.child(
                row(
                    0,
                    "Calendar invite".into(),
                    IconName::BrainzCalendar,
                    Some(short_date(event.start.date_naive())),
                )
                .aria_label("Calendar invite")
                .tooltip(Tooltip::text(format!(
                    "Calendar invite · {}\n{}",
                    event.start.format("%b %-d, %Y · %-I:%M %p"),
                    event.title
                )))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(url) = &invite {
                        cx.open_url(url);
                    } else if let Some(brief) = &mut this.brief {
                        brief.attachments.expanded = !brief.attachments.expanded;
                        cx.notify();
                    }
                })),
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
        let (mut transcripts, mut documents): (Vec<_>, Vec<_>) = links
            .entries
            .into_iter()
            .partition(|entry| entry.transcript.is_some());
        let attachment = |index: usize, entry: Attachment| {
            let (title, detail) = entry.caption();
            let url = entry.url;
            let tooltip = format!("{title}\n{url}");
            row(index, title.clone(), entry.icon, detail)
                .aria_label(title)
                .tooltip(Tooltip::text(tooltip))
                .on_click(move |_, _, cx| cx.open_url(&url))
        };
        let disclosure = |index, label: String, expanded, selector: &'static str| {
            row(
                index,
                label,
                if expanded {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                },
                None,
            )
            .debug_selector(move || selector.into())
        };
        const VISIBLE: usize = 4;
        documents.sort_by_key(|entry| !(entry.named || entry.document.is_some()));
        let count = documents.len();
        let limit = if files.show_all { count } else { VISIBLE };
        for (index, entry) in documents.into_iter().take(limit).enumerate() {
            nav = nav.child(attachment(index + 1, entry));
        }
        if count > VISIBLE {
            let label = if files.show_all {
                "Show less".to_owned()
            } else {
                format!("{} more", count - VISIBLE)
            };
            nav = nav.child(
                disclosure(count + 1, label, files.show_all, "more-attachments").on_click(
                    cx.listener(|this, _, _, cx| {
                        if let Some(brief) = &mut this.brief {
                            brief.attachments.show_all = !brief.attachments.show_all;
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        if !transcripts.is_empty() {
            let label = format!("Transcripts · {}", transcripts.len());
            nav = nav.child(
                disclosure(
                    count + 2,
                    label,
                    files.transcripts_open,
                    "transcript-toggle",
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(brief) = &mut this.brief {
                        brief.attachments.transcripts_open = !brief.attachments.transcripts_open;
                        cx.notify();
                    }
                })),
            );
            if files.transcripts_open {
                transcripts.sort_by_key(|entry| std::cmp::Reverse(entry.date));
                for (index, entry) in transcripts.into_iter().enumerate() {
                    nav = nav.child(
                        attachment(count + 3 + index, entry)
                            .ml_2()
                            .debug_selector(move || format!("transcript-link-{index}")),
                    );
                }
            }
        }
        nav
    }
}

#[test]
fn attachments_preserve_labels_and_reject_non_web_targets() {
    let mut links = Links::default();
    links.extract("https://docs.google.com/document/d/a/", None);
    links.extract(
        "[Agenda](https://docs.google.com/document/u/0/d/a/edit?usp=sharing)",
        None,
    );
    links.add("file:///tmp/test", None, None);
    links.add("https://example.com@other.example.com/", None, None);
    assert_eq!(links.entries.len(), 1);
    assert_eq!(links.entries[0].label, "Agenda");
    assert!(links.missing_titles().is_empty());
    let mut links = Links::default();
    let kit = "https://app4.greenhouse.io/guides/123/interview?application_id=456";
    links.add(kit, None, None);
    let entry = links.entries.last().expect("interview kit");
    assert_eq!(entry.url, kit);
    assert_eq!(entry.caption().0, "app4.greenhouse.io");
}

#[test]
fn call_controls_stay_out_and_transcripts_keep_their_original_dates() {
    let date = NaiveDate::from_ymd_opt(2026, 12, 3).expect("date");
    let mut links = Links::default();
    links.extract("https://meet.google.com/abc-defg-hij https://tel.meet/abc-defg-hij https://support.google.com/meet/answer/123 https://g.co/meet/help", Some(date));
    assert!(links.entries.is_empty());
    links.extract(
        "https://notes.wisprflow.ai/n/1 [Product sync](https://notes.granola.ai/d/2)",
        Some(date),
    );
    links.add(
        "https://docs.google.com/document/d/doc/edit",
        Some("Meeting transcript"),
        Some(date),
    );
    links.add(
        "https://docs.google.com/document/d/doc",
        Some("Weekly sync"),
        None,
    );
    assert_eq!(links.entries.len(), 3);
    let day = short_date(date);
    assert_eq!(
        links.entries[0].caption(),
        (format!("Wispr Flow · {day}"), None)
    );
    assert_eq!(
        links.entries[1].caption(),
        ("Product sync".into(), Some(format!("Granola · {day}")))
    );
    assert_eq!(
        links.entries[2].caption(),
        ("Weekly sync".into(), Some(format!("Google Meet · {day}")))
    );
    assert!(links.missing_titles().is_empty());
}

#[test]
fn only_missing_doc_titles_from_meeting_sources_are_looked_up() {
    let mut files = Attachments::default();
    files.invite.files.push((
        "Project review".into(),
        "https://docs.google.com/document/d/review".into(),
    ));
    for id in ["review", "first", "second", "third", "fourth"] {
        files.notes.push(proactive::MeetingLink {
            url: format!("https://docs.google.com/document/d/{id}/edit"),
            name: None,
            date: None,
        });
    }
    files.notes.push(proactive::MeetingLink {
        url: "https://calendar.google.com/calendar/event?eid=previous".into(),
        name: None,
        date: None,
    });
    let links = Links::for_meeting(&files);
    assert!(links.invite.is_none());
    assert_eq!(links.entries.len(), 5);
    assert_eq!(links.entries[0].label, "Project review");
    assert_eq!(links.missing_titles(), ["first", "second", "third"]);
}

#[gpui::test]
fn transcripts_and_extra_links_expand_independently(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let settings = settings::SettingsStore::test(cx);
        cx.set_global(settings);
        cx.set_global(db::AppDatabase::test_new());
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
    });
    let body = "https://notes.wisprflow.ai/n/1 https://notes.granola.ai/d/2 https://meet.google.com/join https://example.test/a https://example.test/b https://example.test/c https://example.test/d https://docs.google.com/document/d/example";
    let work = serde_json::from_value(serde_json::json!({
        "id":Uuid::new_v4(),"title":"Weekly","status":"ready","result":body,
        "meeting":{"key":"one","calendar":"Work","start":Local::now(),"duration_seconds":123,"title":"Weekly"},
        "sections":[{"key":"live:prep:a","title":"Weekly","body":body,"done":false}],
        "milestone":"Finished","updated_at":chrono::Utc::now()
    })).expect("meeting");
    let (note, cx) = cx.add_window_view(|window, cx| {
        ResultNote::new(
            PathBuf::new(),
            work,
            "Weekly".into(),
            worker_faces::FACES[0],
            true,
            window,
            cx,
        )
    });
    cx.simulate_resize(gpui::size(px(1080.), px(780.)));
    cx.run_until_parked();
    note.update(cx, |note, cx| {
        let brief = note.brief.as_mut().expect("brief");
        brief
            .attachments
            .titles
            .insert("example".into(), "Launch plan".into());
        let links = Links::collect(brief, &note.last_text);
        assert!(
            links
                .entries
                .iter()
                .any(|entry| entry.label == "Launch plan")
        );
        cx.notify();
    });
    cx.run_until_parked();
    let edge = cx.debug_bounds("contents-edge").expect("contents edge");
    cx.simulate_mouse_move(edge.center(), None, Default::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("transcript-link-0").is_none());
    for (selector, visible) in [
        ("transcript-toggle", true),
        ("more-attachments", true),
        ("transcript-toggle", false),
    ] {
        let point = cx.debug_bounds(selector).expect("disclosure").center();
        cx.simulate_click(point, Default::default());
        cx.run_until_parked();
        assert_eq!(cx.debug_bounds("transcript-link-0").is_some(), visible);
    }
    note.read_with(cx, |note, _| {
        assert!(note.brief.as_ref().expect("brief").attachments.show_all)
    });
}

#[test]
fn saved_brief_lists_only_recorded_remote_names_once() {
    let saved = "**Notes · 00:01**  ignored\n\n# Meeting transcript\n\n**Ada · 00:02**  Hi\n\n**Me · 00:05**  Hello\n\n**Ada · 00:08**  Thanks\n\n**Sam · 00:09**  Hey";
    assert_eq!(recorded_speakers(saved), ["Ada", "Sam"]);
}
