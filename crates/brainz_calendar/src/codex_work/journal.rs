//! A private log of finished agent work, kept in the brain's `Agent log`
//! folder. Git's local exclude file keeps it out of commits, so it never
//! syncs to GitHub, and nothing tracked changes to make that so.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use chrono::Local;

use super::{Job, proactive::Origin};

pub(crate) const FOLDER: &str = "Agent log";

fn file_name(title: &str, id: uuid::Uuid) -> String {
    let mut name: String = title
        .chars()
        .map(|c| match c {
            '/' | ':' | '\\' | '\n' | '\r' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(80)
        .collect();
    name = name.trim().trim_start_matches('.').to_owned();
    if name.is_empty() {
        name = "Task".into();
    }
    let short: String = id.simple().to_string().chars().take(8).collect();
    format!("{name} · {short}.md")
}

/// The saved file for `id`, if one was written, newest day first.
pub(crate) fn find(brain: &Path, id: uuid::Uuid) -> Option<PathBuf> {
    let short: String = id.simple().to_string().chars().take(8).collect();
    let suffix = format!(" · {short}.md");
    let mut days: Vec<_> = fs::read_dir(brain.join(FOLDER))
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    days.sort();
    days.into_iter().rev().find_map(|day| {
        fs::read_dir(day)
            .ok()?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(&suffix))
            })
    })
}

/// Adds the log folder to `.git/info/exclude` when the brain is a repository.
fn exclude(brain: &Path) -> Result<()> {
    let git = brain.join(".git");
    if !git.is_dir() {
        return Ok(());
    }
    let info = git.join("info");
    fs::create_dir_all(&info)?;
    let path = info.join("exclude");
    let rule = format!("/{FOLDER}/");
    let existing = fs::read_to_string(&path).unwrap_or_default();
    if existing.lines().any(|line| line.trim() == rule) {
        return Ok(());
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        writeln!(file)?;
    }
    writeln!(file, "{rule}")?;
    Ok(())
}

fn kind(job: &Job) -> &'static str {
    match &job.automatic {
        Some(Origin::Meeting(_)) => "Meeting brief",
        Some(Origin::FollowUp(..)) => "Follow-up draft",
        None if job.connector_task => "Task with connected tools",
        None => "Task",
    }
}

pub(super) fn render(job: &Job) -> String {
    let work = &job.work;
    let mut text = format!("# {}\n\n", work.title.trim());
    text.push_str(&format!(
        "- When: {}\n- Agent: {}\n- Kind: {}\n",
        work.updated_at
            .with_timezone(&Local)
            .format("%Y-%m-%d %-I:%M %p"),
        work.worker
            .clone()
            .unwrap_or_else(|| job.provider.name().to_owned()),
        kind(job),
    ));
    if let Some(project) = &work.project_id {
        text.push_str(&format!("- Project: {project}\n"));
    }
    if job.revision > 0 {
        text.push_str(&format!("- Revisions: {}\n", job.revision));
    }
    if !job.instructions.is_empty() {
        text.push_str("\n## Asked\n\n");
        for instruction in &job.instructions {
            text.push_str(instruction.trim());
            text.push_str("\n\n");
        }
    }
    if let Some(note) = job.note.as_deref().filter(|note| !note.trim().is_empty()) {
        text.push_str("## Given\n\n");
        text.push_str(note.trim());
        text.push_str("\n\n");
    }
    text.push_str("## Result\n\n");
    text.push_str(
        work.edited_result
            .as_deref()
            .or(work.result.as_deref())
            .unwrap_or(&work.milestone)
            .trim(),
    );
    text.push('\n');
    text
}

/// Writes or rewrites the log entry for a finished job.
pub(super) fn record(brain: &Path, job: &Job) -> Result<PathBuf> {
    exclude(brain).context("Could not keep the agent log out of git")?;
    let path = match find(brain, job.work.id) {
        Some(path) => path,
        None => {
            let day = brain
                .join(FOLDER)
                .join(Local::now().format("%Y-%m-%d").to_string());
            fs::create_dir_all(&day)?;
            day.join(file_name(&job.work.title, job.work.id))
        }
    };
    let file = tempfile::NamedTempFile::new_in(path.parent().context("log folder")?)?;
    fs::write(file.path(), render(job))?;
    file.persist(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_work_is_logged_and_kept_out_of_git() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let brain = folder.path();
        fs::create_dir_all(brain.join(".git/info"))?;
        fs::write(brain.join(".git/info/exclude"), "# local\n*.tmp")?;
        let mut job = Job::new("Prepare me".into(), Some("Meeting: Sync".into()), None);
        job.work.title = "Brief · Weekly sync / growth".into();
        job.automatic = Some(Origin::Meeting("key".into()));
        job.update(crate::dot_work::Status::Ready, "Done");
        job.work.result = Some("Ship Friday.".into());
        let path = record(brain, &job)?;
        assert!(path.starts_with(brain.join(FOLDER)));
        assert!(
            path.to_string_lossy()
                .contains("Brief · Weekly sync - growth · ")
        );
        let text = fs::read_to_string(&path)?;
        assert!(text.contains("- Kind: Meeting brief") && text.contains("Ship Friday."));
        assert!(text.contains("## Given\n\nMeeting: Sync"));
        job.work.result = Some("Ship Monday.".into());
        assert_eq!(record(brain, &job)?, path);
        assert!(fs::read_to_string(&path)?.contains("Ship Monday."));
        assert_eq!(find(brain, job.work.id), Some(path));
        let exclude = fs::read_to_string(brain.join(".git/info/exclude"))?;
        assert_eq!(exclude, "# local\n*.tmp\n/Agent log/\n");
        Ok(())
    }
}
