use super::{
    Job, Status,
    commitments::{self, normalized},
    ownership::Category,
    proactive,
};
use crate::dot_work::{Section, Work};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Handoff {
    pub owner: String,
    pub task: String,
    pub quote: String,
    pub delivered: bool,
    pub received: bool,
}

pub(super) fn handoff(
    line: &str,
    evidence: &str,
    items: &mut Vec<Handoff>,
    output: &mut Vec<String>,
) -> bool {
    let (delivered, rest) = if let Some(rest) = line.strip_prefix("- Waiting on ") {
        (false, rest)
    } else if let Some(rest) = line.strip_prefix("- Delivered by ") {
        (true, rest)
    } else {
        return false;
    };
    let Some((owner, rest)) = rest.split_once(": ") else {
        return true;
    };
    let Some((task, quote)) = rest.split_once(" | ") else {
        return true;
    };
    let quote = quote.trim_matches(['"', '“', '”']);
    let name = normalized(owner);
    let speech = normalized(quote);
    let first_person = if delivered {
        [
            "i sent ",
            "i shared ",
            "i just sent ",
            "i ve sent ",
            "i emailed ",
            "i delivered ",
            "i uploaded ",
        ]
        .iter()
        .any(|prefix| speech.starts_with(prefix))
    } else {
        ["i ll ", "i will ", "i can commit to "]
            .iter()
            .any(|prefix| speech.starts_with(prefix))
    };
    let prefix = format!("**{owner} · ");
    if items.len() >= 2
        || !(2..=64).contains(&owner.len())
        || name.is_empty()
        || matches!(
            name.as_str(),
            "me" | "you" | "call" | "unknown" | "system" | "guest" | "other" | "speaker"
        )
        || name.starts_with("speaker ")
        || name.starts_with("call ")
        || !owner
            .chars()
            .all(|c| c.is_alphabetic() || " -’'.".contains(c))
        || !(8..=180).contains(&task.len())
        || quote.len() > 400
        || speech.split_whitespace().count() < 4
        || task.contains(['?', '|', '<', '>'])
        || task.contains("://")
        || commitments::setup(quote)
        || !first_person
        || !speech
            .split_whitespace()
            .any(|word| matches!(word, "you" | "your"))
        || object_terms(task)
            .intersection(&object_terms(quote))
            .count()
            < 2
        || items
            .iter()
            .any(|item| item.owner == owner && normalized(&item.task) == normalized(task))
        || !evidence
            .split_once("\n\nTranscript\n")
            .is_some_and(|(_, text)| {
                text.lines().any(|line| {
                    line.strip_prefix(&prefix)
                        .and_then(|line| line.split_once("**"))
                        .is_some_and(|(_, line)| normalized(line).contains(&speech))
                })
            })
    {
        return true;
    }
    items.push(Handoff {
        owner: owner.into(),
        task: task.into(),
        quote: quote.into(),
        delivered,
        received: false,
    });
    output.push(
        line.split_once(" | ")
            .map_or(line, |(label, _)| label)
            .to_owned(),
    );
    true
}

fn object_terms(task: &str) -> HashSet<String> {
    proactive::terms(task)
        .into_iter()
        .filter(|term| {
            !matches!(
                term.as_str(),
                "will"
                    | "you"
                    | "your"
                    | "send"
                    | "sent"
                    | "shared"
                    | "share"
                    | "file"
                    | "draft"
                    | "prepare"
                    | "write"
                    | "tomorrow"
                    | "after"
                    | "today"
                    | "this"
                    | "that"
                    | "from"
                    | "delivered"
                    | "email"
                    | "please"
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Review {
    Used,
    Saved15,
    Saved30,
    Skip,
}
impl Review {
    pub fn accepted(self) -> bool {
        self != Self::Skip
    }
    fn minutes(self) -> usize {
        match self {
            Self::Saved15 => 15,
            Self::Saved30 => 30,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Draft {
    pub autonomous: bool,
    pub created: DateTime<Utc>,
    pub reviewed_at: Option<DateTime<Utc>>,
    pub review: Option<Review>,
    pub original: String,
    pub sources: Vec<String>,
}
impl Draft {
    pub(super) fn new(job: &Job, body: &str) -> Self {
        let created = Utc::now();
        let mut sources = job
            .tools
            .history
            .iter()
            .filter_map(|record| record["call"]["server"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        sources.sort();
        sources.dedup();
        Self {
            autonomous: job.autonomous,
            created,
            reviewed_at: None,
            review: None,
            original: proactive::digest(body),
            sources,
        }
    }
}

fn checked(part: &Section, task: &str) -> bool {
    let marker = format!("me: {task}");
    part.body.lines().any(|line| {
        line.trim()
            .strip_prefix("- [x] ")
            .or_else(|| line.trim().strip_prefix("- [X] "))
            == Some(&marker)
    })
}

pub(super) fn track_completion(part: &mut Section, now: DateTime<Utc>) {
    if part.commitments.is_empty() {
        return;
    }
    part.resolutions = part
        .commitments
        .iter()
        .filter(|(task, _)| checked(part, task))
        .map(|(task, _)| {
            let key = commitments::key(task);
            let time = part
                .resolutions
                .iter()
                .find(|(id, _)| id == &key)
                .map_or(now, |(_, time)| *time);
            (key, time)
        })
        .collect();
}

pub(super) fn continuity(history: &[&Work]) -> Option<String> {
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for work in history.iter().take(6) {
        let Some(meeting) = &work.meeting else {
            continue;
        };
        for part in work
            .sections
            .iter()
            .rev()
            .filter(|part| part.kind() == "Recap")
        {
            let day = meeting.start.date_naive();
            for (task, _) in &part.commitments {
                let state = if checked(part, task) {
                    "Checked off"
                } else if !part.done
                    && part
                        .body
                        .lines()
                        .any(|line| line.trim() == format!("- [ ] me: {task}"))
                {
                    "Previously open, verify current status"
                } else {
                    continue;
                };
                if seen.insert(commitments::key(task)) {
                    entries.push(format!("{day} · {state} · {task}"));
                }
            }
            for item in &part.handoffs {
                let state = if item.received {
                    "Marked received"
                } else if item.delivered {
                    "Reported delivered"
                } else if !part.done {
                    "Waiting, check for a later reply"
                } else {
                    continue;
                };
                if seen.insert(format!("{}-{}", item.owner, commitments::key(&item.task))) {
                    entries.push(format!("{day} · {state} · {} · {}", item.owner, item.task));
                }
            }
        }
    }
    (!entries.is_empty()).then(|| {
        format!(
            "Prior commitments in this calendar series\n{}",
            entries.into_iter().take(10).collect::<Vec<_>>().join("\n")
        )
    })
}

pub(crate) struct Waiting<'a> {
    pub work: &'a Work,
    pub section: &'a Section,
    pub item: &'a Handoff,
    pub reply: Option<&'a str>,
}

fn delivery<'a>(works: &[&'a Work], work: &Work, item: &Handoff) -> Option<&'a str> {
    let series = work.series_key.as_ref()?;
    let start = work.meeting.as_ref()?.start;
    let terms = object_terms(&item.task);
    works
        .iter()
        .filter(|later| {
            later.status == Status::Ready
                && later.series_key.as_ref() == Some(series)
                && later
                    .meeting
                    .as_ref()
                    .is_some_and(|meeting| meeting.start > start)
        })
        .flat_map(|later| &later.sections)
        .flat_map(|part| &part.handoffs)
        .find(|candidate| {
            candidate.delivered
                && candidate.owner == item.owner
                && terms.len() >= 2
                && terms.is_subset(&object_terms(&candidate.task))
        })
        .map(|candidate| candidate.quote.as_str())
}

#[derive(Default)]
pub(crate) struct Overview<'a> {
    pub ready: Vec<(&'a Work, &'a Section)>,
    pub waiting: Vec<Waiting<'a>>,
    pub drafts: usize,
    pub autonomous: usize,
    pub accepted: usize,
    pub reviewed: usize,
    pub minutes: usize,
    pub resolution_hours: Vec<i64>,
    pub revenue: usize,
    pub validated: usize,
    pub workflow: Option<String>,
}

fn report_topic(text: &str) -> Option<String> {
    let lower = normalized(text);
    if !lower.split_whitespace().any(|word| {
        matches!(
            word,
            "analyze"
                | "analysis"
                | "report"
                | "metrics"
                | "digest"
                | "summary"
                | "compare"
                | "investigate"
                | "summarize"
        )
    }) {
        return None;
    }
    let mut terms = object_terms(&lower)
        .into_iter()
        .filter(|word| {
            !matches!(
                word.as_str(),
                "analyze"
                    | "analysis"
                    | "report"
                    | "metrics"
                    | "digest"
                    | "summary"
                    | "compare"
                    | "investigate"
                    | "summarize"
                    | "last"
                    | "week"
                    | "month"
                    | "weekly"
                    | "latest"
                    | "show"
                    | "make"
                    | "give"
                    | "run"
                    | "create"
                    | "pull"
                    | "due"
                    | "private"
            ) && word.chars().all(char::is_alphabetic)
                && word.len() <= 30
        })
        .collect::<Vec<_>>();
    terms.sort();
    (2..=6).contains(&terms.len()).then(|| terms.join(" "))
}

pub(crate) fn overview<'a>(works: &[&'a Work], now: DateTime<Utc>) -> Overview<'a> {
    let mut result = Overview::default();
    let mut topics: HashMap<String, HashSet<_>> = HashMap::new();
    let mut waiting = HashSet::new();
    let since = now - Duration::days(30);
    for &work in works.iter().filter(|work| work.status == Status::Ready) {
        if work.meeting.is_none()
            && work.prep_key.is_none()
            && work.updated_at >= since
            && let Some(topic) = report_topic(&work.title)
        {
            topics.entry(topic).or_default().insert(work.id);
        }
        for part in &work.sections {
            if let Some(draft) = &part.draft
                && draft.created >= since
            {
                result.drafts += 1;
                result.autonomous += usize::from(draft.autonomous);
                if let Some(review) = draft.review {
                    result.reviewed += 1;
                    result.minutes += review.minutes();
                    if review.accepted() {
                        result.accepted += 1;
                    }
                } else if !part.done && draft.created >= now - Duration::days(7) {
                    result.ready.push((work, part));
                }
            }
            if let Some(watch) = part.watch.as_deref() {
                for finding in watch
                    .findings
                    .iter()
                    .filter(|finding| finding.category == Category::Revenue)
                {
                    result.revenue += 1;
                    result.validated += usize::from(watch.outcome(finding) == Some(true));
                }
            }
            if part.kind() != "Recap"
                || !work
                    .meeting
                    .as_ref()
                    .is_some_and(|meeting| meeting.start.to_utc() >= since)
            {
                continue;
            }
            if let Some(meeting) = &work.meeting {
                let start = meeting.start.to_utc();
                result.resolution_hours.extend(
                    part.resolutions
                        .iter()
                        .filter(|(_, at)| *at >= start && *at <= now)
                        .map(|(_, at)| (*at - start).num_hours()),
                );
            }
            for (task, _) in &part.commitments {
                if let Some(topic) = report_topic(task) {
                    topics.entry(topic).or_default().insert(work.id);
                }
            }
            for item in part
                .handoffs
                .iter()
                .filter(|item| !item.delivered && !item.received && !part.done)
            {
                if waiting.insert((
                    work.series_key
                        .clone()
                        .unwrap_or_else(|| work.id.to_string()),
                    &item.owner,
                    commitments::key(&item.task),
                )) {
                    result.waiting.push(Waiting {
                        work,
                        section: part,
                        item,
                        reply: delivery(works, work, item),
                    });
                }
            }
        }
    }
    result.workflow = topics
        .into_iter()
        .filter(|(_, ids)| ids.len() >= 3)
        .max_by_key(|(topic, ids)| (ids.len(), topic.clone()))
        .map(|(topic, _)| topic);
    result.resolution_hours.sort_unstable();
    result
        .ready
        .sort_by_key(|(_, part)| std::cmp::Reverse(part.draft.as_ref().map(|draft| draft.created)));
    result.waiting.sort_by_key(|entry| {
        (
            entry.reply.is_none(),
            entry.work.meeting.as_ref().map(|meeting| meeting.start),
        )
    });
    result
}

pub(super) fn weekly(topic: &str) -> super::prompts::Prompt {
    super::prompts::Prompt {
        id: format!("recurring-report-{}", proactive::digest(topic)),
        trigger: "schedule".into(),
        match_rule: "keywords".into(),
        contains: topic.split_whitespace().map(str::to_owned).collect(),
        schedule: Some("weekly fri 15:00".into()),
        sources: vec!["brain".into()],
        enabled: true,
        manual: false,
        body: format!(
            "Weekly report on {topic}. Summarize only verified changes over the last seven days. Compare compatible periods, identify decisions and one next step, cite dated evidence. Mark missing information. Never invent metrics or assign work."
        ),
    }
}

pub(super) fn investigation(job: &Job) -> bool {
    commitments::is_draft(job) && job.work.title.starts_with("Analysis · ")
}

fn allowed_tool(call: &serde_json::Value) -> bool {
    matches!(
        call["tool"].as_str(),
        Some(
            "getJiraIssue"
                | "searchJiraIssuesUsingJql"
                | "get_issue"
                | "get_pull_request"
                | "search_email"
                | "read_email"
                | "slack_search_messages"
                | "search_drive"
                | "read_document"
                | "read_sheet"
                | "Get_Report"
                | "get_report"
                | "get_dashboard"
                | "get_looks"
                | "get_dashboards"
                | "run_look"
                | "query_segmentation"
                | "Get_Metric"
                | "Get_Experiment"
                | "opportunity_summary"
                | "case_summary"
        )
    )
}

pub(super) async fn investigation_catalog(
    root: &std::path::Path,
    job: &mut Job,
) -> anyhow::Result<Vec<serde_json::Value>> {
    let settings = proactive::Settings::load(root)?;
    if !settings.followups || !settings.connected_followups || job.tools.history.len() >= 3 {
        anyhow::ensure!(job.tools.approved.is_none(), "Research disabled");
        return Ok(Vec::new());
    }
    let grants = super::grants::Grants::load_for(root, job.provider)?;
    if let Some(call) = job.tools.approved.as_ref() {
        anyhow::ensure!(
            job.tools.research && allowed_tool(call),
            "Research permission changed"
        );
    }
    let mut catalog = super::tools::discover(root, job).await?;
    if job.tools.history.len() >= 3 {
        return Ok(Vec::new());
    }
    catalog.retain(|entry| {
        let probe =
            serde_json::json!({"server":entry["server"],"tool":entry["tool"],"arguments":{}});
        allowed_tool(&probe) && grants.automatic(&probe, std::slice::from_ref(entry))
    });
    Ok(catalog)
}

pub(super) fn learning(
    works: &[Work],
    pattern: &str,
    now: DateTime<Utc>,
    reset: i64,
) -> (usize, usize) {
    let mut edits = 0;
    let mut skips = 0;
    for part in works
        .iter()
        .flat_map(|work| &work.sections)
        .filter(|part| part.feedback_pattern.as_deref() == Some(pattern))
    {
        if let Some(draft) = &part.draft
            && draft.created > now - Duration::days(30)
            && draft.created.timestamp() > reset
        {
            if draft.review == Some(Review::Skip) {
                skips += 1;
            } else if draft.original != proactive::digest(&part.body) {
                edits += 1;
            }
        }
    }
    (skips, edits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dot_work::MeetingRef;
    use anyhow::{Context as _, Result};
    use chrono::Local;
    use uuid::Uuid;

    fn meeting(day: i64, body: &str) -> Work {
        let mut work = Job::new("Export pilot".into(), None, None).work;
        work.status = Status::Ready;
        work.series_key = Some("pilot-123".into());
        work.meeting = Some(MeetingRef {
            event: None,
            key: work.id.to_string(),
            title: "Pilot".into(),
            calendar: String::new(),
            start: Local::now() - Duration::days(day),
            capture: Some(Uuid::new_v4()),
            duration_seconds: Some(900),
        });
        let mut recap = Section {
            key: format!("live:recap:{}", work.id),
            body: format!("## Action items\n{body}"),
            at: Some(Utc::now()),
            ..Default::default()
        };
        commitments::review(
            &mut recap,
            "Recording notes\n\nTranscript\n**Rosa · 00:02** I'll send you the export checklist.\n**Call · 00:04** I'll send you the pricing memo.\n**Rosa · 00:05** I sent you the export checklist.\n**Me · 00:07** I'll investigate the export conversion decline.",
        );
        work.sections.push(recap);
        work
    }

    const PROMISE: &str =
        "- Waiting on Rosa: Export checklist | I'll send you the export checklist";
    const TASK: &str = "- [ ] me: Investigate the export conversion decline | I'll investigate the export conversion decline";
    #[test]
    fn handoffs_need_a_named_quote_and_the_same_series() -> Result<()> {
        let first = meeting(
            5,
            &format!(
                "{PROMISE}\n- Waiting on Call: Pricing memo | I'll send you the pricing memo\n- Waiting on Eli: Export checklist | I'll send you the export checklist"
            ),
        );
        let mut next = meeting(
            1,
            "- Delivered by Rosa: Export checklist | I sent you the export checklist",
        );
        let now = Utc::now();
        let view = overview(&[&first, &next], now);
        assert_eq!(view.waiting.len(), 1);
        assert_eq!(
            view.waiting.first().context("promise")?.reply,
            Some("I sent you the export checklist")
        );
        assert!(view.ready.is_empty());
        let context = continuity(&[&next, &first]).context("context")?;
        assert!(context.contains("Reported delivered") && !context.contains("Waiting,"));
        next.series_key = Some("unrelated".into());
        assert!(
            overview(&[&first, &next], now)
                .waiting
                .first()
                .context("waiting")?
                .reply
                .is_none()
        );
        Ok(())
    }

    #[test]
    fn completion_is_explicit_and_reopening_removes_credit() -> Result<()> {
        let mut work = meeting(1, TASK);
        let now = Utc::now();
        let recap = work.sections.first_mut().context("recap")?;
        assert_eq!(recap.commitments.len(), 1);
        recap.body = recap.body.replace("[ ]", "[x]");
        track_completion(recap, now - Duration::hours(2));
        track_completion(recap, now);
        let saved: Work = serde_json::from_str(&serde_json::to_string(&work)?)?;
        assert_eq!(overview(&[&saved], now).resolution_hours, vec![22]);
        assert!(
            continuity(&[&saved])
                .context("context")?
                .contains("Checked off")
        );
        let recap = work.sections.first_mut().context("recap")?;
        recap.body = recap.body.replace("[x]", "[ ]");
        track_completion(recap, now);
        assert!(overview(&[&work], now).resolution_hours.is_empty());
        Ok(())
    }

    #[test]
    fn weekly_reports_require_three_distinct_recent_requests() -> Result<()> {
        let one = meeting(1, TASK);
        let two = meeting(2, TASK);
        let three = meeting(3, TASK);
        let old = meeting(40, TASK);
        let now = Utc::now();
        assert!(overview(&[&one, &one, &two, &old], now).workflow.is_none());
        let topic = overview(&[&one, &two, &three], now)
            .workflow
            .context("topic")?;
        let prompt = weekly(&topic);
        assert_eq!(prompt.sources, ["brain"]);
        assert_eq!(prompt.schedule.as_deref(), Some("weekly fri 15:00"));
        assert!(topic.contains("export") && topic.contains("conversion"));
        Ok(())
    }

    #[test]
    fn analysis_requires_permission_and_learns_from_skips_and_revisions() -> Result<()> {
        let mut work = meeting(0, TASK);
        let mut settings = proactive::Settings::default();
        settings.followups = true;
        let choose = |work: &Work| {
            proactive::reviewed_draft(
                std::slice::from_ref(work),
                &settings,
                &HashSet::new(),
                Local::now(),
            )
        };
        let (mut job, auto) = choose(&work).context("analysis")?;
        assert!(auto && investigation(&job) && !job.actions());
        let dir = tempfile::tempdir()?;
        assert!(smol::block_on(investigation_catalog(dir.path(), &mut job))?.is_empty());
        job.tools.approved = Some(serde_json::json!({"tool":"getJiraIssue"}));
        assert!(smol::block_on(investigation_catalog(dir.path(), &mut job)).is_err());
        assert!(!allowed_tool(
            &serde_json::json!({"tool":"createJiraIssue"})
        ));
        let Some(proactive::Origin::FollowUp(_, pattern)) = &job.automatic else {
            anyhow::bail!("missing category")
        };
        let mut draft = Draft::new(&job, "original");
        let part = |draft: Draft| Section {
            draft: Some(draft),
            body: "revised".into(),
            feedback_pattern: Some(pattern.clone()),
            ..Default::default()
        };
        work.sections.push(part(draft.clone()));
        work.sections.push(part(draft.clone()));
        assert!(choose(&work).is_some_and(|(_, auto)| !auto));
        draft.review = Some(Review::Skip);
        work.sections.push(part(draft.clone()));
        work.sections.push(part(draft.clone()));
        assert!(choose(&work).is_none());
        assert_eq!(
            learning(
                std::slice::from_ref(&work),
                pattern,
                Utc::now(),
                Utc::now().timestamp()
            ),
            (0, 0)
        );
        draft.review = Some(Review::Saved30);
        work.sections.push(part(draft));
        let summary = overview(&[&work], Utc::now());
        assert_eq!(
            (
                summary.drafts,
                summary.autonomous,
                summary.reviewed,
                summary.accepted,
                summary.minutes
            ),
            (5, 5, 3, 1, 30)
        );
        Ok(())
    }
}
