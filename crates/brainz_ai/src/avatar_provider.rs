use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{LazyLock, RwLock},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum AvatarProvider {
    #[default]
    Codex,
    Claude,
}

static CURRENT: LazyLock<RwLock<AvatarProvider>> = LazyLock::new(|| {
    RwLock::new(load(paths::data_dir()).unwrap_or_else(|_| {
        log::warn!("Could not read the avatar provider preference");
        AvatarProvider::default()
    }))
});

fn load(dir: &Path) -> Result<AvatarProvider> {
    match fs::read(dir.join("avatar-provider.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(AvatarProvider::default()),
        Err(error) => Err(error.into()),
    }
}

impl AvatarProvider {
    pub fn current() -> Self {
        *CURRENT.read().unwrap_or_else(|error| error.into_inner())
    }

    pub fn select(self) -> Result<()> {
        let mut current = CURRENT.write().unwrap_or_else(|error| error.into_inner());
        self.save(paths::data_dir())?;
        *current = self;
        Ok(())
    }

    fn save(self, dir: &Path) -> Result<()> {
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(file.as_file(), &self)?;
        file.persist(dir.join("avatar-provider.json"))
            .context("Save avatar provider")?;
        Ok(())
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude",
        }
    }
}

// Match the existing Brainz Claude ACP account. Do not silently bill an
// inherited API key when a user chose their Claude sign-in.
fn claude_client() -> Command {
    let bundled=paths::data_dir().join("external_agents/registry/npx/claude-acp/node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64/claude");
    let mut command = Command::new(if bundled.is_file() {
        bundled
    } else {
        "claude".into()
    });
    // Claude keys its local account by config path, including on symlinked profiles.
    let config = paths::config_dir().join("claude");
    command
        .env("CLAUDE_CONFIG_DIR", config.canonicalize().unwrap_or(config))
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_AUTOUPDATER", "1");
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_BASE_URL",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "CLAUDE_CODE_USE_BEDROCK",
        "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY",
        "CLAUDECODE",
    ] {
        command.env_remove(key);
    }
    command
}

#[allow(
    clippy::disallowed_methods,
    reason = "a real 8 s cap on the external `claude auth status` process; there is no executor here"
)]
pub async fn claude_signed_in() -> bool {
    let mut command = smol::process::Command::from(claude_client());
    use futures::FutureExt as _;
    let check = async {
        command
            .args(["auth", "status", "--json"])
            .current_dir(std::env::temp_dir())
            .kill_on_drop(true)
            .output()
            .await
    };
    let status = futures::select! {result=check.fuse()=>result,_=smol::Timer::after(std::time::Duration::from_secs(8)).fuse()=>return false};
    status.is_ok_and(|output| {
        output.status.success()
            && serde_json::from_slice::<serde_json::Value>(&output.stdout)
                .is_ok_and(|data| data["loggedIn"] == true && data["authMethod"] == "claude.ai")
    })
}

pub fn claude_command() -> Command {
    let mut command = claude_client();
    command.args([
        "--print",
        "--safe-mode",
        "--no-session-persistence",
        "--system-prompt-snapshot",
        "off",
        "--strict-mcp-config",
        "--tools",
        "",
        "--disable-slash-commands",
        "--no-chrome",
        "--permission-mode",
        "dontAsk",
        "--verbose",
        "--output-format",
        "stream-json",
    ]);
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_defaults_to_codex_and_only_writes_a_preference() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert_eq!(load(dir.path())?, AvatarProvider::Codex);
        AvatarProvider::Claude.save(dir.path())?;
        assert_eq!(load(dir.path())?, AvatarProvider::Claude);
        AvatarProvider::Codex.save(dir.path())?;
        assert_eq!(load(dir.path())?, AvatarProvider::Codex);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}
