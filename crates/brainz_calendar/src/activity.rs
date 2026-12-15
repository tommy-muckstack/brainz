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
struct Entry {
    at: DateTime<Utc>,
    provider: String,
    action: String,
    task: Option<Uuid>,
    text: String,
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
    let entry = Entry {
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

pub fn read(root: &Path) -> Result<String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let events = load(&file(root))?;
    if events.is_empty() {
        return Ok("No activity for this Brain yet.".into());
    }
    let mut lines = Vec::new();
    for event in events.into_iter().rev() {
        let time = event
            .at
            .with_timezone(&Local)
            .format("%b %-d  ·  %-I:%M %p");
        let suffix = event
            .task
            .map(|id| format!("  ·  #{}", &id.to_string()[..8]))
            .unwrap_or_default();
        let detail = if event.text.is_empty() {
            String::new()
        } else {
            format!("\n{}", event.text)
        };
        lines.push(format!(
            "{time}  ·  {}  ·  {}{suffix}{detail}",
            event.provider, event.action
        ));
    }
    Ok(lines.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(read(&bridge)?.contains("sample question?"));
        assert!(!read(&other)?.contains("sample question?"));
        assert!(!root.exists() && !bridge.exists());
        clear(&bridge)?;
        assert!(!read(&root)?.contains("sample question?"));
        assert!(read(&other)?.contains("other job"));
        Ok(())
    }
}
