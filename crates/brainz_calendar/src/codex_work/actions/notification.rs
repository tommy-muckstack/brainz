//! One-shot watches run only a reviewed, typed read. No provider turn.
use super::super::{Answer, Plan, integrations, specialists::Role};
use super::*;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) enum Target {
    Merge,
    Checks(String),
    Metric {
        comparison: String,
        threshold: i64,
        hourly: bool,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Spec {
    pub(crate) url: String,
    target: Target,
    pub(crate) account: Option<String>,
    previous: Value,
    pub(super) observed: Option<DateTime<Utc>>,
    pub(super) paused: bool,
    #[serde(default)]
    failures: u8,
}

impl Spec {
    fn condition(&self) -> Result<Condition> {
        let link = url::Url::parse(&self.url)?;
        let path = link
            .path()
            .trim_start_matches('/')
            .split('/')
            .collect::<Vec<_>>();
        ensure!(
            link.scheme() == "https"
                && link.username().is_empty()
                && link.password().is_none()
                && link.port().is_none()
                && link.query().is_none()
                && link.fragment().is_none(),
            "Invalid link"
        );
        let (call, pointer, comparison, expected, minutes) = match (
            &self.target,
            link.domain(),
            path.as_slice(),
        ) {
            (Target::Merge | Target::Checks(_), Some("github.com"), [owner, repo, "pull", id]) => {
                let number = id.parse::<u64>()?;
                let repo = format!("{owner}/{repo}");
                let (tool, args, pointer) = if let Target::Checks(sha) = &self.target {
                    ensure!(
                        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                        "Enter the complete commit SHA"
                    );
                    ("get_ci", json!({"repo":repo,"sha":sha}), "/passed")
                } else {
                    (
                        "get_pull_request",
                        json!({"repo":repo,"number":number}),
                        "/merged",
                    )
                };
                (
                    json!({"server":"brainz:github","tool":tool,"arguments":args}),
                    pointer,
                    "equals",
                    json!(true),
                    15,
                )
            }
            (
                Target::Metric {
                    comparison,
                    threshold,
                    hourly,
                },
                Some(host),
                ["looks", id],
            ) if host.ends_with(".looker.com") => {
                ensure!(
                    id.parse::<u64>()? > 0
                        && matches!(
                            comparison.as_str(),
                            "above" | "below" | "at_least" | "at_most"
                        ),
                    "Choose a numeric comparison"
                );
                (
                    json!({"server":"brainz:looker","tool":"run_look","arguments":{"look_id":id}}),
                    "/value",
                    comparison.as_str(),
                    json!(threshold),
                    if *hourly { 60 } else { 1440 },
                )
            }
            _ => anyhow::bail!("Use a GitHub pull request or a saved Look"),
        };
        Ok(Condition {
            call,
            pointer: pointer.into(),
            comparison: comparison.into(),
            expected,
            minutes,
        })
    }
    fn label(&self) -> String {
        match &self.target {
            Target::Merge => format!("PR #{} merged", self.url.rsplit('/').next().unwrap_or("")),
            Target::Checks(sha) => format!("Checks passed · {sha}"),
            Target::Metric {
                comparison,
                threshold,
                ..
            } => format!(
                "Look {} · {} {threshold}",
                self.url.rsplit('/').next().unwrap_or(""),
                comparison.replace('_', " ")
            ),
        }
    }
}

pub(crate) fn can_offer(root: &Path, url: &str) -> bool {
    let server = if url.starts_with("https://github.com/") {
        "brainz:github"
    } else {
        "brainz:looker"
    };
    Grants::load(root).is_ok_and(|g| g.access(server).is_some() && g.current_native(server))
        && integrations::installed().contains(&server)
        && queues().is_ok_and(|q| {
            q.get(root).is_some_and(|queue| {
                queue.authenticated
                    && !queue.jobs.iter().any(|job| {
                        job.work.status.active()
                            && job.notification.as_ref().is_some_and(|n| n.url == url)
                    })
            })
        })
}
pub(crate) fn start(
    root: &Path,
    brain: &Path,
    project: Option<String>,
    url: String,
    target: Target,
) -> Result<()> {
    ensure!(
        proactive::route(brain)?.as_deref() == Some(root),
        "Reopen the paired Brain"
    );
    let spec = Spec {
        url,
        target,
        previous: Value::Null,
        observed: None,
        account: None,
        paused: false,
        failures: 0,
    };
    let test = spec.condition()?;
    let server = test.call["server"].as_str().context("Missing connector")?;
    let mut job = Job::new(format!("Watch · {}", spec.label()), None, project);
    let grants = Grants::load_for(root, job.provider)?;
    ensure!(
        grants.access(server).is_some()
            && grants.current_native(server)
            && integrations::installed().contains(&server),
        "Connect and allow this source in Actions first, or keep it for later."
    );
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Open the avatar first")?;
    ensure!(
        queue.authenticated && queue.provider == job.provider,
        "Sign in to the current provider first"
    );
    let mut jobs = queue.jobs.clone();
    ensure!(
        jobs.len() < 128
            && jobs
                .iter()
                .filter(|j| j.notification.is_some() && j.work.status.active())
                .count()
                < 12,
        "Finish another watch first"
    );
    ensure!(
        !jobs.iter().any(|j| j.work.status.active()
            && j.notification
                .as_ref()
                .is_some_and(|n| n.url == spec.url && n.target == spec.target)),
        "Already watching this condition. Open its card."
    );
    job.plan = Some(Plan {
        lead: Role::Brainz,
        reviewer: None,
        actions: true,
    });
    job.brain = Some(brain.to_owned());
    job.tools = grants.session(root)?;
    job.connector_task = true;
    let catalog = integrations::catalog(server);
    ensure!(
        tools::permitted(&catalog, &test.call)
            && super::super::grants::recognized_read(&test.call, &catalog),
        "Read unavailable"
    );
    tools::review(&mut job, test.call)?;
    job.work.decision = Some("Check this source once?".into());
    job.work.reason = Some(format!(
        "{} · {}. Verify the account and read a baseline. No subscription yet.",
        spec.url,
        spec.label()
    ));
    job.notification = Some(spec);
    let id = job.work.id;
    jobs.push(job);
    commit(root, queue, jobs, id, false)
}

async fn read(root: &Path, job: &mut Job, test: &Condition) -> Result<(Value, Vec<Value>)> {
    ensure!(
        job.actions()
            && proactive::route(job.brain.as_deref().context("No Brain")?)?.as_deref()
                == Some(root),
        "Scope changed"
    );
    ensure!(
        job.tools.approved.as_ref() == Some(&test.call),
        "Read changed"
    );
    let mut catalog = Vec::new();
    let old = job.tools.history.len();
    integrations::discover(root, job, &mut catalog).await?;
    let record = job.tools.history.get(old).context("No result")?;
    ensure!(record["call"] == test.call, "Read changed");
    let data = structured(&record["response"])?;
    let spec = job.notification.as_mut().context("Missing watch")?;
    let account = data["account"].as_str().context("Account unavailable")?;
    ensure!(
        spec.account.as_ref().is_none_or(|a| a == account),
        "Account changed"
    );
    if spec.target == Target::Merge {
        ensure!(
            data["url"]
                .as_str()
                .is_some_and(|u| u.eq_ignore_ascii_case(&spec.url))
                && matches!(data["state"].as_str(), Some("open" | "closed")),
            "PR changed"
        );
    }
    spec.account = Some(account.to_owned());
    Ok((data, catalog))
}

fn outcome(
    spec: &Spec,
    test: &Condition,
    data: &Value,
    now: DateTime<Utc>,
) -> Result<Option<Answer>> {
    let matched = test.matches(data)?;
    let closed = spec.target == Target::Merge && data["state"] == "closed" && !matched;
    if !matched && !closed {
        return Ok(None);
    }
    let summary = if closed {
        "Closed without merging".into()
    } else {
        spec.label()
    };
    let current = data.pointer(&test.pointer).context("No result")?;
    let prior = if let Some(at) = spec.observed {
        format!(" Previous verified value {} at {at}.", spec.previous)
    } else {
        " Already resolved. No watch started.".into()
    };
    let result = format!(
        "{summary}\n\nVerified {current} at {now}.{prior}\n\n{}",
        spec.url
    );
    Ok(Some(Answer {
        summary,
        result,
        ..Default::default()
    }))
}

pub(in crate::codex_work) async fn baseline(root: &Path, job: &mut Job) -> Result<Answer> {
    let test = job
        .notification
        .as_ref()
        .context("Missing watch")?
        .condition()?;
    let (data, catalog) = read(root, job, &test).await?;
    let now = Utc::now();
    let spec = job.notification.as_mut().context("Missing watch")?;
    if let Some(answer) = outcome(spec, &test, &data, now)? {
        return Ok(answer);
    }
    spec.observed = Some(now);
    spec.previous = data.pointer(&test.pointer).context("No result")?.clone();
    let until = now + Duration::days(7);
    let call = json!({"server":SCHEDULER,"tool":"watch","arguments":{"until":until,"condition":test,"label":spec.label()}});
    let definition = data["definition"].as_str().unwrap_or("GitHub");
    let reason = format!(
        "{} · {}\n{} · account {} · observed {} at {now}. Check every {} min while available until {until}. Notify once. No other actions.",
        spec.url,
        spec.label(),
        definition,
        spec.account.as_deref().unwrap_or_default(),
        spec.previous,
        test.minutes
    );
    validate_request(job, &catalog, &call)?;
    Ok(Answer {
        reason,
        call: Some(call),
        ..Default::default()
    })
}

pub(super) async fn check(root: &Path, job: &mut Job, mut wait: Wait) -> Result<Poll> {
    let test = wait.condition.as_ref().context("Missing condition")?;
    let approved = job
        .notification
        .as_ref()
        .context("Missing watch")?
        .condition()?;
    ensure!(
        serde_json::to_value(&approved)? == serde_json::to_value(test)?
            && job.tools.config == wait.config
            && wait.native.is_some()
            && test.call["server"]
                .as_str()
                .and_then(integrations::fingerprint)
                == wait.native,
        "Watch changed"
    );
    job.tools.approved = Some(test.call.clone());
    job.tools.polling = true;
    let result = read(root, job, test).await;
    job.tools.polling = false;
    let spec = job.notification.as_mut().context("Missing watch")?;
    let now = Utc::now();
    if now >= wait.until {
        return Ok(Poll::Expired(wait.label));
    }
    let (data, _) = match result {
        Ok(value) => {
            spec.failures = 0;
            value
        }
        Err(error)
            if spec.failures < 2
                && error.downcast_ref::<std::io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::NetworkUnreachable
                    )
                }) =>
        {
            spec.failures += 1;
            wait.next =
                (now + Duration::minutes(test.minutes * (1_i64 << spec.failures))).min(wait.until);
            job.wait = Some(wait);
            return Ok(Poll::Waiting);
        }
        Err(error) => return Err(error),
    };
    if let Some(result) = outcome(spec, test, &data, now)? {
        return Ok(Poll::Result(result));
    }
    spec.previous = data
        .pointer(&test.pointer)
        .context("Missing value")?
        .clone();
    spec.observed = Some(now);
    wait.next = (now + Duration::minutes(test.minutes)).min(wait.until);
    job.wait = Some(wait);
    Ok(Poll::Waiting)
}

pub(crate) fn control(root: &Path, id: Uuid, pause: Option<bool>) -> Result<()> {
    let mut queues = queues()?;
    let queue = queues.get_mut(root).context("Missing queue")?;
    let mut jobs = queue.jobs.clone();
    let job = jobs
        .iter_mut()
        .find(|j| j.work.id == id && j.work.status == Status::Waiting)
        .context("Watch changed")?;
    let spec = job.notification.as_mut().context("Not a watch")?;
    let wait = job.wait.as_mut().context("Missing schedule")?;
    ensure!(
        wait.until > Utc::now() && queue.provider == job.provider,
        "Watch expired or account changed"
    );
    spec.paused = pause.unwrap_or(false);
    if !spec.paused {
        wait.next = Utc::now();
    }
    park(job);
    commit(root, queue, jobs, id, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn metric(comparison: &str) -> Spec {
        Spec {
            url: "https://test.looker.com/looks/123".into(),
            target: Target::Metric {
                comparison: comparison.into(),
                threshold: 500,
                hourly: false,
            },
            previous: json!(477),
            observed: Some(Utc::now()),
            paused: false,
            failures: 0,
            account: Some("test".into()),
        }
    }
    #[test]
    fn comparisons_and_notification_are_strict_and_sourced() -> Result<()> {
        for (comparison, expected) in [
            ("at_least", true),
            ("above", false),
            ("at_most", true),
            ("below", false),
        ] {
            let spec = metric(comparison);
            let test = spec.condition()?;
            assert_eq!(test.matches(&json!({"value":500}))?, expected);
            for bad in [
                json!({}),
                json!({"value":null}),
                json!({"value":"500"}),
                json!({"value":[500]}),
                json!({"value":true}),
            ] {
                assert!(test.matches(&bad).is_err());
            }
        }
        let spec = metric("at_least");
        let spec: Spec = serde_json::from_slice(&serde_json::to_vec(&spec)?)?;
        let test = spec.condition()?;
        assert!(super::super::super::grants::recognized_read(
            &test.call,
            &integrations::catalog("brainz:looker")
        ));
        for count in [477, 482, 494] {
            assert!(outcome(&spec, &test, &json!({"value":count}), Utc::now())?.is_none());
        }
        let result =
            outcome(&spec, &test, &json!({"value":512}), Utc::now())?.context("missed match")?;
        assert!(
            result.result.contains("512")
                && result.result.contains("477")
                && result.result.contains(&spec.url)
                && result.call.is_none()
        );
        Ok(())
    }
    #[test]
    fn closed_pr_is_not_a_merge_and_ci_is_pinned() -> Result<()> {
        let mut spec = metric("above");
        spec.target = Target::Merge;
        spec.url = "https://github.com/example/demo/pull/42".into();
        let test = spec.condition()?;
        assert!(super::super::super::grants::recognized_read(
            &test.call,
            &integrations::catalog("brainz:github")
        ));
        let closed = outcome(
            &spec,
            &test,
            &json!({"merged":false,"state":"closed"}),
            Utc::now(),
        )?
        .context("missing result")?;
        assert!(closed.summary.contains("without merging"));
        spec.target = Target::Checks("main".into());
        assert!(spec.condition().is_err());
        spec.target = Target::Checks("a".repeat(40));
        assert_eq!(spec.condition()?.call["arguments"]["sha"], "a".repeat(40));
        Ok(())
    }
}
