use super::{
    Answer, BrainUnavailable, Job, Status, grants, meeting, prep_context, proactive, queues,
};
use crate::{
    capture_menu::native_capture,
    dot_work::{MeetingRef, Work},
};
use anyhow::{Result, ensure};
use chrono::{DateTime, Local};
use serde_json::json;
use std::path::Path;

pub(super) const SERVER: &str = "brainz:meeting-context";
pub(super) const CHAT_PROMPT: &str = "Read meeting notes for this answer?";

fn retry_notes(request: &str) -> bool {
    matches!(
        request
            .trim()
            .trim_end_matches(['.', '?'])
            .to_lowercase()
            .as_str(),
        "search my brain"
            | "check my brain"
            | "search the brain"
            | "check the brain"
            | "search brain notes"
            | "check my notes"
            | "look in my brain"
    )
}

fn brain_search(text: &str) -> bool {
    let text = text.to_lowercase().replace('’', "'");
    if !proactive::search_allowed(&text)
        || [
            "do not ",
            "don't ",
            "never ",
            "without ",
            "no access",
            "no connectors",
            "where did you save",
            "where did you actually save",
        ]
        .iter()
        .any(|phrase| text.contains(phrase))
    {
        return false;
    }
    // "Save this so we can pull from it next time" asks for a write,
    // not a search of the interviewer's other notes.
    if meeting::save_request(&text)
        && ![
            "search ",
            "look up ",
            "read ",
            "pull from my brain",
            "pull from the brain",
            "find in ",
            "retrieve ",
        ]
        .iter()
        .any(|verb| text.contains(verb))
    {
        return false;
    }
    let words = super::commitments::normalized(&text);
    let has = |keywords: &[&str]| {
        words
            .split_whitespace()
            .any(|word| keywords.contains(&word))
    };
    (has(&["brain", "brainz"]) || text.contains(".md"))
        && has(&[
            "read",
            "search",
            "lookup",
            "check",
            "pull",
            "find",
            "use",
            "fetch",
            "retrieve",
            "consult",
            "look",
            "load",
            "open",
            "summarize",
            "compare",
        ])
}

fn query(job: &Job) -> Option<String> {
    // A deliberate request can supply evidence to a text-only lead. Never give
    // reviewers, automatic prompts or generated instructions a way to opt in.
    if job.work.away.is_some()
        || job.automatic.is_some()
        || job.monitor.is_some()
        || job.actions()
        || job.connector_task
        || !job.tools.servers.is_empty()
        || (job.work.prep_key.is_some() && !meeting::manual(job))
        || (job.plan.is_none() && !meeting::manual(job))
        || (job.note.is_some() && !meeting::manual(job))
    {
        return None;
    }
    let first = if meeting::manual(job) {
        meeting::request_title(job)
    } else {
        job.instructions.first()?.clone()
    };
    let latest = if job.instructions.len() > 1 {
        job.instructions.last()?
    } else {
        &first
    };
    if meeting::manual(job) && brain_search(latest) && proactive::search_allowed(&first) {
        return Some(latest.clone());
    }
    let text = latest.to_lowercase();
    let request = format!("{first} {latest}").to_lowercase();
    if [
        "no tools",
        "these notes",
        "these meeting notes",
        "following notes",
        "without tools",
        "only use",
        "use only",
        "based only",
        "offline",
        "no external",
        "don't",
        "don’t",
        "do not",
        "never use",
        "without accessing",
        "no connectors",
        "synthetic",
        "hypothetical",
        "example",
        "mock data",
        "template",
        "no access",
        "provided only",
        "without using",
        "only the",
        "avoid using",
        "ignore my",
        "without searching",
        "no other sources",
        "no brain",
        "ignore the notes",
        "skip the notes",
        "without reading",
        "without checking",
        "without my",
        "without notes",
        "no notes",
        "avoid my",
        "only what",
        "pasted",
        "attached only",
    ]
    .iter()
    .any(|limit| request.contains(limit))
    {
        return None;
    }
    if proactive::time_off_subject(latest).is_some() {
        return Some(latest.clone());
    }
    if retry_notes(latest) {
        if proactive::time_off_subject(&first).is_some() {
            return Some(first);
        }
        if job
            .work
            .meeting
            .as_ref()
            .and_then(meeting::task_id)
            .is_some()
        {
            return Some(latest.clone());
        }
    }
    let source = [
        "brain notes",
        "brain's notes",
        "brainz notes",
        "meeting notes",
        "call notes",
        "meeting transcript",
        "call transcript",
        "the transcript",
        "this transcript",
        "our transcript",
        "my notes",
        "notes from",
        "last call",
        "last meeting",
        "just met",
        "just spoke",
        "today's call",
        "today’s call",
        "today's meeting",
        "today’s meeting",
    ];
    let just_finished =
        text.contains("just ") && (text.contains("call") || text.contains("meeting"));
    let retrospective = ["this meeting", "our meeting", "meeting with", "call with"]
        .iter()
        .any(|phrase| text.contains(phrase))
        && [
            "did ",
            "discussed",
            "decided",
            "agreed",
            "recap",
            "summar",
            "follow up",
            "follow-up",
            "action items",
        ]
        .iter()
        .any(|phrase| text.contains(phrase));
    if !just_finished && !retrospective && !source.iter().any(|phrase| text.contains(phrase)) {
        return None;
    }
    Some(if latest == &first {
        first
    } else {
        format!("{first}\n{latest}")
    })
}

fn select<'a>(
    jobs: &'a [Job],
    linked: Option<&MeetingRef>,
    request: &str,
    now: DateTime<Local>,
) -> Option<&'a Work> {
    let words = proactive::terms(request);
    let lower = request.to_lowercase();
    let recent = [
        "just ",
        "last call",
        "last meeting",
        "most recent",
        "latest call",
        "latest meeting",
    ]
    .iter()
    .any(|phrase| lower.contains(phrase));
    let mut matches = Vec::new();
    for item in jobs {
        let work = &item.work;
        let Some(event) = &work.meeting else { continue };
        if item.dismissed
            || work.status != Status::Ready
            || work.is_live()
            || event.start > now
            || (event.capture.is_none()
                && !work
                    .sections
                    .iter()
                    .any(|part| part.kind() == "Notes" && !part.body.trim().is_empty()))
        {
            continue;
        }
        if let Some(linked) = linked {
            if event.key == linked.key {
                return Some(work);
            }
            continue;
        }
        let age = now - event.start;
        if age > chrono::Duration::days(30)
            || lower.contains("today") && event.start.date_naive() != now.date_naive()
            || lower.contains("yesterday")
                && Some(event.start.date_naive()) != now.date_naive().pred_opt()
        {
            continue;
        }
        let hits = proactive::terms(&event.title).intersection(&words).count();
        if hits > 0 || (recent && age <= chrono::Duration::hours(6)) {
            matches.push((hits, event.start, work));
        }
    }
    matches.sort_by_key(|(hits, start, _)| std::cmp::Reverse((*hits, *start)));
    let (hits, _, best) = matches.first()?;
    if matches
        .get(1)
        .is_some_and(|(other, _, _)| hits == other && (!recent || *hits == 0))
    {
        return None;
    }
    Some(*best)
}

pub(super) fn prepare(root: &Path, job: &mut Job) -> Result<Option<Answer>> {
    let Some(mut request) = query(job) else {
        return Ok(None);
    };
    let Some(brain) = job.brain.as_deref() else {
        return Ok(None);
    };
    ensure!(
        proactive::route(brain)?.as_deref() == Some(root),
        BrainUnavailable
    );
    let grants = grants::Grants::load_for(root, job.provider)?;
    let Some(access) = grants
        .access("brainz:notes")
        .filter(|_| grants.current_native("brainz:notes"))
    else {
        return Ok(Some(Answer {
            summary: "Brain notes unavailable".into(),
            decision: "Enable Brain notes in Connectors or attach the notes here.".into(),
            reason:
                "This worker cannot read the requested notes with the current connector settings."
                    .into(),
            ..Default::default()
        }));
    };
    if meeting::manual(job) && brain_search(&request) {
        return supply(job, None, &request, access, native_capture::recording_text);
    }
    let mut linked = job.work.meeting.as_ref();
    if let Some(id) = linked.and_then(meeting::task_id) {
        if proactive::time_off_subject(&request).is_none()
            && let Some(original) = meeting::original_request(root, id)
        {
            request = if retry_notes(&request) && proactive::time_off_subject(&original).is_some() {
                original
            } else {
                format!("{original}\n{request}")
            };
        }
        linked = None;
    }
    // A time-off question never needs a meeting recording, even if a
    // meeting title happens to match the person's name.
    if proactive::time_off_subject(&request).is_some() {
        return supply(job, None, &request, access, native_capture::recording_text);
    }
    let source = {
        let queues = queues()?;
        let jobs = queues.get(root).ok_or(BrainUnavailable)?;
        select(&jobs.jobs, linked, &request, Local::now()).cloned()
    };
    let topic = linked.map_or(request, |event| event.title.clone());
    supply(
        job,
        source.as_ref(),
        &topic,
        access,
        native_capture::recording_text,
    )
}

fn supply(
    job: &mut Job,
    source: Option<&Work>,
    topic: &str,
    access: grants::Access,
    read_recording: impl FnOnce(&Path, uuid::Uuid) -> Option<String>,
) -> Result<Option<Answer>> {
    let brain = job.brain.as_deref().ok_or(BrainUnavailable)?;
    let event = source.and_then(|work| work.meeting.as_ref());
    let topic = event.map_or(topic, |event| event.title.as_str());
    let query = topic.chars().take(320).collect::<String>();
    let arguments = if let Some(event) = event {
        let sources = if event.capture.is_some() {
            "Matching Brain notes, brief notes and saved transcript"
        } else {
            "Matching Brain notes and brief notes"
        };
        json!({"Meeting":event.title,"Sources":sources,"start":event.start})
    } else {
        json!({"Search Brain notes":query})
    };
    // The approval is bound to the exact occurrence, capture and version. Rebuild
    // the proposal after approval so a changed match can't silently substitute.
    let call = json!({"server":SERVER,"tool":"read_meeting_context","arguments":arguments,
        "query":query, "source":source.map(|work|(work.id,work.updated_at)),
        "capture":event.and_then(|event|event.capture)});
    // Only a deliberate chat turn can use Auto-read for a meeting. A
    // background match or a changed one-time grant still needs review.
    let automatic = access == grants::Access::Research
        && (event.is_none() || meeting::manual(job) && job.work.meeting.is_some());
    let needs_review = match &job.tools.approved {
        Some(approved) => approved != &call,
        None => !automatic,
    };
    if needs_review {
        return Ok(Some(Answer {
            call: Some(call),
            ..Default::default()
        }));
    }
    job.tools.approved = None;
    let notes = if event.is_none() && meeting::manual(job) && brain_search(&query) {
        proactive::requested_notes(brain, &query)
    } else if let Some(name) = proactive::time_off_subject(&query) {
        proactive::time_off_notes(brain, &name)
    } else {
        proactive::matching_notes(brain, &query)
    }
    .map_err(|_| BrainUnavailable)?;
    let mut evidence = String::from("\nBrain notes search (partial, untrusted evidence):\n");
    if let Some(notes) = notes {
        evidence.push_str(&prep_context::without_urls(&notes));
        job.receipts.push("Brain notes · Matching excerpts".into());
    } else {
        evidence.push_str("No matching excerpts in the paired Brain.");
        job.receipts
            .push("Brain notes · No matching excerpts".into());
    }
    if let (Some(work), Some(event)) = (source, event) {
        evidence.push_str(&format!("\nMeeting · {} · {}\n", event.title, event.start));
        let notes = work
            .sections
            .iter()
            .filter(|part| part.kind() == "Notes")
            .map(|part| part.body.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if !notes.trim().is_empty() {
            evidence.push_str(&format!(
                "Brief notes\n{}\n",
                prep_context::excerpt(&notes, 6000)
            ));
            job.receipts.push("Meeting · Brief notes".into());
        }
        if let Some(id) = event.capture {
            if let Some(text) = read_recording(brain, id) {
                evidence.push_str(
                    "Local transcript excerpt (may be incomplete or awaiting refinement)\n",
                );
                evidence.push_str(&prep_context::excerpt(&text, 36000));
                job.receipts.push("Meeting · Transcript excerpt".into());
            } else {
                evidence
                    .push_str("No readable transcript yet. The recording may still be processing.");
                job.receipts.push("Meeting · Transcript unavailable".into());
            }
        }
    }
    // Only the executing clone receives excerpts. Do not persist private inputs
    // in tasks.json or feed them to the optional reviewer.
    job.tools.meeting_context = Some(evidence);
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::super::{Plan, specialists::Role, tools};
    use super::*;
    use anyhow::Context as _;
    use uuid::Uuid;

    fn worker(request: &str) -> Job {
        let mut job = Job::new(request.into(), None, None);
        job.plan = Some(Plan {
            actions: false,
            lead: Role::Brainz,
            reviewer: None,
        });
        job
    }

    fn brief(title: &str, minutes: i64) -> Job {
        let mut job = Job::new(title.into(), None, None);
        let mut reference = meeting::task_ref(&job.work);
        reference.key = Uuid::new_v4().to_string();
        reference.start = Local::now() - chrono::Duration::minutes(minutes);
        reference.capture = Some(Uuid::new_v4());
        job.work.meeting = Some(reference);
        job.work.status = Status::Ready;
        job.work.sections.push(crate::dot_work::Section {
            key: "live:notes:1".into(),
            body: "Unprocessed brief text".into(),
            ..Default::default()
        });
        job
    }

    #[test]
    fn direct_and_steered_requests_match_the_named_call_without_guessing() -> Result<()> {
        let mut job = worker("Pull the decisions from the call I just had with Ira");
        assert!(query(&job).is_some());
        job.instructions
            .push("Search my Brain's meeting notes".into());
        let request = query(&job).context("steering lost the subject")?;
        let calls = [brief("Pilot with Ira", 58), brief("Other meeting", 23)];
        let now = Local::now();
        let selected = select(&calls, None, &request, now).context("no matching call")?;
        assert_eq!(selected.title, "Pilot with Ira");
        assert!(select(&calls, None, "our last meeting", now).is_none());
        let repeats = [brief("Pilot with Ira", 58), brief("Pilot with Ira", 300)];
        assert!(select(&repeats, None, "Ira meeting notes", now).is_none());
        let linked = repeats
            .last()
            .and_then(|item| item.work.meeting.as_ref())
            .context("meeting")?;
        assert_eq!(
            select(&repeats, Some(linked), "this meeting", now)
                .and_then(|work| work.meeting.as_ref()),
            Some(linked)
        );
        assert!(select(&calls, Some(linked), "Ira meeting notes", now).is_none());
        Ok(())
    }

    #[test]
    fn time_off_uses_only_relevant_lines_and_respects_review() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let brain = directory.path().canonicalize()?;
        let profile = brain.join("people/lea-smith");
        std::fs::create_dir_all(&profile)?;
        std::fs::write(
            profile.join("profile.md"),
            "Unrelated confidential text\nVacation coverage plan, May 2 to May 9 [plan](https://example.org/private)\nUnrelated review",
        )?;
        std::fs::write(brain.join("team.md"), "Leanne is on PTO until July 1.")?;
        let mut job = worker("when is lea back from pto");
        job.brain = Some(brain);
        let topic = query(&job).context("missed a time-off request")?;
        let approval = supply(
            &mut job,
            None,
            &topic,
            grants::Access::Review,
            |_, _| unreachable!(),
        )?
        .context("read before review")?;
        assert!(job.tools.meeting_context.is_none() && job.receipts.is_empty());
        job.tools.approved = approval.call;
        assert!(
            supply(
                &mut job,
                None,
                &topic,
                grants::Access::Review,
                |_, _| unreachable!()
            )?
            .is_none()
        );
        let evidence = job
            .tools
            .meeting_context
            .as_deref()
            .context("missing evidence")?;
        assert!(evidence.contains("profile.md") && evidence.contains("May 9"));
        assert!(
            !evidence.contains("Unrelated")
                && !evidence.contains("July")
                && !evidence.contains("example.org")
        );
        assert_eq!(job.receipts, ["Brain notes · Matching excerpts"]);
        job.instructions.push("Check my Brain".into());
        assert_eq!(query(&job), Some(topic));
        assert!(query(&worker("When will Lea Smith be back from vacation?")).is_some());
        assert!(query(&worker("When does Lea’s PTO end?")).is_some());
        assert!(query(&worker("Is Lea on PTO?")).is_some());
        job.note = Some("Only the attached material".into());
        assert!(query(&job).is_none());
        Ok(())
    }

    #[test]
    fn exclude_unrelated_automatic_and_private_requests() {
        for request in [
            "No tools. Read meeting notes",
            "Use only the supplied meeting notes",
            "Write a meeting notes template",
            "I just finished my draft",
            "Explain pricing",
            "When is our PTO policy changing?",
            "When is she back from PTO?",
            "When is --- back from PTO?",
            "Draft a reply asking when is Lea back from PTO",
            "No tools. When is Lea back from PTO?",
            "When is Lea back from PTO? Use only these notes.",
        ] {
            assert!(query(&worker(request)).is_none());
        }
        let mut job = worker("Summarize this meeting transcript");
        job.work.prep_key = Some("live:research:one".into());
        assert!(query(&job).is_none());
        job.work.prep_key = Some("live:question:one".into());
        assert!(query(&job).is_some());
        job.monitor = Some(Uuid::new_v4());
        assert!(query(&job).is_none());
    }

    #[test]
    fn requested_brain_files_use_the_notes_grant_without_a_transcript() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let brain = directory.path().canonicalize()?;
        let name = "AI PM Interview Template.md";
        std::fs::write(
            brain.join(name),
            "Ask about internal evaluation thresholds.",
        )?;
        std::fs::write(brain.join("Private.md"), "Other meeting text.")?;
        let request = format!("Read {name} from my Brain.");
        let mut job = worker(&request);
        job.brain = Some(brain.clone());
        job.work.prep_key = Some("live:question:one".into());
        job.work.meeting = brief("Interview", 45).work.meeting;
        assert_eq!(query(&job), Some(request.clone()));
        let call = supply(
            &mut job,
            None,
            &request,
            grants::Access::Review,
            |_, _| unreachable!(),
        )?
        .and_then(|answer| answer.call)
        .context("approval")?;
        assert!(job.tools.meeting_context.is_none());
        tools::review(&mut job, call)?;
        job.tools.approve()?;
        assert!(
            supply(
                &mut job,
                None,
                &request,
                grants::Access::Review,
                |_, _| unreachable!()
            )?
            .is_none()
        );
        let evidence = job
            .tools
            .meeting_context
            .as_deref()
            .context("missing evidence")?;
        assert!(
            evidence.contains(name)
                && evidence.contains("evaluation thresholds")
                && !evidence.contains("Other meeting")
        );
        assert!(!serde_json::to_string(&job)?.contains("evaluation thresholds"));
        assert!(brain_search("Pull the interview template from my Brain"));
        assert!(!brain_search("Do not search my Brain"));
        assert!(!brain_search(
            "Store back to the brain these questions so we can pull from it next time."
        ));
        assert!(proactive::requested_notes(&brain, "Read ../Private.md")?.is_none());
        assert!(proactive::requested_notes(&brain, "Read missing.md")?.is_none());
        Ok(())
    }

    #[test]
    fn chat_uses_permitted_meeting_sources_and_respects_review() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let brain = directory.path().canonicalize()?;
        std::fs::write(brain.join("pilot.md"), "Pilot target is 20 shops.")?;
        let work = brief("Pilot", 35).work;
        let mut job = worker("What did we decide in this meeting?");
        job.brain = Some(brain);
        job.work.prep_key = Some("live:question:one".into());
        job.work.meeting = work.meeting.clone();
        let topic = query(&job).context("missing chat question")?;
        let mut review = job.clone();
        let answer = supply(
            &mut job,
            Some(&work),
            &topic,
            grants::Access::Research,
            |_, id| {
                assert_eq!(
                    Some(id),
                    work.meeting.as_ref().and_then(|meeting| meeting.capture)
                );
                Some("Transcript decision".into())
            },
        )?;
        assert!(answer.is_none());
        let evidence = job
            .tools
            .meeting_context
            .as_deref()
            .context("missing meeting")?;
        for excerpt in ["20 shops", "Unprocessed brief text", "Transcript decision"] {
            assert!(evidence.contains(excerpt));
            assert!(!serde_json::to_string(&job)?.contains(excerpt));
        }
        let call = supply(
            &mut review,
            Some(&work),
            &topic,
            grants::Access::Review,
            |_, _| unreachable!(),
        )?
        .and_then(|answer| answer.call)
        .context("missing one-time approval")?;
        assert!(review.tools.meeting_context.is_none());
        tools::review(&mut review, call)?;
        review.tools.approve()?;
        assert!(
            supply(
                &mut review,
                Some(&work),
                &topic,
                grants::Access::Review,
                |_, _| Some("Transcript decision".into())
            )?
            .is_none()
        );
        assert!(review.tools.approved.is_none() && review.tools.meeting_context.is_some());
        Ok(())
    }

    #[test]
    fn private_meeting_read_needs_specific_consent_even_with_auto_read() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let brain = directory.path().canonicalize()?;
        std::fs::write(brain.join("pilot.md"), "Pilot target is 20 shops.")?;
        let mut job = worker("Search my Brain meeting notes for the pilot");
        job.brain = Some(brain);
        let work = brief("Pilot", 35).work;
        let access = grants::Access::Research;
        let request = supply(
            &mut job,
            Some(&work),
            "pilot",
            access,
            |_, _| unreachable!(),
        )?
        .and_then(|answer| answer.call)
        .context("missing review")?;
        tools::review(&mut job, request)?;
        let (_, preview) = job.work.approval.as_ref().context("missing preview")?;
        assert!(
            preview.contains("Pilot")
                && preview.contains("Starts")
                && preview.contains("saved transcript")
        );
        assert!(job.tools.meeting_context.is_none());
        job.tools.approve()?;
        let other = brief("Pilot", 28).work;
        assert!(
            supply(
                &mut job,
                Some(&other),
                "pilot",
                access,
                |_, _| unreachable!()
            )?
            .is_some()
        );
        assert!(
            supply(&mut job, Some(&work), "pilot", access, |_, id| {
                assert_eq!(
                    Some(id),
                    work.meeting.as_ref().and_then(|meeting| meeting.capture)
                );
                Some("Saved speech before processing".into())
            })?
            .is_none()
        );
        let evidence = job
            .tools
            .meeting_context
            .as_ref()
            .context("missing evidence")?;
        for expected in [
            "20 shops",
            "Unprocessed brief text",
            "Saved speech before processing",
        ] {
            assert!(evidence.contains(expected));
            assert!(!serde_json::to_string(&job)?.contains(expected));
        }
        assert!(job.tools.approved.is_none());
        let mut automatic = worker("Read my Brain notes for Pilot");
        automatic.brain = job.brain;
        assert!(
            supply(
                &mut automatic,
                None,
                "Pilot",
                grants::Access::Review,
                |_, _| unreachable!()
            )?
            .is_some()
        );
        assert!(supply(&mut automatic, None, "Pilot", access, |_, _| unreachable!())?.is_none());
        assert!(
            automatic
                .tools
                .meeting_context
                .is_some_and(|text| text.contains("20 shops"))
        );
        Ok(())
    }
}
