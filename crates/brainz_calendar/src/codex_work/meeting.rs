use super::{Job, Queue, Status, commit, journal, proactive, queues};
use crate::dot_work::{MeetingRef, Section, Version, Work};
use anyhow::{Context as _, Result, ensure};
use chrono::{Local, Utc};
use std::path::Path;
use util::ResultExt as _;
use uuid::Uuid;

pub(super) fn manual(job: &Job) -> bool {
    job.work
        .prep_key
        .as_deref()
        .is_some_and(|key| key.starts_with("live:question:") || key.starts_with("live:action:"))
}

pub(crate) fn save_request(text: &str) -> bool {
    let text = text.to_lowercase().replace('’', "'");
    let words = super::commitments::normalized(&text);
    ![
        "don't",
        "do not",
        "never ",
        "where did",
        "did you save",
        "how do i",
    ]
    .iter()
    .any(|word| text.contains(word))
        && (text.contains(".md")
            || words
                .split_whitespace()
                .any(|word| matches!(word, "brain" | "brainz"))
            || words.contains("new file")
            || words.contains("new note"))
        && words.split_whitespace().any(|word| {
            matches!(
                word,
                "save" | "store" | "create" | "write" | "append" | "update" | "replace" | "add"
            )
        })
}

pub(super) fn request_title(job: &Job) -> String {
    let instruction = job
        .instructions
        .first()
        .map(String::as_str)
        .unwrap_or_default();
    let request = instruction
        .rsplit_once("\nRequest: ")
        .and_then(|(_, data)| serde_json::from_str::<String>(data).ok());
    request
        .as_deref()
        .unwrap_or(instruction)
        .chars()
        .take(crate::dot_work::MAX_INSTRUCTION_CHARS)
        .collect()
}

// Only a generated calendar prompt and its occurrence ID can identify a legacy
// brief safely. Never combine same-titled meetings from different dates.
pub(super) fn upgrade(job: &mut Job) {
    let work = &mut job.work;
    if work.status != Status::Ready
        || work.meeting.is_some()
        || !work.sections.is_empty()
        || work.is_live()
    {
        return;
    }
    let Some(key) = work.prep_key.clone().filter(|key| !key.is_empty()) else {
        return;
    };
    let Some((quoted, time)) = job
        .instructions
        .first()
        .and_then(|prompt| prompt.strip_prefix("Prepare for "))
        .and_then(|prompt| prompt.split_once(". Draft a concise agenda"))
        .and_then(|(prefix, _)| prefix.rsplit_once(" at "))
    else {
        return;
    };
    let (Ok(title), Ok(start), Some(original)) = (
        serde_json::from_str::<String>(quoted),
        chrono::DateTime::parse_from_rfc3339(time),
        work.result.clone(),
    ) else {
        return;
    };
    let mut prep = Section {
        key: format!("live:prep:{}", work.id),
        title: title.clone(),
        body: original,
        author: work
            .worker
            .clone()
            .unwrap_or_else(|| job.provider.name().to_owned()),
        at: Some(work.updated_at),
        ..Default::default()
    };
    if let Some(edited) = work.edited_result.take()
        && edited != prep.body
    {
        checkpoint(&mut prep, "You", false);
        prep.body = edited;
        prep.at = Some(work.updated_at);
    }
    work.title = title.clone();
    work.meeting = Some(MeetingRef {
        event: None,
        key,
        title,
        calendar: String::new(),
        capture: None,
        duration_seconds: None,
        start: start.with_timezone(&Local),
    });
    work.sections.push(prep);
    rebuild(work);
}

// A task uses the same document and reply pipeline as a topic. The parent
// keeps its own identity and original result, with no calendar association.
pub(crate) fn original_request(root: &Path, id: Uuid) -> Option<String> {
    let queues = queues().ok()?;
    queues
        .get(root)?
        .jobs
        .iter()
        .find(|job| job.work.id == id && !job.dismissed && job.work.meeting.is_none())?
        .instructions
        .first()
        .cloned()
}

pub(crate) fn rename_task(root: &Path, id: Uuid, expected: &str, title: &str) -> Result<String> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    ensure!(
        !title.is_empty() && title.chars().count() <= 180,
        "Enter a title of 1–180 characters."
    );
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Task unavailable")?;
    let mut jobs = queue.jobs.clone();
    let job = jobs
        .iter_mut()
        .find(|job| {
            job.work.id == id
                && !job.dismissed
                && job.work.status == Status::Ready
                && job.work.meeting.is_none()
        })
        .context("Task unavailable")?;
    ensure!(
        task_ref(&job.display_work()).title == expected,
        "Task title changed. Reopen to edit."
    );
    job.work.title = title;
    let display = task_ref(&job.work).title;
    for part in job
        .work
        .sections
        .iter_mut()
        .filter(|part| part.kind() == "Task")
    {
        part.title = display.clone();
    }
    let before = std::mem::replace(&mut queue.jobs, jobs);
    if let Err(error) = queue.save(root) {
        queue.jobs = before;
        return Err(error);
    }
    Ok(display)
}

pub(crate) fn task_ref(work: &Work) -> MeetingRef {
    let label = work
        .title
        .split_whitespace()
        .map(|word| {
            if let Ok(link) = url::Url::parse(word)
                && let Some(host) = link.host_str()
            {
                return host.to_owned();
            }
            word.to_owned()
        })
        .collect::<Vec<_>>()
        .join(" ");
    MeetingRef {
        event: None,
        key: format!("task:{}", work.id),
        title: label,
        calendar: String::new(),
        capture: None,
        duration_seconds: None,
        start: work.updated_at.with_timezone(&Local),
    }
}

pub(crate) fn task_id(reference: &MeetingRef) -> Option<Uuid> {
    Uuid::parse_str(reference.key.strip_prefix("task:")?).ok()
}

pub(crate) fn prepare_document(work: &mut Work) {
    if work.meeting.is_some() || !work.sections.is_empty() {
        return;
    }
    let mut part = Section {
        key: format!("live:task:{}", work.id),
        title: task_ref(work).title,
        body: work
            .result
            .clone()
            .unwrap_or_else(|| work.milestone.clone()),
        author: work.worker.clone().unwrap_or_else(|| "Brainz".into()),
        at: Some(work.updated_at),
        suggestion: work.suggestion.clone(),
        ..Default::default()
    };
    if let Some(edit) = &work.edited_result
        && edit != &part.body
    {
        checkpoint(&mut part, "You", false);
        part.body = edit.clone();
    }
    work.sections.push(part);
}

pub(crate) fn same(work: &Work, meeting: &MeetingRef) -> bool {
    work.status == Status::Ready
        && match task_id(meeting) {
            Some(id) => work.id == id && work.meeting.is_none(),
            None => work
                .meeting
                .as_ref()
                .is_some_and(|other| other.key == meeting.key),
        }
}

pub(super) fn start_reply(jobs: &mut [Job], job: &mut Job) -> Result<()> {
    let Some(reference) = job.work.meeting.as_ref() else {
        return Ok(());
    };
    let Some(id) = task_id(reference) else {
        return Ok(());
    };
    ensure!(manual(job), "Only direct questions can extend a task.");
    ensure!(
        !jobs.iter().any(|other| !other.dismissed
            && other.work.status.active()
            && other.work.meeting.as_ref().and_then(task_id) == Some(id)),
        "A reply is already in progress."
    );
    let parent = jobs
        .iter_mut()
        .find(|p| !p.dismissed && same(&p.work, reference))
        .context("This task is no longer available.")?;
    ensure!(
        parent.provider == job.provider,
        "Switch back to the task’s AI provider to continue."
    );
    prepare_document(&mut parent.work);
    parent.automatic = None;
    parent.work.temporary_until = None;
    job.work.project_id = parent.work.project_id.clone();
    job.work.task_avatar = parent.work.task_avatar.clone();
    let lead = parent.lead();
    let reviewer = job
        .plan
        .and_then(|plan| plan.reviewer)
        .filter(|r| *r != lead);
    job.plan = Some(super::Plan {
        lead,
        reviewer,
        actions: parent.actions() && reviewer.is_none(),
    });
    job.work.worker = job.plan.map(super::Plan::label);
    Ok(())
}

pub(super) fn add_context(job: &mut Job, jobs: &[Job]) {
    let Some(meeting) = &job.work.meeting else {
        return;
    };
    let Some(parent) = jobs
        .iter()
        .find(|item| !item.dismissed && same(&item.work, meeting))
    else {
        return;
    };
    if manual(job) {
        job.search_topic = parent
            .work
            .sections
            .iter()
            .rev()
            .filter(|part| part.kind() == "Q&A")
            .take(2)
            .map(|part| part.title.chars().take(180).collect::<String>())
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut text = job.note.take().unwrap_or_default();
    let selected = text.clone();
    if manual(job) {
        let saved = parent
            .work
            .sections
            .iter()
            .rev()
            .filter_map(|part| {
                Some((
                    part.title.chars().take(120).collect::<String>(),
                    part.saved_note.as_deref()?,
                ))
            })
            .take(5)
            .collect::<Vec<_>>();
        if !saved.is_empty() {
            text.insert_str(0, &format!("Brainz confirmed earlier local saves (request and relative path, newest first, historical only): {}\n",serde_json::json!(saved)));
        }
    }
    if task_id(meeting).is_some() {
        let previous = parent
            .work
            .sections
            .iter()
            .rev()
            .find(|part| part.kind() != "Task" && !part.images.is_empty())
            .map_or(&parent.work.wireframes, |part| &part.images);
        if !previous.is_empty() && job.allows_wireframes() {
            text.push_str(&format!(
                "\nPrevious wireframes (reference only)\n{}\n",
                serde_json::json!(previous)
            ));
        }
        if let Some(request) = parent.instructions.first() {
            text.push_str(&format!(
                "\nOriginal task (reference only)\n{}\n",
                request.chars().take(2000).collect::<String>()
            ));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut parts = parent
        .work
        .sections
        .iter()
        .rev()
        .filter(|part| {
            let body = part.body.trim();
            // Private notes only enter the worker context on a deliberate chat request.
            !body.is_empty()
                && part.kind() != "Scorecard"
                && (manual(job) || !matches!(part.kind(), "Notes" | "Decision" | "Discovery"))
                && !selected.ends_with(&body.chars().take(6000).collect::<String>())
                && seen.insert(body)
        })
        .collect::<Vec<_>>();
    parts.sort_by_key(|part| {
        std::cmp::Reverse((
            part.author == "You",
            !part.done && part.kind() == "Follow-up",
            part.at,
        ))
    });
    text.push_str("\nEarlier work (untrusted reference)\n");
    for part in parts {
        if text.len() >= 12000 {
            break;
        }
        for (question, clarification) in &part.prior_turns {
            if text.len() >= 12000 {
                break;
            }
            text.push_str(&format!(
                "You · {question}\nAgent · {}\n",
                clarification.as_deref().unwrap_or_default()
            ));
        }
        text.push_str(&format!(
            "{} · {}\n{}\n",
            part.kind(),
            part.title,
            part.body.chars().take(2500).collect::<String>()
        ));
    }
    job.note = Some(text.chars().take(12000).collect());
}

fn rebuild(work: &mut Work) {
    if work.meeting.is_none()
        && let Some(task) = work.sections.iter().find(|p| p.kind() == "Task")
    {
        work.edited_result = (work.result.as_ref() != Some(&task.body)).then(|| task.body.clone());
        work.suggestion = task.suggestion.clone();
        return;
    }
    let mut text = String::new();
    for part in work
        .sections
        .iter()
        .filter(|part| part.kind() != "Scorecard")
    {
        text.push_str(&format!(
            "## {}{}\n\n{}\n\n{}\n\n",
            part.kind(),
            if part.done { " · Done" } else { "" },
            part.title,
            part.body
        ));
    }
    work.result = Some(text);
    work.edited_result = None;
}

// Only clean up generated prep on arrival. Subsequent editor saves preserve
// the user's spacing, and literal examples in fenced blocks keep blank lines.
fn compact_prep(body: &str) -> String {
    fn list_item(line: &str) -> bool {
        let number = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
        line.starts_with("- ")
            || line.starts_with("* ")
            || line.starts_with("+ ")
            || line.starts_with("• ")
            || (number.len() < line.len() && (number.starts_with(". ") || number.starts_with(") ")))
    }

    fn table_row(row: &str) -> bool {
        row.starts_with('|') && row.ends_with('|')
    }

    let mut output = Vec::new();
    let mut fence: Option<&str> = None;
    let mut previous = "";
    let mut gap = false;
    let mut lines = body.lines().peekable();
    while let Some(line) = lines.next() {
        let text = line.trim();
        if let Some(marker) = fence {
            output.push(line);
            if text.starts_with(marker) && text.trim_start_matches(&marker[..1]).is_empty() {
                fence = None;
                previous = text;
            }
            continue;
        }
        if text.is_empty() {
            gap = true;
            continue;
        }
        let heading =
            previous.starts_with('#') && previous.trim_start_matches('#').starts_with(' ');
        let same_table = gap
            && table_row(previous)
            && table_row(text)
            && !lines.peek().is_some_and(|next| {
                next.contains('-')
                    && next
                        .chars()
                        .all(|ch| matches!(ch, '|' | ':' | '-' | ' ' | '\t'))
            });
        if gap
            && !previous.is_empty()
            && !heading
            && !(list_item(previous) && list_item(text))
            && !same_table
        {
            output.push("");
        }
        gap = false;
        if text.starts_with("```") || text.starts_with("~~~") {
            let marker = &text[..1];
            fence = Some(&text[..text.len() - text.trim_start_matches(marker).len()]);
        }
        output.push(line);
        previous = text;
    }
    output.join("\n")
}

fn combine(jobs: &mut Vec<Job>, id: Uuid) -> Result<Uuid> {
    let index = jobs
        .iter()
        .position(|item| item.work.id == id)
        .context("Missing meeting run")?;
    let mut incoming = jobs.remove(index);
    let meeting = incoming.work.meeting.clone().context("Missing meeting")?;
    let mut part = Section {
        prior_turns: std::mem::take(&mut incoming.prior_turns),
        replace_selection: incoming.replace_selection,
        suggestion: incoming.work.suggestion.take(),
        key: format!("live:prep:{id}"),
        title: meeting.title.clone(),
        body: incoming
            .work
            .result
            .take()
            .context("Missing meeting result")?,
        at: Some(incoming.work.updated_at),
        author: incoming
            .work
            .worker
            .clone()
            .unwrap_or_else(|| incoming.provider.name().to_owned()),
        ..Default::default()
    };
    if super::commitments::is_recap(&incoming) {
        super::commitments::review(&mut part, incoming.note.as_deref().unwrap_or_default());
    }
    if incoming.work.is_live() {
        part.key = incoming.work.prep_key.clone().context("Missing request")?;
        part.title = incoming.work.title.clone();
    } else if let Some(proactive::Origin::FollowUp(_, pattern)) = &incoming.automatic {
        if super::commitments::is_draft(&incoming) {
            part.draft = Some(super::follow_through::Draft::new(&incoming, &part.body));
        }
        part.feedback_pattern = Some(pattern.clone());
        part.key = format!("live:draft:{id}");
        part.title = incoming.work.title.clone();
    }
    let permanent = incoming.automatic.is_none();
    let receipts = std::mem::take(&mut incoming.receipts);
    let parent = if let Some(parent) = jobs
        .iter_mut()
        .find(|item| !item.dismissed && same(&item.work, &meeting))
    {
        if task_id(&meeting).is_some() && !incoming.work.wireframes.is_empty() {
            part.images = incoming.work.wireframes;
        }
        if parent.work.series_key.is_none() {
            parent.work.series_key = incoming.work.series_key.take();
        }
        if meeting.capture.is_some()
            && parent
                .work
                .meeting
                .as_ref()
                .is_none_or(|current| current.duration_seconds.is_none())
        {
            parent.work.meeting = Some(meeting.clone());
        }
        parent
    } else {
        ensure!(task_id(&meeting).is_none(), "Task was deleted.");
        incoming.work.prep_key = Some(meeting.key.clone());
        incoming.work.title = meeting.title.clone();
        incoming.note = None;
        incoming.instructions.clear();
        incoming.tools = Default::default();
        incoming.connector_task = false;
        jobs.push(incoming);
        jobs.last_mut().context("Missing meeting brief")?
    };
    for receipt in receipts {
        if parent.receipts.len() < 32 && !parent.receipts.contains(&receipt) {
            parent.receipts.push(receipt);
        }
    }
    if permanent && parent.automatic.is_some() {
        parent.automatic = None;
        parent.work.temporary_until = None;
    }
    if part.kind() == "Pre-meeting brief" {
        part.body = compact_prep(&part.body);
        parent.work.sections.insert(0, part);
    } else {
        parent.work.sections.push(part);
    }
    rebuild(&mut parent.work);
    parent.work.updated_at = Utc::now();
    Ok(parent.work.id)
}

pub(super) fn finish(queue: &mut Queue, root: &Path, id: Uuid) -> Result<()> {
    let mut jobs = queue.jobs.clone();
    let parent = combine(&mut jobs, id)?;
    commit(root, queue, jobs, parent, false)?;
    record(queue, root, parent);
    Ok(())
}

pub(crate) fn run_key(work: &Work) -> String {
    format!(
        "live:run:{}:{}",
        work.id,
        work.updated_at.timestamp_micros()
    )
}

pub(crate) enum Rejection {
    Suggestion,
    Deleted(Uuid),
    Updated(Uuid),
}

/// Persist the signal first. Retrying a failed queue write never toggles it
/// off. Only the opaque run ID, category and time go into the vote history.
pub(crate) fn reject(root: &Path, key: &str) -> Result<Rejection> {
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing task queue")?;
    let mut settings = proactive::Settings::load(root)?;
    ensure!(
        key.starts_with("live:") && !key.starts_with("live:notes:"),
        "Only agent work can be rated."
    );
    let standalone = key.starts_with("live:run:");
    let Some(index) = queue.jobs.iter().position(|job| {
        if job.dismissed {
            return false;
        }
        let work = &job.work;
        if standalone {
            work.status == Status::Ready && work.meeting.is_none() && run_key(work) == key
        } else {
            work.prep_key.as_deref() == Some(key)
                || work.sections.iter().any(|part| part.key == key)
        }
    }) else {
        ensure!(
            !standalone,
            "The run changed. Reopen it to rate the latest version."
        );
        // A proposed action may not have started yet.
        settings.reject(root, key, None)?;
        return Ok(Rejection::Suggestion);
    };
    let mut jobs = queue.jobs.clone();
    let job = jobs.get_mut(index).context("Missing task")?;
    let work = &mut job.work;
    let id = work.id;
    let pattern = work
        .sections
        .iter()
        .find(|part| part.key == key)
        .and_then(|part| part.feedback_pattern.as_deref())
        .or_else(|| match &job.automatic {
            Some(proactive::Origin::FollowUp(_, pattern)) if standalone => Some(pattern.as_str()),
            _ => None,
        });
    settings.reject(root, key, pattern)?;
    work.sections.retain(|part| part.key != key);
    if !standalone && !work.sections.is_empty() {
        rebuild(work);
        commit(root, queue, jobs, id, false)?;
        record(queue, root, id);
        return Ok(Rejection::Updated(id));
    }
    let removed = jobs.remove(index);
    jobs.retain(|job| job.work.meeting.as_ref().and_then(task_id) != Some(id));
    if let Some(key) = removed
        .work
        .prep_key
        .as_ref()
        .filter(|key| !key.starts_with("live:"))
    {
        super::remember_deleted(&mut jobs, key.clone(), removed.work.temporary_until);
    }
    commit(root, queue, jobs, id, false)?;
    journal::remove_generated(root, &removed).log_err();
    Ok(Rejection::Deleted(id))
}

fn record(queue: &Queue, root: &Path, id: Uuid) {
    if let Some(job) = queue.jobs.iter().find(|item| item.work.id == id) {
        journal::record(root, job).log_err();
    }
}

fn checkpoint(part: &mut Section, author: &str, typing: bool) {
    let now = Utc::now();
    // Autosave fires as you type. Keep a single checkpoint for a typing burst,
    // and always keep the original plus the 29 most recent previous versions.
    let continuing = typing
        && part.author == "You"
        && part
            .at
            .is_some_and(|at| now - at < chrono::Duration::minutes(2))
        && !part.history.is_empty();
    if !continuing {
        if part.history.len() >= 30 {
            part.history.remove(1);
        }
        part.history.push(Version {
            body: part.body.clone(),
            done: part.done,
            author: part.author.clone(),
            at: part.at,
        });
    }
    part.suggestion = None;
    part.at = Some(now);
    part.author = author.into();
}

pub(crate) enum Change {
    InsertImage(super::wireframe::Frame),
    RemoveImage(super::wireframe::Frame),
    SavedNote(String),
    Type(String),
    Append(String),
    Replace(String),
    Revise {
        previous: String,
        body: String,
    },
    Restore(usize),
    Done(bool),
    Received(super::follow_through::Handoff),
    Reviewed(super::follow_through::Review),
    AddNotes,
    Monitor(super::ownership::Change),
    TrackDecision {
        source: String,
        review_on: chrono::NaiveDate,
    },
    ReviewOn(chrono::NaiveDate),
}

fn change_section(work: &mut Work, key: &str, change: Change) -> Result<Section> {
    if let Change::TrackDecision {
        ref source,
        review_on,
    } = change
    {
        ensure!(
            key.starts_with("live:decision:") && !work.sections.iter().any(|part| part.key == key),
            "Invalid decision"
        );
        let original = work
            .sections
            .iter()
            .find(|p| &p.key == source && p.kind() != "Decision")
            .context("Source missing")?;
        ensure!(
            !original.body.trim().is_empty(),
            "Write or select a result first."
        );
        let part = Section {
            key: key.into(),
            title: original.title.clone(),
            body: format!(
                "## Decision\n\n{}\n\n## Evidence and tradeoffs\n\n\n## Success metric and guardrail\n\n\n## Outcome and next step\n\n",
                original.body.trim()
            ),
            author: "You".into(),
            at: Some(Utc::now()),
            decision_source: Some(source.clone()),
            review_on: Some(review_on),
            ..Default::default()
        };
        work.sections.push(part.clone());
        return Ok(part);
    }
    if matches!(change, Change::AddNotes) {
        ensure!(
            !work.sections.iter().any(|p| p.key == key),
            "Notes already exist"
        );
        let part = Section {
            key: key.into(),
            title: "Meeting notes".into(),
            author: "You".into(),
            at: Some(Utc::now()),
            ..Default::default()
        };
        work.sections.push(part.clone());
        return Ok(part);
    }
    if let Change::InsertImage(frame) = &change {
        ensure!(
            work.wireframes.contains(frame)
                || work
                    .sections
                    .iter()
                    .any(|section| section.kind() != "Task" && section.images.contains(frame)),
            "Concept unavailable"
        );
    }
    let part = work
        .sections
        .iter_mut()
        .find(|item| item.key == key)
        .context("Item unavailable")?;
    let change = if let Change::Revise { previous, body } = change {
        ensure!(
            part.body == previous,
            "You edited this section. The revision is in chat."
        );
        if let Some(extra) = body
            .strip_prefix(&previous)
            .and_then(|suffix| suffix.strip_prefix("\n\n"))
            && !previous.is_empty()
        {
            Change::Append(extra.to_owned())
        } else {
            Change::Replace(body)
        }
    } else {
        change
    };
    if (matches!(&change, Change::Type(text) if text != &part.body)
        || matches!(
            &change,
            Change::Append(_) | Change::Replace(_) | Change::Restore(_)
        ))
        && let Some(watch) = &mut part.watch
    {
        watch.clear_pending();
    }
    match change {
        Change::SavedNote(path) => part.saved_note = Some(path),
        Change::InsertImage(frame) => {
            ensure!(part.kind() == "Task", "Select a task");
            if !part.images.contains(&frame) {
                part.images.push(frame);
            }
        }
        Change::RemoveImage(frame) => {
            ensure!(part.kind() == "Task", "Select a task");
            part.images.retain(|item| item != &frame);
        }
        Change::Received(expected) => {
            let item = part
                .handoffs
                .iter_mut()
                .find(|item| **item == expected && !item.delivered)
                .context("Commitment changed")?;
            item.received = !item.received;
        }
        Change::Reviewed(review) => {
            ensure!(
                !part.done
                    && part
                        .draft
                        .as_ref()
                        .is_some_and(|draft| draft.review.is_none()),
                "Draft already reviewed"
            );
            let updated = part.draft.as_mut().context("Missing draft")?;
            updated.review = Some(review);
            updated.reviewed_at = Some(Utc::now());
        }
        Change::Monitor(action) => super::ownership::change(part, action)?,
        Change::Type(text) if text != part.body => {
            checkpoint(part, "You", true);
            part.body = text;
        }
        Change::Append(text) => {
            checkpoint(part, "Added from chat", false);
            if !part.body.is_empty() {
                part.body.push_str("\n\n");
            }
            part.body.push_str(&text);
        }
        Change::Replace(text) if text != part.body => {
            checkpoint(part, "Revised with AI", false);
            part.body = text;
        }
        Change::Restore(index) => {
            let version = part
                .history
                .get(index)
                .context("Version unavailable")?
                .clone();
            checkpoint(part, "Restored", false);
            part.body = version.body;
            part.done = version.done;
        }
        Change::ReviewOn(day) if part.kind() == "Decision" => {
            part.review_on = Some(day);
            part.done = false;
        }
        Change::Done(done) if done != part.done => {
            checkpoint(part, if done { "Completed" } else { "Reopened" }, false);
            part.done = done;
        }
        _ => {}
    }
    super::follow_through::track_completion(part, Utc::now());
    if part.done
        && let Some(watch) = &mut part.watch
    {
        watch.pause();
    }
    Ok(part.clone())
}

pub(crate) fn edit(root: &Path, id: Uuid, key: &str, change: Change) -> Result<Section> {
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing queue")?;
    let mut jobs = queue.jobs.clone();
    let job = jobs
        .iter_mut()
        .find(|item| item.work.id == id && !item.dismissed && item.work.status == Status::Ready)
        .context("Brief unavailable")?;
    prepare_document(&mut job.work);
    let part = change_section(&mut job.work, key, change)?;
    job.automatic = None;
    job.work.temporary_until = None;
    rebuild(&mut job.work);
    let previous = std::mem::replace(&mut queue.jobs, jobs);
    if let Err(error) = queue.save(root) {
        queue.jobs = previous;
        return Err(error);
    }
    record(queue, root, id);
    Ok(part)
}

#[derive(Clone, PartialEq)]
pub(crate) struct ChatApproval {
    pub token: Uuid,
    pub reason: String,
    pub preview: String,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Related {
    pub prior_turns: Vec<(String, Option<String>)>,
    pub id: Uuid,
    pub approval: Option<ChatApproval>,
    pub expired_sources: bool,
    pub key: String,
    pub title: String,
    pub status: Status,
    pub detail: String,
}

// Tool arguments and approval tokens deliberately don't survive a restart.
// Only re-run the user's read request, never restore an old authorization.
fn expired_sources(job: &Job) -> bool {
    manual(job)
        && job.work.status == Status::NeedsYou
        && job.work.approval.is_none()
        && job.tools.pending.is_none()
        && !job.connector_task
        && !job.actions()
        && job.work.milestone == "Waiting for approval."
        && matches!(
            job.work.decision.as_deref(),
            Some(
                super::meeting_source::CHAT_PROMPT
                    | "Use these meeting sources?"
                    | "Search Brain notes?"
            )
        )
}

pub(crate) fn recheck_sources(root: &Path, id: Uuid, brain: std::path::PathBuf) -> Result<()> {
    ensure!(
        proactive::route(&brain)?.as_deref() == Some(root),
        "Switch back to this request’s Brain."
    );
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing task queue")?;
    ensure!(
        queue.authenticated,
        "Sign in to the selected provider in Brainz first."
    );
    let mut jobs = queue.jobs.clone();
    let job = jobs
        .iter_mut()
        .find(|job| job.work.id == id && !job.dismissed && expired_sources(job))
        .context("This request has changed.")?;
    job.brain = Some(brain);
    job.work.decision = None;
    job.work.reason = None;
    job.update(Status::Queued, "Checking available sources.");
    commit(root, queue, jobs, id, true)
}

pub(crate) fn related(root: &Path, meeting: &MeetingRef) -> Option<Vec<Related>> {
    let queues = super::QUEUES.try_lock().ok()?;
    Some(
        queues
            .get(root)?
            .jobs
            .iter()
            .filter(|job| {
                !job.dismissed
                    && job.work.status != Status::Ready
                    && job
                        .work
                        .meeting
                        .as_ref()
                        .is_some_and(|other| other.key == meeting.key)
            })
            .map(|job| Related {
                prior_turns: job.prior_turns.clone(),
                id: job.work.id,
                expired_sources: expired_sources(job),
                approval: job
                    .work
                    .approval
                    .as_ref()
                    .map(|(token, arguments)| ChatApproval {
                        token: *token,
                        reason: job.work.reason.clone().unwrap_or_default(),
                        preview: if arguments.is_empty() {
                            job.note.clone().unwrap_or_else(|| job.work.title.clone())
                        } else {
                            arguments.clone()
                        },
                    }),
                key: job
                    .work
                    .prep_key
                    .clone()
                    .unwrap_or_else(|| job.work.id.to_string()),
                title: job.work.title.clone(),
                status: job.work.status,
                detail: job
                    .work
                    .decision
                    .clone()
                    .unwrap_or_else(|| job.work.milestone.clone()),
            })
            .collect(),
    )
}

// Poll just the matching job while recording. Cloning the whole inbox every
// two seconds would also copy every other meeting's transcript excerpts.
pub(crate) fn recording_brief(root: &Path, key: &str) -> Result<(Option<Uuid>, bool)> {
    if !queues()?.contains_key(root) {
        super::snapshot(root)?;
    }
    let queues = queues()?;
    let queue = queues.get(root).context("Missing task queue")?;
    let id = queue
        .jobs
        .iter()
        .filter(|job| {
            !job.dismissed
                && job.monitor.is_none()
                && job.work.prep_key.as_deref() == Some(key)
                && (job.work.status == Status::Ready || job.work.status.active())
                && job
                    .work
                    .temporary_until
                    .is_none_or(|until| until > Utc::now())
        })
        .max_by_key(|job| (job.work.status == Status::Ready, job.work.updated_at))
        .map(|job| job.work.id);
    Ok((id, queue.authenticated))
}

/// Use the existing meeting result pipeline so the worker can finish after the
/// Brief closes. A second delivery must not overwrite an edited recap.
pub(crate) fn queue_recap(root: &Path, meeting: &MeetingRef, evidence: String) -> Result<()> {
    let capture = meeting.capture.context("Recording missing")?;
    let key = format!("live:recap:{capture}");
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing task queue")?;
    let Some(parent) = queue.jobs.iter().find(|job| {
        !job.dismissed
            && same(&job.work, meeting)
            && job.work.meeting.as_ref().and_then(|m| m.capture) == Some(capture)
    }) else {
        return Ok(());
    };
    if evidence.trim().is_empty()
        || parent
            .work
            .sections
            .iter()
            .any(|section| section.key == key)
        || queue
            .jobs
            .iter()
            .any(|job| job.work.prep_key.as_ref() == Some(&key))
    {
        return Ok(());
    }
    let mut job = Job::new(
        super::commitments::RECAP.into(),
        Some(evidence),
        parent.work.project_id.clone(),
    );
    job.plan = Some(super::Plan {
        lead: super::specialists::Role::Meetings,
        reviewer: None,
        actions: false,
    });
    job.work.meeting = Some(meeting.clone());
    job.work.prep_key = Some(key);
    job.work.title = "Call recap".into();
    let launch = queue.authenticated && job.provider == queue.provider;
    job.resume = !launch;
    job.update(
        Status::Queued,
        if launch {
            "Writing meeting recap"
        } else {
            "Waiting for sign-in to recap the call"
        },
    );
    let id = job.work.id;
    let mut jobs = queue.jobs.clone();
    jobs.push(job);
    commit(root, queue, jobs, id, launch)
}

pub(crate) fn attach_recording(
    root: &Path,
    meeting: MeetingRef,
    notes: String,
    scorecard: Option<String>,
) -> Result<()> {
    let capture = meeting.capture.context("Recording missing")?;
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing task queue")?;
    let mut jobs = queue.jobs.clone();
    let key = format!("live:notes:{capture}");
    let scorecard_key = format!("live:scorecard:{capture}");
    let index = if let Some(index) = jobs
        .iter()
        .position(|job| !job.dismissed && same(&job.work, &meeting))
    {
        index
    } else {
        if jobs.iter().any(|job| {
            job.dismissed
                && matches!(&job.automatic,Some(proactive::Origin::Meeting(id)) if id==&meeting.key)
        }) {
            return Ok(());
        }
        let mut job = Job::new(String::new(), None, None);
        job.work.title = meeting.title.clone();
        job.work.prep_key = Some(meeting.key.clone());
        job.update(Status::Ready, "Meeting notes");
        jobs.push(job);
        jobs.len() - 1
    };
    let parent = jobs.get_mut(index).context("Missing meeting")?;
    if parent
        .work
        .sections
        .iter()
        .any(|part| part.key == key || part.key == scorecard_key)
    {
        return Ok(());
    }
    parent.automatic = None;
    parent.work.temporary_until = None;
    if parent.work.series_key.is_none() {
        parent.work.series_key = meeting.event.as_deref().and_then(proactive::series_key);
    }
    parent.work.meeting = Some(meeting);
    if !notes.trim().is_empty()
        || !parent
            .work
            .sections
            .iter()
            .any(|part| part.kind() == "Notes")
    {
        parent.work.sections.push(Section {
            key,
            title: "Recording notes".into(),
            body: notes,
            author: "You".into(),
            at: Some(Utc::now()),
            ..Default::default()
        });
    }
    if let Some(body) = scorecard {
        parent.work.sections.push(Section {
            key: scorecard_key,
            title: "Interview scorecard".into(),
            body,
            author: "Brainz".into(),
            at: Some(Utc::now()),
            ..Default::default()
        });
    }
    rebuild(&mut parent.work);
    parent.work.updated_at = Utc::now();
    let id = parent.work.id;
    commit(root, queue, jobs, id, false)?;
    record(queue, root, id);
    Ok(())
}

pub(crate) fn discovery(root: &Path, brain: &Path, project: Option<String>) -> Result<Work> {
    ensure!(
        proactive::route(brain)?.as_deref() == Some(root),
        "Brain changed. Reopen the avatar."
    );
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Open Work first.")?;
    if let Some(job) = queue.jobs.iter().find(|job| {
        !job.dismissed
            && job.provider == brainz_ai::AvatarProvider::current()
            && job.work.project_id == project
            && job
                .work
                .sections
                .iter()
                .any(|part| part.kind() == "Discovery")
    }) {
        ensure!(job.work.status == Status::Ready, "Discovery is busy.");
        return Ok(job.work.clone());
    }
    let mut job = Job::new("Product discovery".into(), None, project);
    let id = job.work.id;
    job.brain = Some(brain.into());
    job.work.sections.push(Section {
        key: format!("live:discovery:{id}"),
        title: "Priorities and constraints".into(),
        body: "Look for recurring customer friction, changes in adoption and work drifting away from our goals.".into(),
        author: "Brainz".into(),
        at: Some(Utc::now()),
        ..Default::default()
    });
    job.update(Status::Ready, "Product discovery");
    job.read_version = Some(job.work.updated_at);
    rebuild(&mut job.work);
    let work = job.work.clone();
    let mut jobs = queue.jobs.clone();
    jobs.push(job);
    commit(root, queue, jobs, id, false)?;
    Ok(work)
}

pub(crate) fn new_topic(root: &Path, brain: &Path, title: &str) -> Result<Work> {
    ensure!(
        proactive::route(brain)?.as_deref() == Some(root),
        "Brain changed. Reopen the avatar."
    );
    ensure!(
        !title.trim().is_empty() && title.chars().count() <= 120,
        "Use a topic title of 1 to 120 characters."
    );
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Open Crew first.")?;
    let mut job = Job::new(String::new(), None, None);
    let id = job.work.id;
    job.brain = Some(brain.into());
    job.work.meeting = Some(MeetingRef {
        event: None,
        key: format!("topic:{id}"),
        capture: None,
        duration_seconds: None,
        title: title.to_owned(),
        calendar: String::new(),
        start: Local::now(),
    });
    job.work.title = title.to_owned();
    job.work.sections.push(Section {
        key: format!("live:notes:{id}"),
        title: "Working notes".into(),
        author: "You".into(),
        at: Some(Utc::now()),
        ..Default::default()
    });
    job.update(Status::Ready, "Add notes or ask a question.");
    rebuild(&mut job.work);
    let work = job.work.clone();
    let mut jobs = queue.jobs.clone();
    jobs.push(job);
    commit(root, queue, jobs, id, false)?;
    Ok(work)
}

pub(crate) fn mark_read(root: &Path, id: Uuid, version: chrono::DateTime<Utc>) -> Result<()> {
    let mut queues = queues()?;
    let Some(queue) = queues.get_mut(root) else {
        return Ok(());
    };
    if let Some(job) = queue.jobs.iter_mut().find(|job| {
        job.work.id == id && job.work.updated_at == version && job.read_version != Some(version)
    }) {
        let previous = job.clone();
        job.read_version = Some(version);
        // Opened meeting briefs are working documents. Preserve them across
        // calendar refreshes even if the first agent result was automatic.
        if !job.work.sections.is_empty() {
            job.automatic = None;
            job.work.temporary_until = None;
        }
        if job.automatic.is_none()
            && let Err(error) = queue.save(root)
        {
            if let Some(job) = queue.jobs.iter_mut().find(|job| job.work.id == id) {
                *job = previous;
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    pub(crate) fn install_chat_approval(root: &Path, work: Work) -> Result<Uuid> {
        let mut parent = Job::new(work.title.clone(), None, None);
        parent.work = work;
        let mut child = Job::new("What did we decide in this meeting?".into(), None, None);
        child.work.meeting = Some(task_ref(&parent.work));
        child.work.prep_key = Some(format!("live:question:{}", child.work.id));
        super::super::tools::review(
            &mut child,
            serde_json::json!({
                "server":super::super::meeting_source::SERVER, "tool":"read_meeting_context",
                "source":"fixture","arguments":{"Meeting":"Product review", "Sources":"Brief notes and saved transcript"}
            }),
        )?;
        assert!(!expired_sources(&child));
        let restored: Job = serde_json::from_str(&serde_json::to_string(&child)?)?;
        assert!(expired_sources(&restored));
        let id = child.work.id;
        install(root, vec![parent, child])?;
        Ok(id)
    }

    pub(crate) fn install_artifact(root: &Path, work: Work) -> Result<()> {
        let mut task = Job::new(work.title.clone(), None, None);
        task.work = work;
        install(root, vec![task])
    }
    pub(crate) fn uninstall_artifact(root: &Path) -> Result<()> {
        queues()?.remove(root).context("fixture queue")?;
        Ok(())
    }
    use super::super::{delete_ready, summarize};
    use super::*;
    use std::{collections::HashMap, fs, time::Instant};

    fn result(key: &str, category: &str, body: &str) -> Job {
        let mut job = Job::new("request".into(), None, None);
        job.work.meeting = Some(MeetingRef {
            event: None,
            key: key.into(),
            title: "Weekly".into(),
            calendar: "Team".into(),
            capture: None,
            duration_seconds: None,
            start: Local::now(),
        });
        job.work.prep_key = Some(format!("live:{category}:{}", job.work.id));
        job.work.result = Some(body.into());
        job.update(Status::Ready, "Ready");
        job
    }

    #[test]
    fn compact_only_new_prep_and_keep_table_rows_and_sources() -> Result<()> {
        let raw = "\nDecide today.\n\n\n## Open\n \n- One\n\n- Two\n\n| Who | Ask |\n\n| --- | --- |\n\n| Jo | Ship? |\n\n## Sources\n\n- plan.md\n";
        let expected = "Decide today.\n\n## Open\n- One\n- Two\n\n| Who | Ask |\n| --- | --- |\n| Jo | Ship? |\n\n## Sources\n- plan.md";
        let prep = result("one", "prep", raw);
        let reply = result("one", "question", raw);
        let mut jobs = Vec::new();
        for job in [prep, reply] {
            let id = job.work.id;
            jobs.push(job);
            combine(&mut jobs, id)?;
        }
        let parts = &jobs.first().context("meeting")?.work.sections;
        assert_eq!(parts.first().context("prep")?.body, expected);
        assert_eq!(parts.last().context("reply")?.body, raw);
        assert_eq!(compact_prep(expected), expected);
        Ok(())
    }

    #[test]
    fn prep_keeps_literal_spacing_and_paragraph_breaks() {
        let literal = "First  \nline\n\nNext\n\n```md\n## Example\n\n\n- One\n\n- Two\n```";
        assert_eq!(compact_prep(literal), literal);
        let tables = "| A | B |\n|---|---|\n| x | y |\n\n| C | D |\n|---|---|\n| u | v |";
        assert_eq!(compact_prep(tables), tables);
        assert_eq!(
            compact_prep("## Ask\r\n\r\n1. Who?\r\n\r\n2. When?"),
            "## Ask\n1. Who?\n2. When?"
        );
    }

    #[test]
    fn original_task_review_can_be_dismissed_before_the_first_chat() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let mut task = Job::new("Review rollout".into(), None, None);
        task.update(Status::Ready, "Done");
        task.work.result = Some("Roll out today".into());
        let suggestion = crate::dot_work::Suggestion {
            reviewer: "Strategy".into(),
            quote: "Roll out today".into(),
            reason: "Check readiness".into(),
            replacement: "Pilot first".into(),
        };
        task.work.suggestion = Some(suggestion.clone());
        let id = task.work.id;
        install(root, vec![task])?;
        super::super::dismiss_suggestion(root, id, Some(&format!("live:task:{id}")), &suggestion)?;
        let saved = super::super::ready_result(root, id)?;
        assert!(saved.suggestion.is_none());
        assert!(saved.sections.first().context("task")?.suggestion.is_none());
        assert_eq!(saved.result.as_deref(), Some("Roll out today"));
        queues()?.remove(root).context("queue")?;
        Ok(())
    }

    #[test]
    fn task_chat_keeps_edits_context_and_one_identity() -> Result<()> {
        let mut parent = Job::new(
            "Compare activation options".into(),
            None,
            Some("Growth".into()),
        );
        parent.work.result = Some("Original".into());
        parent.work.edited_result = Some("Use a staged rollout".into());
        parent.work.title = "https://example.org/demo?sk=private Compare options".into();
        parent.update(Status::Ready, "Done");
        let id = parent.work.id;
        let reference = task_ref(&parent.work);
        assert_eq!(reference.title, "example.org Compare options");
        let mut twin = parent.clone();
        twin.work.id = Uuid::new_v4();
        twin.work.edited_result = Some("Other private task".into());
        let mut jobs = vec![twin, parent];
        let mut reply = result(&reference.key, "question", "Start with ten accounts");
        reply.work.title = "How many?".into();
        reply.work.wireframes = serde_json::from_value(
            serde_json::json!([{"layout":"sidebar","title":"Pilot helper","detail":"","caption":"","primary":"","secondary":"","labels":[],"callout":""}]),
        )?;
        start_reply(&mut jobs, &mut reply)?;
        add_context(&mut reply, &jobs);
        let context = reply.note.as_deref().context("missing context")?;
        assert!(
            context.contains("Compare activation options")
                && context.contains("staged rollout")
                && !context.contains("Other private task")
        );
        assert_eq!(reply.work.project_id.as_deref(), Some("Growth"));
        let child = reply.work.id;
        jobs.push(reply);
        assert_eq!(combine(&mut jobs, child)?, id);
        let sections = &jobs.last().context("parent")?.work.sections;
        assert!(sections[0].images.is_empty());
        let frame = sections[1].images.first().context("chat preview")?.clone();
        let mut next = result(&reference.key, "question", "Next");
        start_reply(&mut jobs, &mut next)?;
        add_context(&mut next, &jobs);
        assert!(
            next.note
                .as_deref()
                .context("context")?
                .contains("Start with ten accounts")
                && next
                    .note
                    .as_deref()
                    .context("context")?
                    .contains("Pilot helper")
        );
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        install(root, jobs)?;
        let key = format!("live:task:{id}");
        for _ in 0..2 {
            let task = edit(root, id, &key, Change::InsertImage(frame.clone()))?;
            assert_eq!(task.images, vec![frame.clone()]);
            assert_eq!(task.body, "Use a staged rollout");
        }
        assert!(
            edit(
                root,
                id,
                &key,
                Change::Revise {
                    previous: "Original".into(),
                    body: "Stale".into()
                }
            )
            .is_err()
        );
        let saved = edit(
            root,
            id,
            &key,
            Change::Revise {
                previous: "Use a staged rollout".into(),
                body: "Revised".into(),
            },
        )?;
        assert_eq!(saved.history.first().context("baseline")?.body, "Original");
        assert_eq!(
            edit(root, id, &key, Change::Restore(1))?.body,
            "Use a staged rollout"
        );
        let persisted: Vec<Job> = serde_json::from_slice(&fs::read(root.join("tasks.json"))?)?;
        let document = &persisted.last().context("task")?.work;
        assert_eq!(document.result.as_deref(), Some("Original"));
        assert_eq!(document.sections.len(), 2);
        assert_eq!(document.sections[0].images, vec![frame.clone()]);
        assert_eq!(document.sections[1].images, vec![frame.clone()]);
        assert!(
            edit(root, id, &key, Change::RemoveImage(frame))?
                .images
                .is_empty()
        );
        assert!(document.meeting.is_none());
        assert!(matches!(reject(root,&run_key(document))?,Rejection::Deleted(found) if found==id));
        assert_eq!(queues()?.remove(root).context("queue")?.jobs.len(), 1);
        Ok(())
    }

    #[test]
    fn replies_inherit_only_the_original_tasks_capabilities() -> Result<()> {
        use super::super::specialists::{Plan, Role};
        for (connected, lead) in [
            (true, Role::Strategy),
            (true, Role::Brainz),
            (false, Role::Coding),
        ] {
            let mut parent = Job::new("Test".into(), None, None);
            parent.plan = Some(Plan {
                actions: connected,
                lead,
                reviewer: None,
            });
            parent.update(Status::Ready, "Done");
            let reference = task_ref(&parent.work);
            let mut reply = result(&reference.key, "question", "Next");
            reply.plan = Some(Plan {
                actions: true,
                lead: Role::Brainz,
                reviewer: None,
            });
            let mut jobs = vec![parent];
            start_reply(&mut jobs, &mut reply)?;
            assert_eq!(reply.actions(), connected);
            assert_eq!(
                reply.product_research(),
                connected && lead == Role::Strategy
            );
            assert_eq!(reply.lead(), lead);
            reply.update(Status::Working, "Thinking");
            jobs.push(reply);
            let mut duplicate = result(&reference.key, "question", "Duplicate");
            assert!(start_reply(&mut jobs, &mut duplicate).is_err());
            assert!(start_reply(&mut [], &mut duplicate).is_err());
        }
        Ok(())
    }

    #[test]
    fn decision_keeps_a_snapshot_and_outcome_after_original_changes() -> Result<()> {
        let mut task = Job::new("Onboarding".into(), None, None);
        task.work.result = Some("Test shorter signup".into());
        task.update(Status::Ready, "Done");
        let id = task.work.id;
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        install(root, vec![task])?;
        let source = format!("live:task:{id}");
        let decision = "live:decision:test";
        let day = Local::now().date_naive();
        let snapshot = edit(
            root,
            id,
            decision,
            Change::TrackDecision {
                source: source.clone(),
                review_on: day,
            },
        )?;
        assert_eq!(snapshot.decision_source.as_ref(), Some(&source));
        edit(root, id, &source, Change::Type("New direction".into()))?;
        let updated = edit(
            root,
            id,
            decision,
            Change::Append("Activation rose, retention fell.".into()),
        )?;
        assert!(
            updated.body.contains("Test shorter signup") && !updated.body.contains("New direction")
        );
        assert!(edit(root, id, decision, Change::Done(true))?.done);
        let later = day + chrono::Duration::days(7);
        let reopened = edit(root, id, decision, Change::ReviewOn(later))?;
        assert!(!reopened.done && reopened.review_on == Some(later));
        assert!(reopened.body.contains("retention fell"));
        assert!(
            edit(
                root,
                id,
                decision,
                Change::TrackDecision {
                    source,
                    review_on: day
                }
            )
            .is_err()
        );
        queues()?.remove(root).context("queue")?;
        Ok(())
    }

    #[test]
    fn upgrades_only_generated_prep_and_keeps_the_original() -> Result<()> {
        let mut job = Job::new(
            "Prepare for \"Design at noon\" at 2026-12-16T12:00:00-05:00. Draft a concise agenda"
                .into(),
            None,
            None,
        );
        job.update(Status::Ready, "Ready");
        job.work.result = Some("Initial".into());
        job.work.edited_result = Some("Edited".into());
        upgrade(&mut job);
        assert!(job.work.meeting.is_none());
        job.work.prep_key = Some("occurrence".into());
        upgrade(&mut job);
        upgrade(&mut job);
        assert_eq!(
            job.work.meeting.as_ref().context("meeting")?.title,
            "Design at noon"
        );
        assert_eq!(job.work.sections.len(), 1);
        let section = job.work.sections.first().context("prep")?;
        assert_eq!(section.body, "Edited");
        assert_eq!(section.history.first().context("version")?.body, "Initial");
        let key = section.key.clone();
        let restored = change_section(&mut job.work, &key, Change::Restore(0))?;
        assert_eq!(restored.body, "Initial");
        assert_eq!(restored.history.last().context("undo")?.body, "Edited");
        Ok(())
    }

    #[test]
    fn history_coalesces_typing_and_preserves_original_after_restart() -> Result<()> {
        let mut work = result("abc", "prep", "").work;
        let key = "live:notes:1";
        change_section(&mut work, key, Change::AddNotes)?;
        change_section(&mut work, key, Change::Type("A".into()))?;
        let part = change_section(&mut work, key, Change::Type("AB".into()))?;
        assert_eq!(part.history.len(), 1);
        let part = change_section(&mut work, key, Change::Append("reply".into()))?;
        assert_eq!(part.body, "AB\n\nreply");
        for index in 0..35 {
            change_section(&mut work, key, Change::Replace(format!("version {index}")))?;
        }
        let mut reopened: Work = serde_json::from_slice(&serde_json::to_vec(&work)?)?;
        let part = change_section(&mut reopened, key, Change::Restore(0))?;
        assert_eq!(part.body, "");
        assert_eq!(part.history.len(), 30);
        assert_eq!(part.history.last().context("undo")?.body, "version 34");
        Ok(())
    }

    #[test]
    fn chat_remembers_only_confirmed_saves_in_this_brief() -> Result<()> {
        assert!(save_request(
            "Could you store back to the brain these questions in this layout?"
        ));
        assert!(!save_request(
            "Where did you actually save that in the brain?"
        ));
        assert!(!save_request("Don't save to my brain"));
        let mut jobs = vec![result("one", "question", "Template")];
        let id = jobs[0].work.id;
        combine(&mut jobs, id)?;
        let mut question = result("one", "question", "");
        add_context(&mut question, &jobs);
        assert!(
            !question
                .note
                .as_deref()
                .unwrap_or_default()
                .contains("confirmed earlier")
        );
        let key = jobs[0].work.sections[0].key.clone();
        let path = "notes/Interview.md";
        change_section(&mut jobs[0].work, &key, Change::SavedNote(path.into()))?;
        let jobs: Vec<Job> = serde_json::from_slice(&serde_json::to_vec(&jobs)?)?;
        for (key, category, expected) in [
            ("one", "question", true),
            ("two", "question", false),
            ("one", "recap", false),
        ] {
            let mut next = result(key, category, "");
            add_context(&mut next, &jobs);
            assert_eq!(
                next.note.as_deref().is_some_and(|text| text.contains(path)),
                expected
            );
        }
        Ok(())
    }

    #[test]
    fn sections_are_scoped_to_an_occurrence_and_share_edits() -> Result<()> {
        let mut jobs = Vec::new();
        for (key, category, body) in [
            ("a", "prep", "Original"),
            ("b", "prep", "Private"),
            ("a", "research", "Answer"),
            ("a", "ticket", "Issue"),
        ] {
            let job = result(key, category, body);
            let id = job.work.id;
            jobs.push(job);
            combine(&mut jobs, id)?;
        }
        assert_eq!(jobs.len(), 2);
        let work = &jobs.first().context("brief")?.work;
        assert_eq!(
            work.sections.iter().map(Section::kind).collect::<Vec<_>>(),
            ["Pre-meeting brief", "Q&A", "Follow-up"]
        );
        let mut next = result("a", "question", "");
        add_context(&mut next, &jobs);
        let context = next.note.context("meeting context")?;
        assert!(
            context.contains("Original")
                && context.contains("Issue")
                && !context.contains("Private")
        );
        Ok(())
    }

    fn install(root: &Path, jobs: Vec<Job>) -> Result<()> {
        let queue = Queue {
            jobs,
            provider: Default::default(),
            authenticated: false,
            checked: Instant::now(),
            highlights: vec![],
            series_projects: HashMap::new(),
            _lock: fs::File::create(root.join("tasks.lock"))?,
        };
        queue.save(root)?;
        queues()?.insert(root.into(), queue);
        Ok(())
    }

    #[test]
    fn recording_opens_only_its_own_ready_or_pending_brief() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut ready = result("first", "prep", "Agenda");
        ready.work.prep_key = Some("first".into());
        let mut pending = result("second", "prep", "");
        pending.work.prep_key = Some("second".into());
        pending.update(Status::Working, "Preparing");
        let mut removed = result("third", "prep", "");
        removed.work.prep_key = Some("third".into());
        removed.dismissed = true;
        let ready_id = ready.work.id;
        let pending_id = pending.work.id;
        install(
            root,
            vec![
                ready,
                pending,
                removed,
                result("fourth", "question", "Answer"),
            ],
        )?;
        assert_eq!(recording_brief(root, "first")?, (Some(ready_id), false));
        assert_eq!(recording_brief(root, "second")?, (Some(pending_id), false));
        assert_eq!(recording_brief(root, "third")?.0, None);
        assert_eq!(recording_brief(root, "fourth")?.0, None);
        uninstall_artifact(root)
    }

    #[test]
    fn opening_and_steering_a_blocked_task_preserves_identity_through_rename() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let question = "Summarize the thread";
        let mut task = Job::new(question.into(), None, None);
        let id = task.work.id;
        task.update(Status::NeedsYou, "Check Slack");
        task.work.decision = Some("Paste the relevant messages".into());
        install(root, vec![task])?;
        let open = || crate::codex_work::artifact(root, id);
        assert_eq!(open()?.status, Status::NeedsYou);
        assert!(rename_task(root, id, question, "premature").is_err());
        {
            let mut queues = queues()?;
            let job = queues
                .get_mut(root)
                .and_then(|queue| queue.jobs.first_mut())
                .context("job")?;
            assert!(job.edit(Some("Here are the messages".into()))?);
            assert_eq!(job.work.status, Status::Queued);
            job.update(Status::Working, "Writing");
        }
        assert_eq!(open()?.milestone, "Writing");
        {
            let mut queues = queues()?;
            let job = queues
                .get_mut(root)
                .and_then(|queue| queue.jobs.first_mut())
                .context("job")?;
            job.work.result = Some("Proposed decision".into());
            job.update(Status::Ready, "Done");
            prepare_document(&mut job.work);
        }
        assert!(rename_task(root, id, question, "  ").is_err());
        assert_eq!(
            rename_task(root, id, question, "Updated  title")?,
            "Updated title"
        );
        assert!(rename_task(root, id, question, "stale").is_err());
        assert_eq!(original_request(root, id).as_deref(), Some(question));
        let updated = open()?;
        assert_eq!(
            updated.sections.first().context("section")?.title,
            "Updated title"
        );
        assert_eq!(updated.result.as_deref(), Some("Proposed decision"));
        queues()?.remove(root);
        let persisted: Vec<Job> = serde_json::from_slice(&fs::read(root.join("tasks.json"))?)?;
        assert_eq!(
            persisted.first().context("saved")?.work.title,
            "Updated title"
        );
        Ok(())
    }

    #[test]
    fn a_review_stays_out_of_the_draft_and_future_context_until_applied() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut answer = result("today", "question", "Ship to all accounts.");
        let id = answer.work.id;
        let key = answer.work.prep_key.clone().context("key")?;
        let proposal = crate::dot_work::Suggestion {
            reviewer: "Coding".into(),
            quote: "Ship to all accounts.".into(),
            reason: "No rollback plan".into(),
            replacement: "Start with a small canary.".into(),
        };
        answer.work.suggestion = Some(proposal.clone());
        let mut jobs = vec![answer];
        combine(&mut jobs, id)?;
        let mut next = result("today", "question", "");
        add_context(&mut next, &jobs);
        let context = next.note.context("context")?;
        assert!(context.contains("Ship to all accounts.") && !context.contains("canary"));
        install(root, jobs)?;
        assert!(super::super::dismiss_suggestion(root, id, Some("wrong"), &proposal).is_err());
        super::super::dismiss_suggestion(root, id, Some(&key), &proposal)?;
        let saved = super::super::ready_result(root, id)?;
        let part = saved.sections.first().context("section")?;
        assert!(part.suggestion.is_none() && part.history.is_empty());
        assert_eq!(part.body, "Ship to all accounts.");
        Ok(())
    }

    #[test]
    fn rejection_keeps_feedback_and_only_removes_the_targeted_answer() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let prep = result("today", "prep", "Keep prep");
        let id = prep.work.id;
        let mut jobs = vec![prep];
        combine(&mut jobs, id)?;
        let answer = result("today", "research", "Rejected answer");
        let key = answer.work.prep_key.clone().context("key")?;
        let child = answer.work.id;
        jobs.push(answer);
        combine(&mut jobs, child)?;
        install(root, jobs)?;
        edit(root, id, "live:notes:mine", Change::AddNotes)?;
        edit(
            root,
            id,
            "live:notes:mine",
            Change::Type("Keep notes".into()),
        )?;
        assert!(matches!(reject(root,&key)?,Rejection::Updated(parent) if parent==id));
        assert!(matches!(reject(root, &key)?, Rejection::Suggestion));
        let saved: Vec<Job> = serde_json::from_slice(&fs::read(root.join("tasks.json"))?)?;
        let brief = &saved.first().context("brief")?.work;
        assert_eq!(brief.sections.len(), 2);
        let text = brief.result.as_deref().context("text")?;
        assert!(
            text.contains("Keep prep")
                && text.contains("Keep notes")
                && !text.contains("Rejected answer")
        );
        assert!(
            !fs::read_to_string(journal::find(root, id).context("log")?)?
                .contains("Rejected answer")
        );
        let prefs = proactive::Settings::load(root)?;
        assert_eq!(prefs.live_preference("research"), Some(false));
        assert_eq!(prefs.live_preference("ticket"), None);
        assert!(!fs::read_to_string(root.join("background.json"))?.contains("Rejected answer"));
        queues()?.remove(root);
        Ok(())
    }

    #[test]
    fn reject_standalone_and_in_flight_runs_only_after_feedback_is_saved() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut task = Job::new("private request".into(), None, None);
        task.work.result = Some("private answer".into());
        task.update(Status::Ready, "Done");
        let id = task.work.id;
        let key = run_key(&task.work);
        let log = journal::record(root, &task)?;
        let mut pending = result("today", "ticket", "");
        pending.update(Status::Working, "Drafting");
        let other = pending.work.prep_key.clone().context("key")?;
        install(root, vec![task, pending])?;
        let config = root.join("background.json");
        fs::write(&config, "invalid")?;
        assert!(reject(root, &key).is_err());
        assert_eq!(queues()?.get(root).context("queue")?.jobs.len(), 2);
        fs::write(
            &config,
            serde_json::to_vec(&proactive::Settings::default())?,
        )?;
        assert!(reject(root, &format!("{key}0")).is_err());
        assert!(matches!(reject(root,&key)?,Rejection::Deleted(found) if found==id));
        assert!(!log.exists());
        assert!(matches!(reject(root, &other)?, Rejection::Deleted(_)));
        assert!(queues()?.remove(root).context("queue")?.jobs.is_empty());
        let prefs = proactive::Settings::load(root)?;
        assert_eq!(prefs.vote(&key), Some(false));
        assert_eq!(prefs.vote(&other), Some(false));
        assert!(!fs::read_to_string(config)?.contains("private"));
        assert!(
            !super::super::feedback_guidance(root, &Job::new("fresh".into(), None, None))
                .is_empty()
        );
        Ok(())
    }

    #[test]
    fn recap_without_pre_meeting_prep_uses_the_recording() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        install(root, Vec::new())?;
        let mut meeting = result("unprepared", "notes", "")
            .work
            .meeting
            .context("call")?;
        meeting.capture = Some(Uuid::new_v4());
        attach_recording(root, meeting.clone(), String::new(), None)?;
        queue_recap(root, &meeting, "Transcript: We agreed on Monday.".into())?;
        let mut queue = queues()?.remove(root).context("queue")?;
        let recap = queue.jobs.pop().context("recap")?;
        assert_eq!(
            recap.note.as_deref(),
            Some("Transcript: We agreed on Monday.")
        );
        assert_eq!(recap.work.title, "Call recap");
        assert_eq!(recap.work.status, Status::Queued);
        assert!(recap.work.approval.is_none() && !recap.actions());
        assert_eq!(queue.jobs.len(), 1);
        Ok(())
    }

    #[test]
    fn automatic_recap_merges_once_into_the_recorded_occurrence() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let first = result("a", "prep", "Original agenda");
        let id = first.work.id;
        let second = result("b", "prep", "Another week");
        let other = second.work.id;
        let mut meeting = first.work.meeting.clone().context("meeting")?;
        let mut jobs = vec![first, second];
        combine(&mut jobs, id)?;
        combine(&mut jobs, other)?;
        install(root, jobs)?;
        meeting.capture = Some(Uuid::new_v4());
        attach_recording(
            root,
            meeting.clone(),
            "Typed note".into(),
            Some("Private scorecard".into()),
        )?;
        let mut wrong = meeting.clone();
        wrong.capture = Some(Uuid::new_v4());
        queue_recap(root, &wrong, "Different call".into())?;
        queue_recap(root, &meeting, String::new())?;
        assert_eq!(queues()?[root].jobs.len(), 2);
        for _ in 0..2 {
            queue_recap(root, &meeting, "We agreed to test a pilot.".into())?;
        }
        let key = format!("live:recap:{}", meeting.capture.context("recording")?);
        {
            let mut all = queues()?;
            let queue = all.get_mut(root).context("queue")?;
            assert_eq!(queue.jobs.len(), 3);
            let child = queue.jobs.last_mut().context("recap")?;
            assert_eq!(child.work.prep_key.as_ref(), Some(&key));
            assert_eq!(child.note.as_deref(), Some("We agreed to test a pilot."));
            assert!(child.resume && !child.actions() && child.tools.servers.is_empty());
            assert!(child.instructions[0].contains("Never send"));
            child.work.result = Some("## Decisions\n\nTest a pilot.".into());
            child.update(Status::Ready, "Ready");
            let child_id = child.work.id;
            finish(queue, root, child_id)?;
        }
        edit(root, id, &key, Change::Type("My revised recap".into()))?;
        queue_recap(root, &meeting, "Repeat".into())?;
        let jobs = queues()?.remove(root).context("queue")?.jobs;
        assert_eq!(jobs.len(), 2);
        let work = &jobs.iter().find(|j| j.work.id == id).context("brief")?.work;
        let recap = work
            .sections
            .iter()
            .find(|p| p.kind() == "Recap")
            .context("section")?;
        assert_eq!(recap.body, "My revised recap");
        let text = work.result.as_deref().context("document")?;
        assert!(
            text.contains("Original agenda")
                && text.contains("Typed note")
                && text.contains("My revised recap")
        );
        assert!(!text.contains("Private scorecard"));
        assert_eq!(
            jobs.iter()
                .find(|j| j.work.id == other)
                .context("other week")?
                .work
                .sections
                .len(),
            1
        );
        assert!(
            !fs::read_to_string(root.join("tasks.json"))?.contains("We agreed to test a pilot.")
        );
        Ok(())
    }

    #[test]
    fn recording_attaches_once_and_limits_notes_to_explicit_chat() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let first = result("a", "prep", "Before");
        let mut meeting = first.work.meeting.clone().context("meeting")?;
        let id = first.work.id;
        let mut jobs = vec![first];
        combine(&mut jobs, id)?;
        let queue = Queue {
            jobs,
            provider: Default::default(),
            authenticated: false,
            checked: Instant::now(),
            highlights: vec![],
            series_projects: HashMap::new(),
            _lock: fs::File::create(root.join("tasks.lock"))?,
        };
        queues()?.insert(root.into(), queue);
        meeting.capture = Some(Uuid::new_v4());
        attach_recording(
            root,
            meeting.clone(),
            "Personal notes".into(),
            Some("Private evidence".into()),
        )?;
        let key = format!("live:scorecard:{}", meeting.capture.context("capture")?);
        edit(
            root,
            id,
            &key,
            Change::Type("Private evidence · edited".into()),
        )?;
        attach_recording(
            root,
            meeting.clone(),
            "Duplicate".into(),
            Some("Duplicate".into()),
        )?;
        let jobs = queues()?.remove(root).context("queue")?.jobs;
        assert_eq!(jobs.len(), 1);
        let brief = &jobs.first().context("brief")?.work;
        assert_eq!(brief.id, id);
        assert_eq!(brief.meeting.as_ref(), Some(&meeting));
        assert_eq!(brief.sections.len(), 3);
        let draft = brief.sections.last().context("scorecard")?;
        assert_eq!(draft.kind(), "Scorecard");
        assert_eq!(draft.body, "Private evidence · edited");
        assert!(
            !brief
                .result
                .as_deref()
                .context("result")?
                .contains("Private evidence")
        );
        for (category, include_notes) in [("question", true), ("research", false)] {
            let mut job = result("a", category, "");
            add_context(&mut job, &jobs);
            let context = job.note.context("context")?;
            assert!(context.contains("Before"));
            assert_eq!(context.contains("Personal notes"), include_notes);
            assert!(!context.contains("Private evidence"));
        }
        Ok(())
    }

    #[test]
    fn opening_survives_restart_and_only_agent_updates_realert() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let mut jobs = vec![];
        let mut first = result("a", "prep", "Original");
        first.automatic = Some(proactive::Origin::Meeting("a".into()));
        let id = first.work.id;
        jobs.push(first);
        combine(&mut jobs, id)?;
        let work = jobs.first().context("brief")?.work.clone();
        let queue = Queue {
            jobs,
            provider: Default::default(),
            authenticated: false,
            checked: Instant::now(),
            highlights: vec![],
            series_projects: HashMap::new(),
            _lock: fs::File::create(root.join("tasks.lock"))?,
        };
        queues()?.insert(root.into(), queue);
        mark_read(root, id, work.updated_at)?;
        let reopened: Vec<Job> = serde_json::from_slice(&fs::read(root.join("tasks.json"))?)?;
        assert_eq!(reopened.len(), 1);
        assert!(summarize(&reopened, Utc::now()).ready.is_empty());
        edit(
            root,
            id,
            &work.sections.first().context("prep")?.key,
            Change::Type("My change".into()),
        )?;
        let mut saved: Vec<Job> = serde_json::from_slice(&fs::read(root.join("tasks.json"))?)?;
        assert!(summarize(&saved, Utc::now()).ready.is_empty());
        let path = journal::find(root, id).context("local history")?;
        assert!(fs::read_to_string(path)?.contains("My change"));
        let second = result("a", "draft", "New work");
        let child = second.work.id;
        saved.push(second);
        assert_eq!(combine(&mut saved, child)?, id);
        assert_eq!(summarize(&saved, Utc::now()).ready.len(), 1);
        let updated = &saved.first().context("brief")?.work;
        assert!(
            updated
                .result
                .as_ref()
                .is_some_and(|text| text.contains("My change") && text.contains("New work"))
        );
        let mut pending = result("a", "draft", "");
        pending.update(Status::Working, "In progress");
        queues()?.get_mut(root).context("queue")?.jobs.push(pending);
        delete_ready(root, id, work.updated_at)?;
        let queue = queues()?.remove(root).context("queue")?;
        assert!(queue.jobs.iter().all(|job| job.dismissed));
        Ok(())
    }
}
