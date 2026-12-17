//! Optional companion setup. Only used after an explicit connection in Integrations.
use crate::brain_config::BrainConfig;
use anyhow::{Context as _, Result};
use std::path::{Path, PathBuf};
/// Folder name under the home directory when `brainz.toml` says nothing.
pub const DEFAULT_ROOT: &str = "MyManBrain";
/// Env var My Man's companion servers read for the folder.
pub const ROOT_ENV: &str = "MYMAN_BRAIN_ROOT";
pub const TOKEN_ENV: &str = "MYMAN_AGENT_TOKEN";
pub const MACHINE_ENV: &str = "MYMAN_MACHINE_ID";
/// Name of the read connector in the hosted catalog.
pub const READ_CONNECTOR: &str = "myman";
/// Name of the app-actions connector in the hosted catalog.
pub const ACTIONS_CONNECTOR: &str = "myman-actions";
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MyMan {
    pub root: PathBuf,
}

impl MyMan {
    /// The configured or default folder, only when it is really there.
    pub fn detect(config: &BrainConfig) -> Option<Self> {
        let root = match &config.myman.root {
            Some(root) => expand_home(root),
            None => util::paths::home_dir().join(DEFAULT_ROOT),
        };
        root.join("catalog.json").is_file().then_some(Self { root })
    }

    /// The folder for the brain open at `workspace_root`, or the default
    /// one when no brain is open, for the connectors.
    pub fn detect_for(workspace_root: Option<&Path>) -> Option<Self> {
        let config = workspace_root.map(BrainConfig::load).unwrap_or_default();
        Self::detect(&config)
    }

    /// Whether this My Man ships the bundled MCP companion the connectors
    /// launch (1.1.9x and later).
    pub fn has_companion(&self) -> bool {
        self.root.join("tools/server.mjs").is_file()
    }
}
fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/") {
        util::paths::home_dir().join(rest)
    } else if path == "~" {
        util::paths::home_dir().to_path_buf()
    } else {
        PathBuf::from(path)
    }
}

/// The machine id My Man's agent registry holds, read from its own
/// Application Support folder so the user never has to copy it.
pub fn machine_id() -> Option<String> {
    let path = util::paths::home_dir()
        .join("Library/Application Support/MyMan/AgentIdentity/identities.json");
    let text = std::fs::read_to_string(path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    json.get("machineID")
        .and_then(|value| value.as_str())
        .map(str::to_owned)
}

/// Registration data only. Connector JSON and TOML can be copied or backed up.
pub fn companion_env(root: &Path) -> Vec<(String, String)> {
    let mut env = vec![(ROOT_ENV.to_owned(), root.to_string_lossy().into_owned())];
    if let Some(machine) = machine_id() {
        env.push((MACHINE_ENV.to_owned(), machine));
    }
    env
}

fn token_path() -> PathBuf {
    paths::config_dir().join("myman-agent-token")
}

/// The credential My Man issues for Brainz itself at launch (1.1.108+),
/// in a file only this login can read; no paste needed.
fn issued_credential_path() -> PathBuf {
    util::paths::home_dir().join("Library/Application Support/MyMan/AgentIdentity/brainz.env")
}

/// The credential: the one My Man issued for Brainz when it has, else the
/// one pasted from My Man's Settings → Agents, if any.
pub fn saved_token() -> Option<String> {
    let issued = std::fs::read_to_string(issued_credential_path())
        .ok()
        .and_then(|text| token_from_env_file(&text));
    #[cfg(target_os = "macos")]
    {
        use util::ResultExt as _;
        let pasted = crate::connector_secrets::load(&token_path())
            .log_err()
            .flatten();
        issued.or(pasted)
    }
    #[cfg(not(target_os = "macos"))]
    issued.or_else(|| {
        std::fs::read_to_string(token_path())
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    })
}

/// `MYMAN_AGENT_TOKEN=…` out of a `KEY=VALUE` file.
fn token_from_env_file(text: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.trim().split_once('='))
        .find(|(key, _)| key.trim() == TOKEN_ENV)
        .map(|(_, value)| value.trim().trim_matches('"').to_owned())
        .filter(|value| !value.is_empty())
}

/// Stores the credential, owner-readable only.
pub fn save_token(token: &str) -> Result<()> {
    let token = token.trim();
    anyhow::ensure!(!token.is_empty(), "paste the credential first");
    let path = token_path();
    #[cfg(target_os = "macos")]
    {
        crate::connector_secrets::save(&path, token)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, format!("{token}\n"))
            .with_context(|| format!("writing {}", path.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
                .with_context(|| format!("restricting {}", path.display()))?;
        }
        Ok(())
    }
}

// The actions connector needs a token in its process environment. Store only the
// approved executable and script identities so config edits cannot redirect it.
#[cfg(target_os = "macos")]
mod actions {
    use super::*;
    use sha2::{Digest as _, Sha256};
    use std::{fs, io::Write as _, os::unix::process::CommandExt as _};

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Launch {
        node: PathBuf,
        root: PathBuf,
        digest: String,
    }

    fn pinned() -> PathBuf {
        paths::config_dir().join("myman-actions.json")
    }

    fn digest(node: &Path, root: &Path) -> Result<String> {
        let mut hash = Sha256::new();
        for file in [node, &root.join("tools/app-server.mjs")] {
            let path = file.canonicalize()?;
            anyhow::ensure!(
                path == file && path.is_file(),
                "Check the MyMan installation"
            );
            hash.update(Sha256::digest(fs::read(file)?));
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    pub(crate) fn register(root: &Path) -> Result<()> {
        let root = root.canonicalize()?;
        let search = std::env::var_os("PATH").unwrap_or_default();
        let node = std::env::split_paths(&search)
            .chain([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ])
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("node"))
            .find(|bin| bin.is_file())
            .context("Install Node.js to connect MyMan actions")?
            .canonicalize()?;
        let digest = digest(&node, &root)?;
        fs::create_dir_all(paths::config_dir())?;
        let mut temp = tempfile::NamedTempFile::new_in(paths::config_dir())?;
        temp.write_all(&serde_json::to_vec(&Launch { node, root, digest })?)?;
        temp.persist(pinned())?;
        Ok(())
    }

    pub fn run() -> Result<()> {
        let launch: Launch = serde_json::from_slice(&fs::read(pinned())?)?;
        anyhow::ensure!(
            digest(&launch.node, &launch.root)? == launch.digest,
            "MyMan or Node changed. Reconnect MyMan actions."
        );
        let mut command = std::process::Command::new(launch.node);
        command
            .env_clear()
            .env("HOME", paths::home_dir())
            .env("PATH", "/usr/bin:/bin")
            .envs(companion_env(&launch.root))
            .current_dir(&launch.root)
            .arg(launch.root.join("tools/app-server.mjs"));
        if let Some(token) = saved_token() {
            command.env(TOKEN_ENV, token);
        }
        Err(command.exec().into())
    }

    #[test]
    fn changed_companion_needs_new_approval() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let node = root.join("node");
        let script = root.join("tools/app-server.mjs");
        fs::create_dir(root.join("tools"))?;
        fs::write(&node, "fixture")?;
        fs::write(&script, "original")?;
        let approved = digest(&node, &root)?;
        fs::write(&script, "modified")?;
        assert_ne!(approved, digest(&node, &root)?);
        Ok(())
    }
}
#[cfg(target_os = "macos")]
pub(crate) use actions::register as register_actions;
#[cfg(target_os = "macos")]
pub use actions::run as run_actions;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issued_credential_file_yields_the_token() {
        assert_eq!(
            token_from_env_file("MYMAN_AGENT_TOKEN=abc123==\nMYMAN_MACHINE_ID=X\n").as_deref(),
            Some("abc123==")
        );
        assert!(token_from_env_file("MYMAN_MACHINE_ID=X\n").is_none());
        assert!(token_from_env_file("MYMAN_AGENT_TOKEN=\n").is_none());
    }
}
