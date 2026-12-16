//! Personal avatar activity, separate from the synced Brain and bridge folders.
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

const LIMIT: usize = 500;
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
pub(crate) struct Entry {
    pub at: DateTime<Utc>,
    pub provider: String,
    pub action: String,
    pub task: Option<Uuid>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_slot: Option<usize>,
}

fn file(root: &Path) -> PathBuf {
    if let Some(route) = root.parent()
        && matches!(
            route.file_name().and_then(|n| n.to_str()),
            Some("codex" | "workspaces")
        )
        && let (Some(base), Some(key)) = (route.parent(), root.file_name())
    {
        return base.join("activity").join(key).join("events.json");
    }
    root.join("activity/events.json")
}

fn load(path: &Path) -> Result<Vec<Entry>> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

fn append(path: &Path, event: Entry) -> Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = path.parent().expect("activity folder");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(dir)?;
    let mut events = load(path)?;
    events.push(event);
    events.drain(..events.len().saturating_sub(LIMIT));
    let pending = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(pending.as_file(), &events)?;
    pending.persist(path)?;
    Ok(())
}

pub fn record(root: &Path, provider: &str, action: &str, task: Option<Uuid>, text: &str) {
    record_worker(root, provider, action, task, text, None)
}

pub fn record_worker(
    root: &Path,
    provider: &str,
    action: &str,
    task: Option<Uuid>,
    text: &str,
    worker_slot: Option<usize>,
) {
    let entry = Entry {
        worker_slot,
        at: Utc::now(),
        provider: provider.into(),
        action: action.into(),
        task,
        text: text.chars().take(8000).collect(),
    };
    if append(&file(root), entry).is_err() {
        log::warn!("Could not save local avatar activity");
    }
}

pub fn clear(root: &Path) -> Result<()> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    match fs::remove_file(file(root)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => Ok(result?),
    }
}

pub(crate) struct Group {
    pub latest: Entry,
    pub earlier: Vec<Entry>,
    pub worker_slot: Option<usize>,
}

impl Group {
    pub fn detail(&self) -> String {
        let mut lines = Vec::new();
        if let Some(id) = self.latest.task {
            lines.push(format!("Task {id}"));
        }
        let mut previous = None;
        for event in self
            .earlier
            .iter()
            .rev()
            .chain(std::iter::once(&self.latest))
        {
            let time = event
                .at
                .with_timezone(&Local)
                .format("%b %-d  ·  %-I:%M:%S %p");
            lines.push(format!(
                "{time}  ·  {}  ·  {}",
                event.provider, event.action
            ));
            if !event.text.is_empty() && previous != Some(&event.text) {
                lines.push(event.text.clone());
                previous = Some(&event.text);
            }
        }
        lines.join("\n\n")
    }
}

pub(crate) fn read(root: &Path) -> Result<Vec<Group>> {
    let events = {
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        load(&file(root))?
    };
    let mut tasks = std::collections::HashMap::<Uuid, usize>::new();
    let mut groups = Vec::<Group>::new();
    for event in events.into_iter().rev() {
        if let Some(id) = event.task {
            if let Some(group) = tasks.get(&id).and_then(|index| groups.get_mut(*index)) {
                group.worker_slot = group.worker_slot.or(event.worker_slot);
                group.earlier.push(event);
                continue;
            }
            tasks.insert(id, groups.len());
        }
        groups.push(Group {
            worker_slot: event.worker_slot,
            latest: event,
            earlier: Vec::new(),
        });
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_groups_by_id_and_keeps_unassigned_entries_separate() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let id = Some(Uuid::new_v4());
        record(root, "Codex", "Queued", id, "Meeting prep");
        record_worker(root, "Codex", "Working", id, "Meeting prep", Some(2));
        record(root, "Codex", "Asked", None, "One");
        record(root, "Codex", "Asked", None, "Two");
        record(root, "Codex", "Ready", id, "Meeting prep");
        let groups = read(root)?;
        assert_eq!(groups.len(), 3);
        let group = groups.first().expect("latest");
        assert_eq!(group.worker_slot, Some(2));
        assert_eq!(group.latest.action, "Ready");
        assert_eq!(group.earlier.len(), 2);
        assert_eq!(group.detail().matches("Meeting prep").count(), 1);
        assert!(
            groups
                .last()
                .is_some_and(|group| group.worker_slot.is_none())
        );
        let old: Entry = serde_json::from_str(
            r#"{"at":"2026-12-01T00:00:00Z","provider":"Claude","task":null,"text":"old","action":"Asked"}"#,
        )?;
        assert!(old.worker_slot.is_none());
        Ok(())
    }

    #[test]
    fn activity_is_private_shared_across_routes_and_scoped_to_one_brain() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("codex/one");
        let bridge = dir.path().join("workspaces/one");
        let other = dir.path().join("codex/two");
        record(&root, "Claude", "Asked", None, "sample question?");
        record(&other, "Codex", "Working", None, "other job");
        assert_eq!(fs::metadata(file(&root))?.permissions().mode() & 0o077, 0);
        assert!(
            read(&bridge)?
                .iter()
                .any(|group| group.detail().contains("sample question?"))
        );
        assert!(
            !read(&other)?
                .iter()
                .any(|group| group.detail().contains("sample question?"))
        );
        assert!(!root.exists() && !bridge.exists());
        clear(&bridge)?;
        assert!(
            !read(&root)?
                .iter()
                .any(|group| group.detail().contains("sample question?"))
        );
        assert!(
            read(&other)?
                .iter()
                .any(|group| group.detail().contains("other job"))
        );
        Ok(())
    }
}
