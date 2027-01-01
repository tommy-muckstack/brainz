use super::{Job, Status, integrations, proactive, queues};
use crate::{CalendarEvent, dot_work::Work, sticky_links};
use anyhow::{Context as _, Result, ensure};
use std::{collections::HashSet, path::Path};

pub(super) fn without_urls(text: &str) -> String {
    let mut output = text.to_owned();
    for link in sticky_links::find(text).into_iter().rev() {
        // A Markdown link can itself have a URL for its visible text.
        let name = link
            .name
            .as_deref()
            .filter(|name| !name.contains("://"))
            .unwrap_or("[link]");
        output.replace_range(link.range, name);
    }
    output
}

fn prior_notes<'a>(
    jobs: &'a [Job],
    series: &str,
    start: chrono::DateTime<chrono::Local>,
) -> Vec<&'a Work> {
    let mut history = jobs
        .iter()
        .filter(|job| {
            !job.dismissed
                && job.work.status == Status::Ready
                && job.work.series_key.as_deref() == Some(series)
                && job.work.meeting.as_ref().is_some_and(|m| m.start < start)
                && job.work.sections.iter().any(|part| {
                    matches!(part.kind(), "Notes" | "Recap") && !part.body.trim().is_empty()
                })
        })
        .map(|job| &job.work)
        .collect::<Vec<_>>();
    history.sort_by_key(|work| std::cmp::Reverse(work.meeting.as_ref().map(|m| m.start)));
    history
}

pub(super) fn has_previous(root: &Path, event: &CalendarEvent) -> Result<bool> {
    let Some(series) = proactive::series_key(event) else {
        return Ok(false);
    };
    Ok(queues()?
        .get(root)
        .is_some_and(|queue| !prior_notes(&queue.jobs, &series, event.start).is_empty()))
}

pub(super) fn excerpt(text: &str, limit: usize) -> String {
    let content = without_urls(text);
    if content.chars().count() <= limit {
        return content;
    }
    // Running agendas may append the newest entries at either end.
    let head = content.chars().take(limit / 2).collect::<String>();
    let mut tail = content.chars().rev().take(limit / 2).collect::<Vec<_>>();
    tail.reverse();
    format!("{head}\n[…]\n{}", tail.into_iter().collect::<String>())
}

pub(super) async fn gather(root: &Path, job: &Job, local: Option<&String>) -> Result<String> {
    let meeting = job.work.meeting.as_ref().context("Meeting missing")?;
    let connected = proactive::Settings::load(root)?.connected_prep;
    let mut context = Vec::new();
    let mut candidates = Vec::new();
    if let Some(event) = meeting.event.as_deref() {
        ensure!(proactive::key(event) == meeting.key, "Invite changed");
        // Other applicants can share the same job title and calendar series.
        if super::interview::hiring(event)
            && let Some(brain) = &job.brain
            && super::prompts::meeting_prep(brain, event)?.interview
        {
            ensure!(
                proactive::route(brain)?.as_deref() == Some(root),
                "Brain pairing changed"
            );
            let mut reference = super::interview::reference(brain, event)?;
            let mut connected_notes = String::new();
            if connected && let Some(ids) = super::interview::Invite::parse(event) {
                use futures::FutureExt as _;
                let fetch = super::tools::interview_context(root, job, &ids).fuse();
                #[allow(
                    clippy::disallowed_methods,
                    reason = "a real 20 s cap on external interview sources; there is no executor here"
                )]
                let timeout = smol::Timer::after(std::time::Duration::from_secs(20)).fuse();
                futures::pin_mut!(fetch, timeout);
                futures::select! {
                    response=fetch=>if let Ok(text)=response {connected_notes=text;},
                    _=timeout=>{}
                }
            }
            if connected_notes.is_empty() {
                reference.push_str(
                    "\nNo connected interview plan retrieved. Use only the supplied materials.",
                );
            } else {
                reference.push_str(&connected_notes);
            }
            return Ok(reference);
        }
        if let Some(notes) = &event.notes {
            context.push(format!(
                "Calendar invite · {}\n{}",
                event.start,
                excerpt(notes, 2000)
            ));
            candidates.extend(sticky_links::find(notes).into_iter().map(|link| link.url));
        }
        candidates.extend(event.url.iter().cloned());
        if connected && let Some(invite) = integrations::lookup_invite(root, event, Some(job)).await
        {
            candidates.extend(invite.files.into_iter().map(|(_, url)| url));
        }
    }
    if let Some(series) = &job.work.series_key {
        let queues = queues()?;
        let queue = queues.get(root).context("Missing queue")?;
        let mut seen = HashSet::new();
        let mut total = 0;
        let history = prior_notes(&queue.jobs, series, meeting.start);
        if let Some(progress) = super::follow_through::continuity(&history) {
            context.push(progress);
        }
        for work in history {
            let Some(prior) = &work.meeting else { continue };
            for part in work.sections.iter().filter(|s| s.kind() == "Notes") {
                let text = part.body.trim();
                if text.is_empty() || !seen.insert(text) || total >= 7200 {
                    continue;
                }
                let sample = excerpt(text, (7200 - total).min(2400));
                total += sample.chars().count();
                context.push(format!(
                    "Meeting notes · {} · {}\n{}",
                    prior.start, part.title, sample
                ));
                candidates.extend(sticky_links::find(text).into_iter().map(|link| link.url));
            }
            if total >= 7200 {
                break;
            }
        }
    }
    if let Some(text) = local {
        context.push(excerpt(text, 7200));
    }
    if connected {
        if let Some(brain) = job.brain.as_ref() {
            ensure!(
                proactive::route(brain)?.as_deref() == Some(root),
                "Brain pairing changed"
            );
            let mut links = proactive::meeting_links(brain, &meeting.title)?;
            links.sort_by_key(|link| match link.name.as_deref() {
                Some("Meeting agenda") => 0,
                Some("Meeting transcript") => 2,
                _ => 1,
            });
            candidates.extend(links.into_iter().map(|link| link.url));
        }
        let mut seen = HashSet::new();
        for (server, id) in candidates
            .iter()
            .filter_map(|url| integrations::google_file(url))
            .filter(|file| seen.insert(file.clone()))
            .take(3)
        {
            if let Some(body) = integrations::prep_file(root, job, server, &id).await {
                context.push(format!(
                    "Linked file excerpt (partial)\n{}",
                    excerpt(&body, 3500)
                ));
            } else {
                context.push("Linked file unavailable. Do not claim to have read it.".into());
            }
        }
    }
    let mut references = Vec::new();
    for url in &candidates {
        if integrations::google_file(url).is_some() {
            continue;
        }
        let (site, label) = sticky_links::label(url, None);
        if site == sticky_links::Site::Web || label.contains("://") || references.contains(&label) {
            continue;
        }
        references.push(label.chars().take(120).collect::<String>());
        if references.len() >= 6 {
            break;
        }
    }
    if !references.is_empty() {
        context.push(format!(
            "Related links (names only, contents unavailable)\n{}",
            references.join("\n")
        ));
    }
    Ok(context.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notes_stay_in_their_own_series_and_only_precede_the_current_event() -> Result<()> {
        let now = chrono::Local::now();
        let mut job = Job::new("Prep".into(), None, None);
        job.work.status = Status::Ready;
        job.work.series_key = Some("same".into());
        let mut meeting = super::super::meeting::task_ref(&job.work);
        meeting.start = now - chrono::Duration::days(7);
        job.work.meeting = Some(meeting.clone());
        job.work.sections.push(crate::dot_work::Section {
            key: "live:notes:1".into(),
            body: "Open item".into(),
            ..Default::default()
        });
        let mut other = job.clone();
        other.work.series_key = Some("other".into());
        let mut later = job.clone();
        meeting.start = now;
        later.work.meeting = Some(meeting);
        let mut dismissed = job.clone();
        dismissed.dismissed = true;
        let jobs = [job, other, later, dismissed];
        assert_eq!(prior_notes(&jobs, "same", now).len(), 1);
        let url = "https://docs.google.com/document/d/example/edit?token=test";
        assert_eq!(
            integrations::google_file(url),
            Some((integrations::DRIVE, "example".into()))
        );
        assert!(
            integrations::google_file("https://docs.google.com.example.org/document/d/no")
                .is_none()
        );
        assert_eq!(without_urls(&format!("See [agenda]({url})")), "See agenda");
        assert_eq!(without_urls(&format!("[{url}]({url})")), "[link]");
        Ok(())
    }
}
