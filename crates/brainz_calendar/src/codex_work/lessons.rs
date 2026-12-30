//! User-authored, topic-specific preferences kept in this Brain's private worker directory.
use super::{Job, commitments, meeting, proactive};
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

const FILE: &str = "lessons.json";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Lesson {
    pub id: Uuid,
    pub topic: String,
    pub instruction: String,
}

pub(crate) fn load(root: &Path) -> Result<Vec<Lesson>> {
    let path = root.join(FILE);
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let text = proactive::read(&root.canonicalize()?.join(FILE))
        .context("Can't read the saved instructions for this Brain.")?;
    Ok(serde_json::from_str(&text)?)
}

fn change(root: &Path, expected: Option<&Lesson>, next: Option<Lesson>) -> Result<Vec<Lesson>> {
    let _guard = super::queues()?;
    let mut saved = load(root)?;
    if let Some(old) = expected {
        let index = saved
            .iter()
            .position(|item| item == old)
            .context("This instruction changed. Reopen it before editing.")?;
        saved.remove(index);
    }
    if let Some(item) = next {
        let normalized = commitments::normalized(&item.topic);
        ensure!(
            normalized.chars().count() >= 3
                && item.topic.len() <= 90
                && !item.topic.contains(['\n', '\r']),
            "Choose a short topic, such as trial conversion."
        );
        ensure!(
            (6..=1200).contains(&item.instruction.len()),
            "Enter an instruction of 6–1,200 bytes."
        );
        ensure!(
            !saved
                .iter()
                .any(|old| commitments::normalized(&old.topic) == normalized),
            "That topic already exists. Edit its instruction instead."
        );
        ensure!(
            saved.len() < 40,
            "Edit or remove an instruction before adding another."
        );
        saved.insert(0, item);
    }
    let file = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(file.as_file(), &saved)?;
    ensure!(
        file.as_file().metadata()?.len() <= 90000,
        "Saved instructions are too large."
    );
    file.persist(root.join(FILE))?;
    Ok(saved)
}

pub(crate) fn save(
    root: &Path,
    expected: Option<&Lesson>,
    topic: &str,
    instruction: &str,
) -> Result<Vec<Lesson>> {
    let item = Lesson {
        id: expected.map_or_else(Uuid::new_v4, |old| old.id),
        topic: topic.trim().into(),
        instruction: instruction.trim().into(),
    };
    change(root, expected, Some(item))
}

pub(crate) fn remove(root: &Path, expected: &Lesson) -> Result<Vec<Lesson>> {
    change(root, Some(expected), None)
}

fn relevant(mut items: Vec<Lesson>, query: &str) -> Vec<Lesson> {
    let text = commitments::normalized(query);
    let words: std::collections::HashSet<_> = text.split_whitespace().collect();
    items.retain(|lesson| {
        let topic = commitments::normalized(&lesson.topic);
        !topic.is_empty() && topic.split_whitespace().all(|word| words.contains(word))
    });
    items.sort_by_key(|lesson| std::cmp::Reverse(lesson.topic.split_whitespace().count()));
    items.truncate(3);
    items
}

pub(super) fn matching(root: &Path, job: &Job) -> Result<Vec<Lesson>> {
    if job.monitor.is_some()
        || job.catch_up.is_some()
        || commitments::is_recap(job)
        || job.work.is_live() && !meeting::manual(job)
    {
        return Ok(Vec::new());
    }
    let query = if job.work.away.is_some() || commitments::is_draft(job) {
        job.work.title.clone()
    } else if meeting::manual(job) {
        format!(
            "{} {}",
            job.work.meeting.as_ref().map_or("", |m| m.title.as_str()),
            meeting::request_title(job)
        )
    } else if let Some(meeting) = &job.work.meeting {
        meeting.title.clone()
    } else {
        format!(
            "{} {}",
            job.work.title,
            job.instructions.last().map_or("", String::as_str)
        )
    };
    Ok(relevant(load(root)?, &query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn instructions_are_scoped_editable_and_never_learn_from_notes() -> Result<()> {
        let first = tempfile::tempdir()?;
        let second = tempfile::tempdir()?;
        let root = first.path();
        let task = Job::new("Analyze TRIAL-to-paid conversion".into(), None, None);
        let saved = save(root, None, "Trial conversion", "Exclude internal accounts.")?;
        let old = saved.first().context("lesson")?;
        assert_eq!(matching(root, &task)?, saved);
        assert!(matching(second.path(), &task)?.is_empty());
        let unrelated = Job::new(
            "Comparison of retrial conversions".into(),
            Some("trial conversion".into()),
            None,
        );
        assert!(matching(root, &unrelated)?.is_empty());
        assert!(save(root, None, "trial-conversion", "Duplicate rule").is_err());
        let updated = save(
            root,
            Some(old),
            "Trial conversion",
            "Compare mature cohorts only.",
        )?;
        assert!(remove(root, old).is_err());
        assert_eq!(matching(root, &task)?, updated);
        remove(root, updated.first().context("updated")?)?;
        assert!(load(root)?.is_empty());
        fs::write(root.join(FILE), "broken")?;
        assert!(save(root, None, "pilot", "Use explicit dates.").is_err());
        assert_eq!(fs::read_to_string(root.join(FILE))?, "broken");
        Ok(())
    }
}
