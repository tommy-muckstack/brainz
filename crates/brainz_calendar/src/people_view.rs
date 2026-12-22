//! Brainz: the people you meet, from your calendar and your brain. For each
//! person: when you last met and about what, when you meet next, how often you
//! meet, and open tasks that name them. People you used to meet regularly but
//! haven't lately are called out, so keeping in touch doesn't rely on memory.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local};
use gpui::{App, EventEmitter, FocusHandle, Focusable, Task, Window, actions};
use ui::prelude::*;
use util::ResultExt as _;
use workspace::{Item, Workspace};

use crate::CalendarEvent;

actions!(
    brainz_people,
    [
        /// Opens People: who you meet, when you last met and what's open with them.
        OpenPeople
    ]
);

const PAST_DAYS: u32 = 180;
const AHEAD_DAYS: u32 = 14;
const MAX_PEOPLE: usize = 200;
const TASKS_PER_PERSON: usize = 3;
/// Met at least this often, then not for `QUIET_DAYS`: worth a hello.
const REGULAR_MEETINGS: usize = 3;
const QUIET_DAYS: i64 = 30;

pub fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &OpenPeople, window, cx| {
            PeopleView::open(workspace, window, cx);
        });
    })
    .detach();
}

#[derive(Clone, Debug, PartialEq)]
struct Meeting {
    title: String,
    start: DateTime<Local>,
}

#[derive(Clone, Debug, PartialEq)]
struct OpenTask {
    text: String,
    path: PathBuf,
}

#[derive(Clone, Debug, PartialEq)]
struct Person {
    name: String,
    met: usize,
    last: Option<Meeting>,
    next: Option<Meeting>,
    tasks: Vec<OpenTask>,
}

impl Person {
    fn quiet(&self, now: DateTime<Local>) -> bool {
        self.next.is_none()
            && self.met >= REGULAR_MEETINGS
            && self
                .last
                .as_ref()
                .is_some_and(|last| (now - last.start).num_days() >= QUIET_DAYS)
    }
}

/// Names that are really rooms, groups or bare addresses aren't people.
fn person_name(name: &str) -> Option<&str> {
    let name = name.trim();
    let lower = name.to_lowercase();
    (!name.is_empty()
        && !name.contains('@')
        && ![
            "room",
            "conference",
            "zoom",
            "meet",
            "calendar",
            "team",
            "all hands",
        ]
        .iter()
        .any(|word| lower.split_whitespace().any(|part| part == *word)))
    .then_some(name)
}

fn people_from(events: &[CalendarEvent], tasks: &[OpenTask], now: DateTime<Local>) -> Vec<Person> {
    let mut people: HashMap<String, Person> = HashMap::new();
    for event in events.iter().filter(|event| !event.all_day) {
        for name in event
            .guest_names
            .iter()
            .filter_map(|name| person_name(name))
        {
            let person = people.entry(name.to_lowercase()).or_insert_with(|| Person {
                name: name.to_owned(),
                met: 0,
                last: None,
                next: None,
                tasks: Vec::new(),
            });
            let meeting = Meeting {
                title: event.title.trim().to_owned(),
                start: event.start,
            };
            if event.start <= now {
                person.met += 1;
                if person
                    .last
                    .as_ref()
                    .is_none_or(|last| last.start < event.start)
                {
                    person.last = Some(meeting);
                }
            } else if person
                .next
                .as_ref()
                .is_none_or(|next| next.start > event.start)
            {
                person.next = Some(meeting);
            }
        }
    }
    for person in people.values_mut() {
        let full = person.name.to_lowercase();
        let first = full
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        person.tasks = tasks
            .iter()
            .filter(|task| {
                let lower = task.text.to_lowercase();
                lower.contains(&full)
                    || (first.chars().count() > 2
                        && (lower.starts_with(&format!("{first}:"))
                            || lower.starts_with(&format!("@{first}"))))
            })
            .take(TASKS_PER_PERSON)
            .cloned()
            .collect();
    }
    let mut people: Vec<Person> = people.into_values().collect();
    people.sort_by(|a, b| {
        let rank = |person: &Person| {
            if person.next.is_some() {
                0
            } else if person.quiet(now) {
                1
            } else {
                2
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| match (&a.next, &b.next) {
                (Some(a), Some(b)) => a.start.cmp(&b.start),
                _ => std::cmp::Ordering::Equal,
            })
            .then_with(|| {
                let last = |person: &Person| person.last.as_ref().map(|last| last.start);
                last(b).cmp(&last(a))
            })
            .then_with(|| a.name.cmp(&b.name))
    });
    people.truncate(MAX_PEOPLE);
    people
}

fn open_tasks(brain: &Path) -> Vec<OpenTask> {
    let mut tasks = Vec::new();
    for (_, path) in crate::palette::search_files(brain) {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for line in text.lines().map(str::trim) {
            if let Some(task) = line
                .strip_prefix("- [ ] ")
                .or_else(|| line.strip_prefix("* [ ] "))
                .or_else(|| line.strip_prefix("☐ "))
            {
                tasks.push(OpenTask {
                    text: task.chars().take(160).collect(),
                    path: path.clone(),
                });
            }
        }
    }
    tasks
}

enum State {
    Loading,
    Ready(Vec<Person>),
    Unavailable(SharedString),
}

pub struct PeopleView {
    focus_handle: FocusHandle,
    state: State,
    _load: Option<Task<()>>,
}

impl PeopleView {
    pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let existing = workspace.items_of_type::<PeopleView>(cx).next();
        if let Some(existing) = existing {
            workspace.activate_item(&existing, true, true, window, cx);
            existing.update(cx, |view, cx| view.refresh(cx));
        } else {
            let view = cx.new(|cx| {
                let mut view = PeopleView {
                    focus_handle: cx.focus_handle(),
                    state: State::Loading,
                    _load: None,
                };
                view.refresh(cx);
                view
            });
            workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let brain = crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned());
        self._load = Some(cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn(async move {
                    let tasks = brain.as_deref().map(open_tasks).unwrap_or_default();
                    match crate::load_events_span(PAST_DAYS, AHEAD_DAYS) {
                        Ok((crate::LoadState::Ready, events)) => {
                            State::Ready(people_from(&events, &tasks, Local::now()))
                        }
                        Ok(_) => State::Unavailable(
                            "Turn on calendar access on the Permissions page to see the people you meet."
                                .into(),
                        ),
                        Err(error) => State::Unavailable(format!("{error:#}").into()),
                    }
                })
                .await;
            this.update(cx, |this, cx| {
                this.state = state;
                cx.notify();
            })
            .log_err();
        }));
    }

    fn render_person(
        &self,
        index: usize,
        person: &Person,
        now: DateTime<Local>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut detail = Vec::new();
        if let Some(last) = &person.last {
            detail.push(format!(
                "Last met {} · {}",
                last.start.format("%b %-d"),
                last.title
            ));
        }
        if person.met > 1 {
            detail.push(format!("{} meetings", person.met));
        }
        let badge = if let Some(next) = &person.next {
            Label::new(format!(
                "Next {}",
                next.start.format("%a %b %-d, %-I:%M %p")
            ))
            .size(LabelSize::Small)
            .color(Color::Accent)
            .into_any_element()
        } else if person.quiet(now) {
            Label::new("Been a while")
                .size(LabelSize::Small)
                .color(Color::Warning)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let mut row = v_flex().w_full().py_1p5().child(
            h_flex()
                .w_full()
                .gap_3()
                .justify_between()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(Label::new(person.name.clone()))
                        .child(
                            Label::new(detail.join(" · "))
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                )
                .child(badge),
        );
        for (task_index, task) in person.tasks.iter().enumerate() {
            let path = task.path.clone();
            row = row.child(
                h_flex()
                    .id(("brainz-person-task", index * TASKS_PER_PERSON + task_index))
                    .gap_1()
                    .pl_2()
                    .cursor_pointer()
                    .child(
                        Icon::new(IconName::BrainzCheckboxChecked)
                            .size(IconSize::XSmall)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(task.text.clone())
                            .size(LabelSize::Small)
                            .truncate(),
                    )
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let path = path.clone();
                        if let Some(workspace) = window.root::<Workspace>().flatten() {
                            workspace.update(cx, |workspace, cx| {
                                workspace
                                    .open_abs_path(
                                        path,
                                        workspace::OpenOptions::default(),
                                        window,
                                        cx,
                                    )
                                    .detach_and_log_err(cx);
                            });
                        }
                    })),
            );
        }
        row
    }
}

impl EventEmitter<()> for PeopleView {}

impl Focusable for PeopleView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for PeopleView {
    type Event = ();

    fn to_item_events(_: &Self::Event, _: &mut dyn FnMut(workspace::item::ItemEvent)) {}

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "People".into()
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::UserGroup))
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        None
    }
}

impl Render for PeopleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = v_flex()
            .id("brainz-people")
            .key_context("BrainzPeople")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .gap_1()
            .max_w(px(720.))
            .child(
                h_flex()
                    .justify_between()
                    .child(Label::new("People").size(LabelSize::Large))
                    .child(
                        IconButton::new("brainz-people-refresh", IconName::ArrowCircle)
                            .icon_size(IconSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .child(
                Label::new("Who you've met in the last six months and who's coming up.")
                    .color(Color::Muted),
            );
        let people = match &self.state {
            State::Loading => {
                return page.child(Label::new("Reading your calendar…").color(Color::Muted));
            }
            State::Unavailable(message) => {
                return page.child(Label::new(message.clone()).color(Color::Muted));
            }
            State::Ready(people) => people.clone(),
        };
        if people.is_empty() {
            return page
                .child(Label::new("No meetings with other people yet.").color(Color::Muted));
        }
        let now = Local::now();
        let mut page = page;
        let mut heading = None;
        for (index, person) in people.iter().enumerate() {
            let group = if person.next.is_some() {
                "Coming up"
            } else if person.quiet(now) {
                "Been a while"
            } else {
                "Recently"
            };
            if heading != Some(group) {
                heading = Some(group);
                page = page.child(
                    div()
                        .pt_4()
                        .child(Label::new(group).size(LabelSize::Small).color(Color::Muted)),
                );
            }
            page = page.child(self.render_person(index, person, now, cx));
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn event(title: &str, start: DateTime<Local>, guests: &[&str]) -> CalendarEvent {
        CalendarEvent {
            id: title.into(),
            title: title.to_owned().into(),
            start,
            end: start + chrono::Duration::minutes(30),
            all_day: false,
            skip_auto_prep: false,
            calendar: "Work".into(),
            attendees: guests.len() as u32 + 1,
            has_other_attendees: Some(true),
            location: None,
            color: None,
            external_uid: None,
            url: None,
            notes: None,
            attendee_names: Vec::new(),
            organizer: None,
            attendee_emails: Vec::new(),
            guest_names: guests.iter().map(|guest| guest.to_string()).collect(),
            self_email: None,
        }
    }

    #[test]
    fn people_are_ranked_by_next_meeting_then_quiet_then_recent() {
        let now = Local.with_ymd_and_hms(2026, 12, 21, 12, 0, 0).unwrap();
        let days = |count: i64| now + chrono::Duration::days(count);
        let events = [
            event("Acme sync", days(-3), &["Ada Lovelace", "Board Room 4"]),
            event("Acme sync", days(2), &["Ada Lovelace"]),
            event("Coffee", days(-60), &["Grace Hopper"]),
            event("Coffee", days(-50), &["Grace Hopper"]),
            event("Coffee", days(-40), &["grace hopper"]),
            event("Intro", days(-5), &["Linus", "ops@example.com"]),
        ];
        let tasks = [
            OpenTask {
                text: "Grace: share the deck".into(),
                path: PathBuf::from("a.md"),
            },
            OpenTask {
                text: "me: email Ada Lovelace the contract".into(),
                path: PathBuf::from("b.md"),
            },
        ];
        let people = people_from(&events, &tasks, now);
        let names: Vec<_> = people.iter().map(|person| person.name.as_str()).collect();
        assert_eq!(names, ["Ada Lovelace", "Grace Hopper", "Linus"]);
        assert_eq!(people[0].met, 1);
        assert_eq!(
            people[0].next.as_ref().map(|next| next.start),
            Some(days(2))
        );
        assert!(people[1].quiet(now));
        assert_eq!(people[1].met, 3);
        assert_eq!(people[1].tasks.len(), 1);
        assert_eq!(people[0].tasks[0].path, PathBuf::from("b.md"));
        assert!(!people[2].quiet(now));
    }
}
