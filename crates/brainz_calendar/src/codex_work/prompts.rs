//! Per-user, per-workspace prompt files define both agent instructions and their triggers.
use anyhow::{Context as _, Result, bail};
use chrono::{Local, NaiveTime};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) const LEGACY_DIRECTORY: &str = "Agent Prompts";
const MAX_PROMPT_BYTES: u64 = 32 * 1024;

struct DefaultPrompt {
    filename: &'static str,
    frontmatter: &'static str,
    body: &'static str,
}

const DEFAULTS: &[DefaultPrompt] = &[
    DefaultPrompt {
        filename: "Meeting prep.md",
        frontmatter: "id: meeting-prep\ntrigger: meeting\nmatch: default\nenabled: true\nmanual: true",
        body: "Prepare a concise briefing for this meeting. Highlight the latest relevant decisions, open questions, and my next move. Cite Brain filenames when using supplied excerpts. Mark gaps instead of asking me for input.",
    },
    DefaultPrompt {
        filename: "Interview prep.md",
        frontmatter: "id: interview-prep\ntrigger: meeting\nmatch: title\ncontains: interview\nenabled: true\nmanual: true",
        body: "Prepare me for this interview. Summarize the candidate or interviewer context, role-specific topics, evidence from prior conversations, and thoughtful questions I can ask. Separate verified facts from suggested questions.",
    },
    DefaultPrompt {
        filename: "1-1 prep.md",
        frontmatter: "id: one-on-one-prep\ntrigger: meeting\nmatch: title\ncontains: 1:1, 1-1, one-on-one, one on one, one to one\nenabled: true\nmanual: true",
        body: "Prepare me for this one-on-one. Focus on the other person's current priorities, our open commitments, decisions since the last conversation, and useful questions. Keep sensitive feedback discreet and distinguish evidence from suggestions.",
    },
    DefaultPrompt {
        filename: "Follow-up.md",
        frontmatter: "id: follow-up\ntrigger: follow-up\nenabled: true\nmanual: true",
        body: "Draft the requested follow-up as a private, ready-to-review message. Keep it concise, use only supported details, and do not send or post it.",
    },
    DefaultPrompt {
        filename: "Question.md",
        frontmatter: "id: question\ntrigger: question\nmatch: default\nenabled: true\nmanual: true",
        body: "Answer directly and clearly. Use relevant Brain excerpts as evidence, cite source paths when supplied, and mark uncertainty.",
    },
    DefaultPrompt {
        filename: "Data question.md",
        frontmatter: "id: data-question\ntrigger: question\nmatch: keywords\ncontains: how many, what percent, percentage, average, median, total, count, trend, revenue, conversion, rate, metric, data, numbers, quantify\nenabled: true\nmanual: true",
        body: "Answer the data question with the exact values, definitions, time period, and source. Show the calculation or comparison when useful. Separate observed data from interpretation and call out missing or conflicting data.",
    },
    DefaultPrompt {
        filename: "Qualitative question.md",
        frontmatter: "id: qualitative-question\ntrigger: question\nmatch: keywords\ncontains: why, how do people, what do users think, feedback, theme, sentiment, experience, opinion, qualitative, interview, verbatim\nenabled: true\nmanual: true",
        body: "Answer the qualitative question using specific evidence and representative examples. Identify recurring themes and meaningful disagreement, preserve context, and distinguish what the source says from interpretation.",
    },
    DefaultPrompt {
        filename: "Research question.md",
        frontmatter: "id: research-question\ntrigger: live-research\nmatch: default\nenabled: true\nmanual: true",
        body: "Find the requested fact from the available connected sources. Lead with the answer and cite specific supporting records. Use only verified evidence.",
    },
    DefaultPrompt {
        filename: "Growth metrics.md",
        frontmatter: "id: growth-metrics\ntrigger: metrics\nenabled: true\nmanual: true",
        body: "Start with the team's metric definitions. Search Brain notes for growth metrics when permitted. Treat proposed metrics as provisional. Follow the approved report IDs, segments, time zones, denominators, exclusions and reporting cadence listed below. Use the fewest targeted read calls possible, favor a saved dashboard or sheet covering multiple metrics. Verify actual results for each metric before charting it. Separate usage, activation and paid outcomes. Compare complete periods at the same maturity, flag changes to tracking, and cite the report and as-of date under each chart. Lead with the decision and the largest reliable change. End with a short coverage note for any metric you could not verify and the source needed. Never infer a measure from a similarly named metric.\n\n## My definitions and saved reports\n\nAdd metric names, definitions and saved source IDs here. Keep credentials out of this file.",
    },
    DefaultPrompt {
        filename: "Promises.md",
        frontmatter: "id: promises\ntrigger: schedule\nschedule: daily 08:30\nsources: brain, connectors\nenabled: false\nmanual: true",
        body: "List what I promised other people that is still open: things I said I'd do, send or decide in meetings, email and chat from the last 14 days. For each: who it's for, what, when it's due, and where I said it. Put overdue and due-within-two-days first. Skip anything already done.",
    },
    DefaultPrompt {
        filename: "Waiting on.md",
        frontmatter: "id: waiting-on\ntrigger: schedule\nschedule: daily 10:30\nsources: brain, connectors\nenabled: false\nmanual: true",
        body: "Find threads where I asked someone for something and haven't had a reply in 3 or more working days. For each: who, what I asked, when, and a short, friendly nudge I could send. Only the ones that still matter; skip newsletters and automated mail.",
    },
    DefaultPrompt {
        filename: "Keep in touch.md",
        frontmatter: "id: keep-in-touch\ntrigger: schedule\nschedule: weekly tue 09:00\nsources: brain, connectors\nenabled: false\nmanual: true",
        body: "Find up to 5 people who matter to my work or life whom I haven't been in touch with for a while (customers, partners, advisers, friends in my notes). For each: who they are, when we last spoke and about what, and one natural reason to reach out now.",
    },
    DefaultPrompt {
        filename: "Week ahead.md",
        frontmatter: "id: week-ahead\ntrigger: schedule\nschedule: weekly mon 07:30\nsources: brain, calendar\nenabled: false\nmanual: true",
        body: "Look at my calendar for the week. Say how many hours are in meetings versus free, which days are overloaded, which meetings look skippable or could be shorter or async, and where to block 2-hour focus slots. Suggest; don't change anything.",
    },
    DefaultPrompt {
        filename: "Friday review.md",
        frontmatter: "id: friday-review\ntrigger: schedule\nschedule: weekly fri 15:30\nsources: brain, calendar, connectors\nenabled: false\nmanual: true",
        body: "Write my week in review: what got done and decided, what slipped, promises still open, who I'm waiting on, and the meetings and prep coming up next week. End with the three things that matter most next week.",
    },
    DefaultPrompt {
        filename: "Daily review.md",
        frontmatter: "id: daily-review\ntrigger: schedule\nschedule: daily 09:00\nenabled: false\nmanual: true",
        body: "Review recent Brain notes and summarize important updates, unresolved questions, and suggested next steps. Cite the source files and keep observations separate from recommendations.",
    },
];

#[cfg(test)]
pub(super) fn test_daily() -> Result<Prompt> {
    let dir = tempfile::tempdir()?;
    let brain = dir.path().join("brain");
    fs::create_dir(&brain)?;
    parse(&directory_in(&dir.path().join("data"), &brain)?.join("Daily review.md"))
}

#[derive(Clone)]
pub(crate) struct Prompt {
    pub id: String,
    pub trigger: String,
    pub match_rule: String,
    pub contains: Vec<String>,
    pub schedule: Option<String>,
    /// Where a scheduled prompt may look: `brain` notes, upcoming `calendar`
    /// events, and read-only use of `connectors` like email and chat.
    pub sources: Vec<String>,
    pub enabled: bool,
    pub manual: bool,
    pub body: String,
}

pub(crate) fn growth_update(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    (text.contains("growth metrics") || text.contains("growth kpi"))
        && text
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| {
                matches!(
                    word,
                    "update" | "report" | "pull" | "show" | "review" | "refresh" | "chart"
                )
            })
}

pub(crate) fn directory(brain: &Path) -> Result<PathBuf> {
    directory_in(paths::data_dir(), brain)
}

// Never import instructions or enabled schedules from a shared checkout.
fn directory_in(data: &Path, brain: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
    let brain = brain.canonicalize()?;
    let key = Sha256::digest(brain.as_os_str().as_encoded_bytes());
    let directory = data.join("agent-prompts").join(format!("{key:x}"));
    anyhow::ensure!(
        !directory.starts_with(&brain),
        "Prompt storage must be outside the Brain"
    );
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&directory)?;
    let canonical = directory.canonicalize()?;
    anyhow::ensure!(
        canonical
            == data
                .canonicalize()?
                .join("agent-prompts")
                .join(format!("{key:x}"))
            && !canonical.starts_with(&brain),
        "Prompt storage must be a private local folder"
    );
    for prompt in DEFAULTS {
        let path = directory.join(prompt.filename);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write as _;
                writeln!(
                    file,
                    "---\n{}\n---\n\n# {}\n\n{}",
                    prompt.frontmatter,
                    prompt.filename.trim_end_matches(".md"),
                    prompt.body
                )?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error).with_context(|| format!("Create {}", path.display())),
        }
    }
    Ok(directory)
}

fn parse(path: &Path) -> Result<Prompt> {
    let metadata = fs::symlink_metadata(path)?;
    anyhow::ensure!(
        metadata.is_file() && metadata.len() <= MAX_PROMPT_BYTES,
        "Prompt must be a regular Markdown file under 32 KB: {}",
        path.display()
    );
    let text = fs::read_to_string(path)?;
    let mut lines = text.lines();
    anyhow::ensure!(
        lines.next() == Some("---"),
        "Prompt needs YAML-style front matter: {}",
        path.display()
    );
    let mut fields = std::collections::HashMap::new();
    let mut body = String::new();
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            fields.insert(key.trim(), value.trim());
        }
    }
    anyhow::ensure!(
        closed,
        "Prompt front matter is not closed: {}",
        path.display()
    );
    body.push_str(lines.collect::<Vec<_>>().join("\n").trim());
    Ok(Prompt {
        id: fields
            .get("id")
            .context("Prompt is missing id")?
            .to_string(),
        trigger: fields
            .get("trigger")
            .context("Prompt is missing trigger")?
            .to_string(),
        match_rule: fields
            .get("match")
            .copied()
            .unwrap_or("default")
            .to_string(),
        contains: fields
            .get("contains")
            .map(|items| {
                items
                    .split(',')
                    .map(|item| item.trim().to_lowercase())
                    .filter(|item| !item.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        schedule: fields.get("schedule").map(|value| value.to_string()),
        sources: fields
            .get("sources")
            .map(|items| {
                items
                    .split(',')
                    .map(|item| item.trim().to_lowercase())
                    .filter(|item| !item.is_empty())
                    .collect()
            })
            .unwrap_or_else(|| vec!["brain".to_owned()]),
        enabled: fields.get("enabled").is_some_and(|value| *value == "true"),
        manual: fields.get("manual").is_some_and(|value| *value == "true"),
        body,
    })
}

pub(crate) fn all(brain: &Path) -> Result<Vec<Prompt>> {
    read_prompts(&directory(brain)?)
}

fn read_prompts(directory: &Path) -> Result<Vec<Prompt>> {
    let mut prompts = Vec::new();
    for path in fs::read_dir(directory)?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
    {
        match parse(&path) {
            Ok(prompt) => prompts.push(prompt),
            Err(error) => log::warn!(
                "brainz: skipping invalid agent prompt {}: {error:#}",
                path.display()
            ),
        }
    }
    prompts.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(prompts)
}

pub(crate) fn load(brain: &Path, id: &str) -> Result<String> {
    all(brain)?
        .into_iter()
        .find(|prompt| prompt.enabled && prompt.id == id)
        .map(|prompt| prompt.body)
        .with_context(|| format!("No prompt with id `{id}`"))
}

pub(crate) fn by_trigger(brain: &Path, trigger: &str) -> Result<String> {
    all(brain)?
        .into_iter()
        .find(|prompt| {
            prompt.enabled && prompt.trigger == trigger && prompt.match_rule == "default"
        })
        .map(|prompt| prompt.body)
        .with_context(|| format!("No enabled `{trigger}` prompt"))
}

fn matches(prompt: &Prompt, text: &str) -> bool {
    let text = text.to_lowercase();
    match prompt.match_rule.as_str() {
        "default" => prompt.contains.is_empty(),
        "title" | "keywords" => prompt.contains.iter().any(|term| text.contains(term)),
        _ => false,
    }
}

pub(crate) const RESUME: &str = "Unless explicitly asked for more detail, use at most 120 words excluding sources. \
    Open with one sentence naming the decision, blocker or question that needs my attention today. \
    Skip calendar details, introductions, generic advice and closing summaries. \
    When prior notes clearly match, use ## Where we left off only for a decision or open commitment that matters today. \
    Include its owner and date only when known. Never infer completion or carry over unrelated work. \
    Prefer one Markdown pipe table for related items, most important first. Use 2–3 columns, a matching separator row and up to 4 rows. \
    Use short phrases in cells and headings like Topic | What changed | Ask. State each fact once. \
    Omit empty sections. Keep headings next to their content and bullets and table rows together without blank lines. \
    Collect cited filenames or links under a single final ## Sources heading.";

pub(crate) struct MeetingPrompt {
    pub instruction: String,
    pub interview: bool,
}

pub(crate) fn meeting_prep(brain: &Path, event: &crate::CalendarEvent) -> Result<MeetingPrompt> {
    select_meeting(&all(brain)?, event)
}

fn select_meeting(prompts: &[Prompt], event: &crate::CalendarEvent) -> Result<MeetingPrompt> {
    let hiring = super::interview::hiring(event);
    let eligible = |prompt: &&Prompt| prompt.enabled && prompt.trigger == "meeting";
    let selected = prompts
        .iter()
        .filter(eligible)
        .find(|p| {
            hiring
                && p.id == "interview-prep"
                && p.match_rule == "title"
                && (p.contains == ["interview"] || matches(p, &event.title))
        })
        .or_else(|| {
            prompts.iter().filter(eligible).find(|p| {
                p.match_rule != "default" && p.id != "interview-prep" && matches(p, &event.title)
            })
        })
        .or_else(|| {
            prompts
                .iter()
                .filter(eligible)
                .find(|p| p.match_rule == "default")
        })
        .context("No enabled meeting prompt")?;
    let interview = selected.id == "interview-prep" && hiring;
    let guidance = if interview {
        super::interview::GUIDE
    } else {
        RESUME
    };
    Ok(MeetingPrompt {
        instruction: format!("{}\n\n{guidance}", selected.body),
        interview,
    })
}

/// Return (prompt body, actual request), supporting explicit `/prompt-id request` calls.
pub(crate) fn question(brain: &Path, request: &str) -> Result<(String, String)> {
    let prompts = all(brain)?;
    if let Some((command, rest)) = request.trim().split_once(char::is_whitespace) {
        if let Some(id) = command.strip_prefix('/')
            && let Some(prompt) = prompts
                .iter()
                .find(|prompt| prompt.id == id && prompt.enabled && prompt.manual)
        {
            return Ok((prompt.body.clone(), rest.trim().to_owned()));
        }
    }
    let selected = prompts
        .iter()
        .find(|prompt| {
            prompt.enabled
                && prompt.trigger == "question"
                && prompt.match_rule == "keywords"
                && matches(prompt, request)
        })
        .or_else(|| {
            prompts.iter().find(|prompt| {
                prompt.enabled && prompt.trigger == "question" && prompt.match_rule == "default"
            })
        })
        .context("No enabled question prompt")?;
    Ok((selected.body.clone(), request.trim().to_owned()))
}

pub(crate) fn research_question(brain: &Path, question: &str) -> Result<String> {
    let prompts = all(brain)?;
    prompts
        .iter()
        .find(|prompt| {
            prompt.enabled
                && prompt.trigger == "question"
                && prompt.match_rule == "keywords"
                && matches(prompt, question)
        })
        .or_else(|| {
            prompts.iter().find(|prompt| {
                prompt.enabled && prompt.trigger == "live-research" && matches(prompt, question)
            })
        })
        .map(|prompt| prompt.body.clone())
        .context("No enabled live research prompt")
}

pub(crate) fn scheduled(brain: &Path) -> Result<Vec<Prompt>> {
    Ok(all(brain)?
        .into_iter()
        .filter(|prompt| {
            prompt.enabled && prompt.trigger == "schedule" && prompt.schedule.is_some()
        })
        .collect())
}

/// Whether a `daily HH:MM` or `weekly <day> HH:MM` schedule has come
/// round today. Each prompt runs at most once a day, tracked by the caller.
pub(crate) fn schedule_due(schedule: &str, now: chrono::DateTime<Local>) -> Result<bool> {
    use chrono::Datelike as _;
    let time = if let Some(time) = schedule.strip_prefix("daily ") {
        time
    } else if let Some(rest) = schedule.strip_prefix("weekly ") {
        let (day, time) = rest
            .split_once(' ')
            .with_context(|| format!("Unsupported schedule `{schedule}`"))?;
        let day: chrono::Weekday = day
            .parse()
            .map_err(|_| anyhow::anyhow!("Unknown day `{day}` in `{schedule}`"))?;
        if now.weekday() != day {
            return Ok(false);
        }
        time
    } else {
        bail!("Unsupported schedule `{schedule}`; use `daily HH:MM` or `weekly fri HH:MM`")
    };
    let time = NaiveTime::parse_from_str(time, "%H:%M")?;
    Ok(now.time() >= time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekly_schedules_run_only_on_their_day() -> Result<()> {
        use chrono::TimeZone as _;
        // 2026-12-25 is a Friday.
        let friday = Local.with_ymd_and_hms(2026, 12, 25, 16, 0, 0).unwrap();
        let thursday = Local.with_ymd_and_hms(2026, 12, 24, 16, 0, 0).unwrap();
        assert!(schedule_due("weekly fri 15:30", friday)?);
        assert!(!schedule_due("weekly fri 15:30", thursday)?);
        assert!(!schedule_due("weekly fri 17:00", friday)?);
        assert!(schedule_due("daily 08:30", thursday)?);
        assert!(schedule_due("weekly someday 08:30", friday).is_err());
        Ok(())
    }

    #[test]
    fn edits_and_schedules_belong_to_one_local_user_and_workspace() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let brain = temp.path().join("team");
        let other = temp.path().join("other");
        let alice = temp.path().join("alice");
        let bob = temp.path().join("bob");
        fs::create_dir(&brain)?;
        fs::create_dir(&other)?;
        let dir = directory_in(&alice, &brain)?;
        assert_eq!(fs::read_dir(&brain)?.count(), 0);
        let legacy = brain.join(LEGACY_DIRECTORY);
        fs::create_dir(&legacy)?;
        let schedule =
            "---\nid: team\ntrigger: schedule\nschedule: daily 09:00\nenabled: true\n---\nshared";
        fs::write(legacy.join("Team.md"), schedule)?;
        std::os::unix::fs::symlink(legacy.join("Team.md"), dir.join("Linked.md"))?;
        let initial = read_prompts(&dir)?;
        assert_eq!(initial.len(), DEFAULTS.len());
        assert!(!initial.iter().any(|p| p.enabled && p.trigger == "schedule"));
        let daily = dir.join("Daily review.md");
        fs::write(&daily, schedule.replace("shared", "mine"))?;
        assert!(
            read_prompts(&directory_in(&alice, &brain)?)?
                .iter()
                .any(|p| p.enabled && p.body == "mine")
        );
        for folder in [directory_in(&bob, &brain)?, directory_in(&alice, &other)?] {
            assert!(
                !read_prompts(&folder)?
                    .iter()
                    .any(|p| p.enabled && p.trigger == "schedule")
            );
        }
        assert_eq!(fs::read_to_string(legacy.join("Team.md"))?, schedule);
        fs::remove_file(daily)?;
        assert!(
            !read_prompts(&directory_in(&alice, &brain)?)?
                .iter()
                .any(|p| p.enabled && p.trigger == "schedule")
        );
        Ok(())
    }
}

#[test]
fn interview_prompts_use_invite_evidence_and_respect_preferences() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let brain = dir.path().join("team");
    fs::create_dir(&brain)?;
    let mut prompts = read_prompts(&directory_in(&dir.path().join("data"), &brain)?)?;
    let now = Local::now();
    let mut event = crate::CalendarEvent {
        id: "sample".into(),
        title: "Intro".into(),
        start: now,
        end: now + chrono::Duration::minutes(45),
        all_day: false,
        skip_auto_prep: false,
        calendar: "Work".into(),
        attendees: 2,
        has_other_attendees: Some(true),
        location: None,
        color: None,
        external_uid: None,
        url: None,
        notes: None,
        attendee_names: vec![],
        organizer: None,
        attendee_emails: vec![],
        guest_names: vec![],
        self_email: None,
    };
    for title in ["Release review", "1:1 with Jo"] {
        event.title = title.into();
        let prep = select_meeting(&prompts, &event)?;
        assert!(!prep.interview && prep.instruction.ends_with(RESUME));
        assert!(prep.instruction.contains("120 words") && prep.instruction.contains("pipe table"));
    }
    for title in [
        "Interview Alex Sample - Senior Product Manager, Growth",
        "Phone screen · PM",
        "Hiring Manager Screen",
        "Technical screen",
        "Candidate panel",
    ] {
        event.title = title.into();
        assert!(select_meeting(&prompts, &event)?.interview, "{title}");
    }
    for title in [
        "Interviewer training",
        "Interview prep",
        "Candidate debrief",
        "Interview feedback",
        "User interview: onboarding",
        "Customer interview",
        "Growth hiring sync",
        "Design panel",
        "Intro",
        "Review interview notes",
    ] {
        event.title = title.into();
        assert!(!select_meeting(&prompts, &event)?.interview, "{title}");
    }
    event.title = "Conversation with Alex".into();
    event.notes = Some("Interview type: Hiring Manager Interview".into());
    assert!(select_meeting(&prompts, &event)?.interview);
    event.notes = Some(
        "https://app4.greenhouse.io/guides/123/people/456/interview?application_id=789".into(),
    );
    assert!(select_meeting(&prompts, &event)?.interview);
    assert!(super::interview::Invite::parse(&event).is_some());
    assert!(!super::interview::reference(&brain, &event)?.contains("application_id"));
    event.notes = None;
    event.attendee_emails = vec!["schedule@notgreenhouse.io".into()];
    assert!(!select_meeting(&prompts, &event)?.interview);
    event.attendee_emails = vec!["schedule@team.greenhouse.io".into()];
    let interview = prompts
        .iter_mut()
        .find(|p| p.id == "interview-prep")
        .context("prompt")?;
    interview.body = "My custom interview questions".into();
    let selected = select_meeting(&prompts, &event)?;
    assert!(
        selected.interview
            && selected
                .instruction
                .contains("My custom interview questions")
    );
    prompts
        .iter_mut()
        .find(|p| p.id == "interview-prep")
        .context("prompt")?
        .enabled = false;
    assert!(!select_meeting(&prompts, &event)?.interview);
    Ok(())
}
