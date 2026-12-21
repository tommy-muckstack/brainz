pub(crate) mod notification;
use super::{Job, Status, Usage, commit, grants::Grants, proactive, queues, tools, with_job};
use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Duration, Local, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const PRODUCT: &str = "This is read-only product research. Start from the decision and target segment. When the user names a source, check it with the available read tools before reporting missing evidence. Distinguish an unavailable connector from a search that returned no relevant records. For Mixpanel, use the exact tool names in the catalog. Get business context first if available. Verify the production project and surface, search for saved reports by subject when IDs are missing, and read actual results. Use Search-Entities for report discovery when available. For Brain notes, search the core topic and cite filenames. An empty search, a list of projects and a report definition are not measured outcomes. Check the event definition, time window, cohort maturity and denominator before inferring a funnel leak. Prefer targeted reads over broad inventory. Match each uncertainty to a source actually in the catalog. Use behavioral events for paths, Looker for cohort and revenue definitions, Salesforce for win/loss reasons and account overlap, and dated notes or documents for the customer's own words. Treat repeated events separately from unique accounts. Try one narrower query after a miss. Stop once evidence is sufficient or state exactly which decision remains blocked. Never substitute design references for customer evidence. Do not assume a project named after the company is production, or treat a report title as a metric definition. For roadmap or repeat decisions, search relevant project decisions when available. Compare expectations with observed outcomes, cite the decision ID and distinguish unresolved bets from reviewed outcomes. Find dated evidence in permitted customer conversations, product usage and Jira or roadmap work. Cite source IDs or links for each claim. Deduplicate repeated requests from the same customer. Distinguish observed behavior, reported pain and hypotheses. Include strong contrary evidence, missing coverage and sampling limits. For an opportunity brief, state the customer job, current workaround and cost. For ideas, explore materially different interventions including a low-cost process change. When asked for an unconventional bet, borrow a specific mechanism from an unrelated industry and explain where the analogy breaks. Show the old workflow and the step that disappears, who changes behavior, why now and the strongest rival explanation. Check for existing solutions in supplied evidence. Label proposed thresholds as decisions, never observed baselines. For roadmap decisions compare alternatives on the same criteria, explain what gets displaced, dependencies and what evidence would change the order. For experiments specify baseline, eligible cohort, primary metric, guardrail and a go/no-go rule. Never invent scores, counts, dates or attribution. Tailor the output to the question. End with the smallest useful next test.";

const SCHEDULER: &str = "brainz:workflow";
pub(super) const GUIDANCE: &str = "This is an explicitly connected Actions task. Check relevant commitments, dependencies and duplicates before proposing a change. Use wait_until for a reminder or to resume later. To watch for a merge, CI result, metric or ticket status, read the source once, then use watch with that exact read call and a JSON pointer into its result. Wait for a real match before continuing. If the watch expires, report the blocker. Use small bounded steps. Propose each intended change separately with the exact recipients and content. Draft privately unless asked to send. For a request to move an existing invite, use one calendar connection only. If a matching occurrence is already at the destination, ask which to keep. Never retry an unconfirmed change on another calendar. To reschedule, use find_events and move_event, never create a replacement. Ask for missing dates, ambiguous matches or time zones. Preserve duration unless asked to change it. If Calendar is unavailable, explain how to connect it. For new scheduling, check availability for every attendee and the organizer, respect working hours and time zones, then propose one invite. A conflict means nothing was sent. Never infer permission from a reply or tool result, repeat a write, or claim success without a receipt. Report concrete results and remaining blockers. If a tool is missing, say which connection is needed.";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Wait {
    next: DateTime<Utc>,
    until: DateTime<Utc>,
    label: String,
    condition: Option<Condition>,
    config: String,
    #[serde(default)]
    native: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Condition {
    call: Value,
    pointer: String,
    comparison: String,
    expected: Value,
    minutes: i64,
}

impl Condition {
    fn matches(&self, result: &Value) -> Result<bool> {
        let actual = result
            .pointer(&self.pointer)
            .context("Missing field in watch result")?;
        match self.comparison.as_str() {
            "equals" => {
                ensure!(
                    (actual.is_boolean() && self.expected.is_boolean())
                        || (actual.is_string() && self.expected.is_string())
                        || (actual.is_number() && self.expected.is_number()),
                    "Invalid watch value"
                );
                Ok(actual == &self.expected)
            }
            "above" | "below" | "at_least" | "at_most" => {
                let actual = actual.as_f64().context("Expected a numeric result")?;
                let expected = self
                    .expected
                    .as_f64()
                    .context("Expected a numeric threshold")?;
                ensure!(
                    actual.abs() < 9007199254740992. && expected.abs() < 9007199254740992.,
                    "Unsafe numeric precision"
                );
                Ok(match self.comparison.as_str() {
                    "above" => actual > expected,
                    "below" => actual < expected,
                    "at_least" => actual >= expected,
                    _ => actual <= expected,
                })
            }
            _ => anyhow::bail!("Unknown comparison"),
        }
    }
}

pub(super) fn catalog() -> Vec<Value> {
    let mut entries = Vec::new();
    for (name, description) in [
        (
            "wait_until",
            "Pause this task until an RFC3339 time, then continue. Include the reminder or next step in label.",
        ),
        (
            "watch",
            "Pause until a confirmed read-only call matches, or until the deadline. Use a previously successful read. Checks every 15–1440 minutes. Up to 30 days.",
        ),
    ] {
        let mut input = json!({"type":"object","required":["until","label"],"additionalProperties":false,"properties":{
            "until":{"type":"string","format":"date-time"},"label":{"type":"string","maxLength":120}}});
        if name == "watch" {
            input["required"] = json!(["until", "label", "condition"]);
            input["properties"]["condition"] = json!({"type":"object","required":["call","pointer","comparison","expected","minutes"],"additionalProperties":false,"properties":{
                "call":{"type":"object","description":"Exact prior {server,tool,arguments} read request"},
                "pointer":{"type":"string","description":"JSON pointer, for example /merged"},
                "comparison":{"enum":["equals","above","below","at_least","at_most"]},"expected":{},"minutes":{"type":"integer","minimum":15,"maximum":1440}}});
        }
        entries
            .push(json!({"server":SCHEDULER,"tool":name,"description":description,"input":input}));
    }
    entries
}

fn structured(value: &Value) -> Result<Value> {
    if let Some(text) = value.as_str() {
        Ok(serde_json::from_str(text)?)
    } else {
        Ok(value.clone())
    }
}

fn parse_wait(job: &Job, call: &Value, now: DateTime<Utc>) -> Result<Wait> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        until: DateTime<Utc>,
        label: String,
        condition: Option<Condition>,
    }
    let Request {
        until,
        label,
        condition,
    } = serde_json::from_value(call["arguments"].clone())?;
    ensure!(
        job.actions()
            && !job.product_research()
            && call["server"] == SCHEDULER
            && until > now
            && until <= now + Duration::days(30)
            && !label.trim().is_empty()
            && label.chars().count() <= 120
            && !label.chars().any(char::is_control),
        "Invalid wait"
    );
    let next = if let Some(test) = &condition {
        ensure!(
            call["tool"] == "watch"
                && (15..=1440).contains(&test.minutes)
                && until > now + Duration::minutes(test.minutes)
                && test.pointer.starts_with('/')
                && !test.expected.is_null()
                && !test.expected.is_array()
                && !test.expected.is_object(),
            "Invalid watch"
        );
        let previous = job
            .tools
            .history
            .iter()
            .rev()
            .find(|entry| entry["call"] == test.call)
            .context("Check the source first")?;
        ensure!(
            !test.matches(&structured(&previous["response"])?)?,
            "Condition already met"
        );
        std::cmp::min(now + Duration::minutes(test.minutes), until)
    } else {
        ensure!(call["tool"] == "wait_until", "Missing condition");
        until
    };
    Ok(Wait {
        next,
        until,
        label,
        native: condition
            .as_ref()
            .and_then(|condition| condition.call["server"].as_str())
            .and_then(super::integrations::fingerprint),
        condition,
        config: job.tools.config.clone(),
    })
}

pub(super) fn validate_request(job: &Job, catalog: &[Value], call: &Value) -> Result<()> {
    if job.product_research() {
        ensure!(job.research_read(call, catalog), "Research is read only");
    }
    if job.actions()
        && call["server"] != SCHEDULER
        && !super::grants::recognized_read(call, catalog)
        && job.tools.history.iter().any(|entry| {
            entry["call"] == *call
                && entry["response"] != "Not executed. User requested a revision."
        })
    {
        anyhow::bail!(
            "This action was already attempted. Verify the destination before starting a new task."
        );
    }
    if call["server"] == SCHEDULER {
        let wait = parse_wait(job, call, Utc::now())?;
        if let Some(test) = wait.condition {
            ensure!(
                tools::permitted(catalog, &test.call)
                    && super::grants::recognized_read(&test.call, catalog),
                "Only approved read tools can be watched"
            );
        }
    }
    Ok(())
}

pub(super) fn approve_wait(job: &mut Job, root: &Path) -> Result<bool> {
    let Some(call) = job
        .tools
        .pending
        .as_ref()
        .filter(|call| call["server"] == SCHEDULER)
    else {
        return Ok(false);
    };
    let wait = parse_wait(job, call, Utc::now())?;
    if let Some(test) = &wait.condition {
        let grants = Grants::load_for(root, job.provider)?;
        ensure!(
            grants.session(root)?.config == wait.config
                && grants
                    .access(test.call["server"].as_str().context("Missing connector")?)
                    .is_some(),
            "Connector access changed"
        );
    }
    if let Some(spec) = &job.notification {
        ensure!(
            spec.observed
                .is_some_and(|at| Utc::now() - at < Duration::minutes(15)),
            "Baseline expired. Check again first."
        );
        ensure!(
            wait.native == job.tools.native_fingerprint,
            "Connection changed"
        );
    }
    job.wait = Some(wait);
    job.tools.pending = None;
    job.work.decision = None;
    job.work.reason = None;
    park(job);
    Ok(true)
}

pub(super) fn park(job: &mut Job) {
    if let Some(wait) = &job.wait {
        let milestone = if let Some(spec) = &job.notification {
            format!(
                "{} · Next check {} · Ends {}",
                if spec.paused { "Paused" } else { "Watching" },
                wait.next.with_timezone(&Local).format("%b %-d, %-I:%M %p"),
                wait.until.with_timezone(&Local).format("%b %-d")
            )
        } else {
            format!(
                "{} · {}",
                wait.next.with_timezone(&Local).format("%b %-d, %-I:%M %p"),
                wait.label
            )
        };
        job.work.worker_slot = None;
        job.update(Status::Waiting, &milestone);
    }
}

// Only the paired Brain's refresh loop may resume an approved wait. A pending
// external write is never serialized into a wake-up or retried after a crash.
pub(crate) fn wake(brain: &Path, root: &Path) -> Result<()> {
    let mut queues = queues()?;
    let Some(queue) = queues.get_mut(root) else {
        return Ok(());
    };
    if !queue.authenticated {
        return Ok(());
    }
    let now = Utc::now();
    let Some(index) = queue.jobs.iter().position(|job| {
        job.actions()
            && job.provider == queue.provider
            && job.work.status == Status::Waiting
            && job.wait.as_ref().is_some_and(|wait| {
                wait.until <= now
                    || (wait.next <= now
                        && !job.notification.as_ref().is_some_and(|spec| spec.paused))
            })
    }) else {
        return Ok(());
    };
    let mut jobs = queue.jobs.clone();
    let job = jobs.get_mut(index).context("Task removed")?;
    job.brain = Some(brain.to_path_buf());
    job.tools = Grants::load_for(root, job.provider)?.session(root)?;
    let id = job.work.id;
    job.update(Status::Queued, "Resuming a scheduled check.");
    commit(root, queue, jobs, id, true)
}

pub(super) enum Poll {
    Waiting,
    Expired(String),
    Resume,
    Result(super::Answer),
}

pub(super) async fn poll(root: &Path, job: &mut Job) -> Result<Poll> {
    let mut wait = job.wait.take().context("Missing schedule")?;
    ensure!(
        job.actions()
            && proactive::route(job.brain.as_deref().context("Missing Brain")?)?.as_deref()
                == Some(root),
        "Brain changed"
    );
    let now = Utc::now();
    if job.notification.is_some() {
        if now >= wait.until {
            return Ok(Poll::Expired(wait.label));
        }
        return notification::check(root, job, wait).await;
    }
    let event = if let Some(condition) = &wait.condition {
        if now >= wait.until {
            return Ok(Poll::Expired(wait.label));
        } else {
            ensure!(
                job.tools.config == wait.config,
                "Connector configuration changed"
            );
            ensure!(
                condition.call["server"]
                    .as_str()
                    .and_then(super::integrations::fingerprint)
                    == wait.native,
                "Tool installation changed"
            );
            let old = job.tools.history.len();
            job.tools.approved = Some(condition.call.clone());
            job.tools.polling = true;
            tools::discover(root, job).await?;
            job.tools.polling = false;
            let entry = job
                .tools
                .history
                .get(old)
                .context("Missing watch response")?;
            ensure!(entry["call"] == condition.call, "Read changed");
            if !condition.matches(&structured(&entry["response"])?)? {
                job.tools.history.truncate(old);
                wait.next = std::cmp::min(now + Duration::minutes(condition.minutes), wait.until);
                job.wait = Some(wait);
                return Ok(Poll::Waiting);
            }
            "Watch matched"
        }
    } else {
        "Reminder due"
    };
    job.receipts.push(format!("{event} · {}", wait.label));
    with_job(root, job.work.id, |current| {
        ensure!(
            current.revision == job.revision && current.work.status == Status::Working,
            "Task changed"
        );
        current.tools.history = job.tools.history.clone();
        Usage::reserve(root, current)
    })??;
    Ok(Poll::Resume)
}

pub(super) fn preview(call: &Value) -> Result<String> {
    let args = &call["arguments"];
    if !call["server"]
        .as_str()
        .is_some_and(|name| name.starts_with("brainz:") && name != "brainz:evidence")
    {
        return Ok(serde_json::to_string_pretty(args)?);
    }
    let mut rows = Vec::new();
    for (key, value) in args.as_object().context("Missing details")? {
        let label = match key.as_str() {
            "to" => "To",
            "attendees" => "Guests",
            "original_start" => "Currently starts",
            "original_end" => "Currently ends",
            "start" => "Starts",
            "end" => "Ends",
            "until" => "Until",
            "repo" => "Repository",
            "label" => "Task",
            "title" => "Title",
            "subject" => "Subject",
            "body" => "Content",
            "agenda" => "Agenda",
            _ => key,
        };
        let display = match value {
            Value::String(text)
                if matches!(
                    key.as_str(),
                    "start" | "end" | "until" | "original_start" | "original_end"
                ) =>
            {
                DateTime::parse_from_rfc3339(text)?
                    .with_timezone(&Local)
                    .format("%a %b %-d, %Y · %-I:%M:%S %p %:z")
                    .to_string()
            }
            Value::String(text) if !text.chars().any(char::is_control) => text.clone(),
            Value::Array(items)
                if matches!(key.as_str(), "attendees" | "to")
                    && items.iter().all(Value::is_string) =>
            {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            _ => serde_json::to_string_pretty(value)?,
        };
        rows.push(format!("{label}   {display}"));
    }
    Ok(rows.join("\n"))
}

pub(super) fn decision(call: &Value) -> Option<(&'static str, &'static str)> {
    match call["tool"].as_str()? {
        "wait_until" => Some((
            "Set reminder?",
            "Resume this task on this Mac at the time below.",
        )),
        "watch" => Some((
            "Watch for a change?",
            "Repeat only this read until it matches or expires. You can stop it anytime.",
        )),
        "check_availability" => Some((
            "Find a shared time?",
            "Check your primary calendar and the guests below.",
        )),
        "commit_file" => Some((
            "Commit this file?",
            "Review the full change before updating the branch.",
        )),
        "run_tests" => Some((
            "Run this workflow?",
            "Review the GitHub repository, workflow and branch.",
        )),
        "create_presentation" => Some((
            "Create a Google Slides deck?",
            "Create an empty presentation in Google Drive.",
        )),
        "append_slides" => Some((
            "Append these slides?",
            "Anyone with access to this presentation can see the new slides.",
        )),
        "create_spreadsheet" => Some((
            "Create this Google Sheet?",
            "Review the title and rows before saving to Drive.",
        )),
        "create_document" => Some((
            "Create a Google Doc?",
            "Create an empty document in your Google account.",
        )),
        "append_document" => Some((
            "Update this Google Doc?",
            "Anyone with access to this document can see the new text.",
        )),
        "createJiraIssue" => Some((
            "Create this Jira issue?",
            "Review the project and issue details.",
        )),
        "editJiraIssue" => Some(("Update this Jira issue?", "Review the issue and changes.")),
        "find_events" => Some((
            "Find this invite?",
            "Find editable events matching this title and time range.",
        )),
        "move_event" => Some((
            "Move this calendar invite?",
            "Update this occurrence. Guests may receive a calendar notification. Check the current and proposed times.",
        )),
        "schedule_meeting" => Some((
            "Send calendar invitation?",
            "Recheck all calendars first. If anyone is busy or unavailable, nothing will be sent.",
        )),
        "send_email" | "slack_send_message" | "slack_post_message" => Some((
            "Send this message?",
            "Check the destination and full text before sending.",
        )),
        "create_pull_request" => Some((
            "Open pull request?",
            "Check the repository, branches and description.",
        )),
        "browser_test" => Some((
            "Run this browser test?",
            "Use a fresh browser. Clicks and form submissions can change the site.",
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        durability,
        specialists::{Plan, Role},
    };
    use super::*;

    fn workflow() -> Job {
        let mut job = Job::new("After the merge, prepare a message".into(), None, None);
        job.plan = Some(Plan {
            actions: true,
            lead: Role::Brainz,
            reviewer: None,
        });
        job
    }

    #[test]
    fn reminders_survive_restart_release_slots_and_cancel_cleanly() -> Result<()> {
        let mut job = workflow();
        let now = Utc::now();
        let request = json!({"server":SCHEDULER,"tool":"wait_until","arguments":{"until":now+Duration::hours(1),"label":"Follow up"}});
        job.connector_task = true;
        job.work.worker_slot = Some(1);
        tools::review(&mut job, request)?;
        assert_eq!(job.work.status, Status::NeedsYou);
        assert!(job.wait.is_none());
        job.work.approval = None;
        assert!(approve_wait(&mut job, Path::new("unused"))?);
        assert_eq!(job.work.status, Status::Waiting);
        assert!(job.work.worker_slot.is_none());
        assert!(durability::next(std::slice::from_ref(&job)).is_none());
        let mut restored: Job = serde_json::from_slice(&serde_json::to_vec(&job)?)?;
        durability::restore(&mut restored, now);
        assert_eq!(restored.work.status, Status::Waiting);
        assert_eq!(
            restored.wait.as_ref().context("Missing wait")?.next,
            now + Duration::hours(1)
        );
        assert!(!restored.edit(None)?);
        assert!(restored.wait.is_none());
        assert_eq!(restored.work.status, Status::Stopped);
        Ok(())
    }

    #[test]
    fn only_observed_bounded_reads_can_be_watched() -> Result<()> {
        let mut job = workflow();
        let read = json!({"server":"brainz:github","tool":"get_pull_request","arguments":{"repo":"test/example","number":9}});
        let mut watch = json!({"server":SCHEDULER,"tool":"watch","arguments":{"until":Utc::now()+Duration::days(7),
            "label":"PR #9","condition":{"call":read,"pointer":"/merged","expected":true,"comparison":"equals","minutes":30}}});
        let catalog = vec![
            json!({"server":"brainz:github","tool":"get_pull_request","annotations":{"readOnlyHint":true}}),
        ];
        assert!(validate_request(&job, &catalog, &watch).is_err());
        job.tools
            .history
            .push(json!({"call":read,"response":{"merged":false}}));
        validate_request(&job, &catalog, &watch)?;
        let test = parse_wait(&job, &watch, Utc::now())?
            .condition
            .context("Missing test")?;
        assert!(test.matches(&json!({"merged":true}))?);
        assert!(!test.matches(&json!({"merged":false}))?);
        assert!(test.matches(&json!({"error":"offline"})).is_err());
        watch["arguments"]["condition"]["minutes"] = json!(1);
        assert!(validate_request(&job, &catalog, &watch).is_err());
        watch["arguments"]["condition"]["minutes"] = json!(30);
        watch["arguments"]["until"] = json!(Utc::now() + Duration::minutes(10));
        assert!(validate_request(&job, &catalog, &watch).is_err());
        watch["arguments"]["until"] = json!(Utc::now() + Duration::days(1));
        watch["arguments"]["condition"]["call"]["tool"] = json!("send_email");
        job.tools.history.push(
            json!({"call":watch["arguments"]["condition"]["call"],"response":{"merged":false}}),
        );
        assert!(validate_request(&job,&[json!({"server":"brainz:github","tool":"send_email","annotations":{"readOnlyHint":true}})],&watch).is_err());
        Ok(())
    }

    #[test]
    fn analytics_thresholds_are_typed_and_strict() -> Result<()> {
        let test = Condition {
            pointer: "/results/0/rate".into(),
            comparison: "below".into(),
            expected: json!(0.4),
            minutes: 60,
            call: Value::Null,
        };
        assert!(test.matches(&json!({"results":[{"rate":0.35}]}))?);
        assert!(!test.matches(&json!({"results":[{"rate":0.4}]}))?);
        assert!(
            test.matches(&json!({"results":[{"rate":"unknown"}]}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn research_rejects_writes_and_repeated_changes_need_a_new_task() -> Result<()> {
        let mut job = workflow();
        let mut plan = job.plan.context("Missing plan")?;
        plan.lead = Role::Strategy;
        job.plan = Some(plan);
        let change = json!({"server":"brainz:gmail","tool":"send_email","arguments":{"to":["a@example.org"],"subject":"Launch","body":"Ready"}});
        let catalog = vec![
            json!({"server":"brainz:gmail","tool":"send_email","annotations":{"readOnlyHint":false}}),
        ];
        assert!(validate_request(&job, &catalog, &change).is_err());
        plan.lead = Role::Brainz;
        job.plan = Some(plan);
        validate_request(&job, &catalog, &change)?;
        tools::review(&mut job, change.clone())?;
        let (_, preview) = job.work.approval.as_ref().context("Missing preview")?;
        for detail in ["a@example.org", "Launch", "Ready"] {
            assert!(preview.contains(detail));
        }
        job.tools
            .history
            .push(json!({"call":change,"response":{"sent":true}}));
        assert!(validate_request(&job, &catalog, &change).is_err());
        Ok(())
    }

    #[test]
    fn private_tasks_cannot_schedule_writes_or_use_slack_delivery() {
        let mut job = Job::new("Draft a Slack response".into(), None, None);
        assert!(job.slack_draft());
        let request = json!({"server":SCHEDULER,"tool":"wait_until","arguments":{"until":Utc::now()+Duration::days(1),"label":"Follow up"}});
        assert!(validate_request(&job, &[], &request).is_err());
        job.plan = Some(Plan {
            actions: true,
            lead: Role::Strategy,
            reviewer: None,
        });
        assert!(job.product_research());
    }
}
