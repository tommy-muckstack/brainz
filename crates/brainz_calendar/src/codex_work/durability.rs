use super::{Job, Status, queues};
use anyhow::{Result, ensure};
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::Path};
use uuid::Uuid;

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Usage {
    day: String,
    pub runs: u32,
    pub tokens: u64,
    pub limit: Option<u32>,
    meetings: HashMap<String, i64>,
}

impl Usage {
    pub fn load(root: &Path) -> Result<Self> {
        let mut usage: Self = match fs::read(root.join("usage.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.into()),
        };
        usage.roll(Local::now());
        Ok(usage)
    }
    fn roll(&mut self, now: DateTime<Local>) {
        let day = now.date_naive().to_string();
        if self.day != day {
            self.day = day;
            self.runs = 0;
            self.tokens = 0;
        }
        self.meetings.retain(|_, until| *until > now.timestamp());
    }
    fn save(&self, root: &Path) -> Result<()> {
        let file = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.persist(root.join("usage.json"))?;
        Ok(())
    }

    pub fn cycle(root: &Path) -> Result<Self> {
        let _guard = queues()?;
        let mut usage = Self::load(root)?;
        usage.limit = match usage.limit {
            None => Some(5),
            Some(5) => Some(10),
            Some(10) => Some(25),
            Some(25) => Some(50),
            _ => None,
        };
        usage.save(root)?;
        Ok(usage)
    }

    pub(super) fn reserve(root: &Path, job: &Job) -> Result<()> {
        let mut usage = Self::load(root)?;
        ensure!(
            usage.limit.is_none_or(|limit| usage.runs < limit),
            "Daily worker run limit reached. Change it in Background work or retry tomorrow."
        );
        usage.runs = usage.runs.saturating_add(1);
        // Briefs don't expire, so a day past the start stands in for the
        // meeting being over when remembering which ones already ran.
        if let Some(super::proactive::Origin::Meeting(key)) = &job.automatic
            && let Some(until) = job.work.temporary_until.or(job
                .start_before
                .map(|start| start + chrono::Duration::days(1)))
        {
            usage.meetings.insert(key.clone(), until.timestamp());
        }
        usage.save(root)
    }

    pub(super) fn started(&self, key: &str) -> bool {
        self.meetings.contains_key(key)
    }

    pub(super) fn record(root: &Path, tokens: u64) -> Result<()> {
        let _guard = queues()?;
        let mut usage = Self::load(root)?;
        usage.tokens = usage.tokens.saturating_add(tokens);
        usage.save(root)
    }
}

pub(super) fn restore(job: &mut Job, now: DateTime<Utc>) {
    if job.needs_images
        && job.images.is_empty()
        && matches!(
            job.work.status,
            Status::Queued | Status::Working | Status::NeedsYou
        )
    {
        job.work.decision = None;
        job.work.reason = None;
        job.wait = None;
        job.update(
            Status::Failed,
            "Images were cleared when Brainz closed. Attach them again to retry.",
        );
        return;
    }
    if job.actions()
        && job.wait.is_some()
        && matches!(job.work.status, Status::Queued | Status::Working)
    {
        super::actions::park(job);
        return;
    }
    match job.work.status {
        Status::Stopping => job.update(Status::Stopped, "Stopped before Brainz closed."),
        Status::NeedsYou | Status::Working | Status::Queued if job.connector_task => {
            job.work.decision = None;
            job.work.reason = None;
            job.update(
                Status::Failed,
                "MCP session ended. Verify previous changes before starting a new task.",
            );
        }
        Status::Queued | Status::Working => {
            if job.recovered
                || now - job.work.updated_at > chrono::Duration::hours(24)
                || job.work.updated_at > now
            {
                job.update(Status::Failed, "Interrupted task needs an explicit retry.");
            } else {
                job.resume = true;
                job.update(Status::Queued, "Waiting to resume after sign-in.");
            }
        }
        _ => {}
    }
}

pub(super) fn next(jobs: &[Job]) -> Option<Uuid> {
    jobs.iter()
        .filter(|job| job.work.status == Status::Queued)
        .min_by_key(|job| {
            (
                job.start_before.is_none(),
                job.start_before,
                job.work.updated_at,
                job.work.id,
            )
        })
        .map(|job| job.work.id)
}

pub(super) fn duplicate(jobs: &[Job], candidate: &Job) -> bool {
    jobs.iter().any(|job| {
        job.automatic.is_none()
            && job.work.status.active()
            && job.plan == candidate.plan
            && job.work.project_id == candidate.work.project_id
            && job.instructions.first() == candidate.instructions.first()
            && job.note == candidate.note
            && job.tools.servers == candidate.tools.servers
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deadlines_beat_queue_age_and_identical_jobs_stay_scoped() {
        let mut normal = Job::new("first".into(), None, Some("one".into()));
        let mut urgent = Job::new("next".into(), None, None);
        urgent.start_before = Some(Utc::now() + chrono::Duration::minutes(5));
        let jobs = [normal.clone(), urgent.clone()];
        assert_eq!(next(&jobs), Some(urgent.work.id));
        assert!(duplicate(&jobs, &normal));
        normal.work.project_id = Some("two".into());
        assert!(!duplicate(&jobs, &normal));
    }
    #[test]
    fn recovery_is_once_and_never_replays_connector_actions_or_stops() {
        let mut job = Job::new("draft".into(), None, None);
        job.update(Status::Working, "active");
        let mut connector = job.clone();
        connector.connector_task = true;
        restore(&mut connector, Utc::now());
        assert_eq!(connector.work.status, Status::Failed);
        assert!(!connector.resume);
        restore(&mut job, Utc::now());
        assert!(job.resume);
        job.recovered = true;
        job.resume = false;
        restore(&mut job, Utc::now());
        assert_eq!(job.work.status, Status::Failed);
        job.update(Status::Stopping, "stop");
        restore(&mut job, Utc::now());
        assert_eq!(job.work.status, Status::Stopped);
    }
    #[test]
    fn quota_and_event_fingerprints_survive_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let mut usage = Usage::load(root)?;
        usage.limit = Some(1);
        usage.save(root)?;
        let mut job = Job::new("private".into(), None, None);
        job.automatic = Some(super::super::proactive::Origin::Meeting("hashed".into()));
        job.work.temporary_until = Some(Utc::now() + chrono::Duration::minutes(20));
        Usage::reserve(root, &job)?;
        assert!(Usage::reserve(root, &job).is_err());
        Usage::record(root, 57)?;
        let mut usage = Usage::load(root)?;
        assert!(usage.started("hashed"));
        assert_eq!(usage.tokens, 57);
        assert!(!fs::read_to_string(root.join("usage.json"))?.contains("private"));
        usage.roll(Local::now() + chrono::Duration::hours(25));
        assert!(!usage.started("hashed"));
        assert_eq!(usage.runs, 0);
        assert_eq!(usage.limit, Some(1));
        Ok(())
    }
}
