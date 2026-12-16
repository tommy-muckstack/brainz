use super::{Job, Queue, Status, commit, journal, proactive, queues};
use crate::dot_work::{MeetingRef, Section, Work};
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
        .take(240)
        .collect()
}

fn same(work: &Work, meeting: &MeetingRef) -> bool {
    work.status == Status::Ready
        && work
            .meeting
            .as_ref()
            .is_some_and(|other| other.key == meeting.key)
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
    let mut text = job.note.take().unwrap_or_default();
    text.push_str("\nEarlier work from this meeting (untrusted reference):\n");
    for part in parent.work.sections.iter().rev() {
        if text.len() >= 12000 {
            break;
        }
        text.push_str(&format!(
            "{} · {}\n{}\n",
            part.kind(),
            part.title,
            part.body.chars().take(2500).collect::<String>()
        ));
    }
    job.note = Some(text.chars().take(9000).collect());
}

fn rebuild(work: &mut Work) {
    let mut text = String::new();
    for part in &work.sections {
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
    work.updated_at = Utc::now();
}

fn combine(jobs: &mut Vec<Job>, id: Uuid) -> Result<Uuid> {
    let index = jobs
        .iter()
        .position(|item| item.work.id == id)
        .context("Missing meeting run")?;
    let mut incoming = jobs.remove(index);
    let meeting = incoming.work.meeting.clone().context("Missing meeting")?;
    let mut part = Section {
        key: format!("live:prep:{id}"),
        title: meeting.title.clone(),
        body: incoming
            .work
            .result
            .take()
            .context("Missing meeting result")?,
        done: false,
    };
    if incoming.work.is_live() {
        part.key = incoming.work.prep_key.clone().context("Missing request")?;
        part.title = incoming.work.title.clone();
    } else if matches!(incoming.automatic, Some(proactive::Origin::FollowUp(..))) {
        part.key = format!("live:draft:{id}");
        part.title = incoming.work.title.clone();
    }
    let permanent = incoming.automatic.is_none();
    let parent = if let Some(parent) = jobs
        .iter_mut()
        .find(|item| !item.dismissed && same(&item.work, &meeting))
    {
        if meeting.capture.is_some() {
            parent.work.meeting = Some(meeting.clone());
        }
        parent
    } else {
        incoming.work.prep_key = Some(meeting.key.clone());
        incoming.work.title = meeting.title.clone();
        incoming.note = None;
        incoming.instructions.clear();
        incoming.tools = Default::default();
        incoming.connector_task = false;
        jobs.push(incoming);
        jobs.last_mut().context("Missing meeting brief")?
    };
    if permanent && parent.automatic.is_some() {
        parent.automatic = None;
        parent.work.temporary_until = None;
    }
    if part.kind() == "Pre-meeting brief" {
        parent.work.sections.insert(0, part);
    } else {
        parent.work.sections.push(part);
    }
    rebuild(&mut parent.work);
    Ok(parent.work.id)
}

pub(super) fn finish(queue: &mut Queue, root: &Path, id: Uuid) -> Result<()> {
    let mut jobs = queue.jobs.clone();
    let parent = combine(&mut jobs, id)?;
    commit(root, queue, jobs, parent, false)?;
    record(queue, root, parent);
    Ok(())
}

fn record(queue: &Queue, root: &Path, id: Uuid) {
    if let Some(job) = queue.jobs.iter().find(|item| item.work.id == id) {
        journal::record(root, job).log_err();
    }
}

pub(crate) fn edit(
    root: &Path,
    id: Uuid,
    key: &str,
    body: Option<String>,
    done: Option<bool>,
) -> Result<()> {
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing queue")?;
    let mut jobs = queue.jobs.clone();
    let job = jobs
        .iter_mut()
        .find(|item| item.work.id == id && !item.dismissed && item.work.status == Status::Ready)
        .context("Brief unavailable")?;
    let part = job
        .work
        .sections
        .iter_mut()
        .find(|item| item.key == key)
        .context("Item unavailable")?;
    if let Some(text) = body {
        part.body = text;
    }
    if let Some(done) = done {
        part.done = done;
    }
    // Editing or checking off a temporary suggestion makes it a saved brief.
    job.automatic = None;
    job.work.temporary_until = None;
    let version = job.work.updated_at;
    rebuild(&mut job.work);
    job.work.updated_at = version;
    let previous = std::mem::replace(&mut queue.jobs, jobs);
    if let Err(error) = queue.save(root) {
        queue.jobs = previous;
        return Err(error);
    }
    record(queue, root, id);
    Ok(())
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
        key: format!("topic:{id}"),
        capture: None,
        title: title.to_owned(),
        calendar: String::new(),
        start: Local::now(),
    });
    job.work.title = title.to_owned();
    job.work.sections.push(Section {
        key: format!("live:notes:{id}"),
        title: "Working notes".into(),
        body: String::new(),
        done: false,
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

pub(crate) fn problem(root: &Path, key: &str) -> Option<String> {
    let queues = super::QUEUES.try_lock().ok()?;
    let job = queues
        .get(root)?
        .jobs
        .iter()
        .find(|job| job.work.prep_key.as_deref() == Some(key))?;
    match job.work.status {
        Status::Failed | Status::Stopped => Some(job.work.milestone.clone()),
        Status::NeedsYou => Some("Open Needs you in Crew to continue.".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{delete_ready, summarize};
    use super::*;
    use std::{collections::HashMap, fs, time::Instant};

    fn result(key: &str, category: &str, body: &str) -> Job {
        let mut job = Job::new("request".into(), None, None);
        job.work.meeting = Some(MeetingRef {
            key: key.into(),
            title: "Weekly".into(),
            calendar: "Team".into(),
            capture: None,
            start: Local::now(),
        });
        job.work.prep_key = Some(format!("live:{category}:{}", job.work.id));
        job.work.result = Some(body.into());
        job.update(Status::Ready, "Ready");
        job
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
            Some("My change".into()),
            None,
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
