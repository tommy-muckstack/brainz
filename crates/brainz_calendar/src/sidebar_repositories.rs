//! Extra repositories are a preference on this Mac. A checked-out repository
//! cannot ask Brainz to open another directory by supplying its own config.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::Result;

use crate::{brain_config::BrainConfig, github_sync::run};

type Stacks = BTreeMap<PathBuf, Vec<PathBuf>>;
static LOCK: Mutex<()> = Mutex::new(());

fn location() -> PathBuf {
    paths::data_dir().join("sidebar-repositories.json")
}

fn load(file: &Path) -> Result<Stacks> {
    match fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Stacks::new()),
        Err(error) => Err(error.into()),
    }
}

pub fn saved(primary: &Path) -> Result<Vec<PathBuf>> {
    Ok(load(&location())?.remove(primary).unwrap_or_default())
}

pub fn set_attached(primary: &Path, path: &Path, attached: bool) -> Result<()> {
    let _guard = LOCK
        .lock()
        .map_err(|_| anyhow::anyhow!("Repository list unavailable"))?;
    let file = location();
    let mut stacks = load(&file)?;
    let stack = stacks.entry(primary.to_owned()).or_default();
    if attached && path != primary && !stack.iter().any(|item| item == path) {
        stack.push(path.to_owned());
    } else if !attached {
        stack.retain(|item| item != path);
    }
    fs::create_dir_all(paths::data_dir())?;
    let mut temp = tempfile::NamedTempFile::new_in(paths::data_dir())?;
    serde_json::to_writer_pretty(temp.as_file_mut(), &stacks)?;
    temp.persist(file)?;
    Ok(())
}

/// Run on a background thread. A plain subfolder inherits the parent's
/// remotes from Git, so verify the repository boundary before querying Git.
pub fn repository_root(path: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(path).ok()?;
    let marker = fs::symlink_metadata(root.join(".git")).ok()?;
    if !(marker.is_file() || marker.is_dir()) {
        return None;
    }
    let prefix = run(&root, "git", &["rev-parse", "--show-prefix"]).ok()?;
    prefix.is_empty().then_some(root)
}

pub fn sync_label(path: &Path, primary: bool) -> Option<&'static str> {
    let repo = repository_root(path)?;
    let remotes = run(&repo, "git", &["remote"]).ok()?;
    Some(if remotes.is_empty() {
        "Local only"
    } else if !BrainConfig::load(&repo).sync {
        "Sync off"
    } else if primary && remotes.lines().any(|name| name == "origin") {
        "Primary"
    } else {
        "Manual sync"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brainz_nested_repository_has_independent_sync() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let parent = dir.path();
        let child = parent.join("personal");
        fs::create_dir(&child)?;
        run(parent, "git", &["init", "-q"])?;
        run(
            parent,
            "git",
            &["remote", "add", "origin", "https://example.invalid/notes"],
        )?;
        assert_eq!(sync_label(parent, true), Some("Primary"));
        assert_eq!(sync_label(&child, false), None);
        run(&child, "git", &["init", "-q"])?;
        assert_eq!(sync_label(&child, false), Some("Local only"));
        run(
            &child,
            "git",
            &["remote", "add", "origin", "https://example.invalid/private"],
        )?;
        assert_eq!(sync_label(&child, false), Some("Manual sync"));
        Ok(())
    }
}
