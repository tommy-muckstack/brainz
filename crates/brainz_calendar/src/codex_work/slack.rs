//! A human-reviewed Slack draft is separate from every model and worker tool catalog.
use super::{Server, cli};
use crate::dot_work;
use anyhow::{Context as _, Result, ensure};
use serde_json::{Value, json};
use smol::{
    io::{AsyncBufReadExt as _, BufReader},
    process::Stdio,
};
use std::{fs, time::Duration};

const LIST: &str = "slack.slack_list_user_conversations";
const DRAFT: &str = "slack.slack_send_message_draft";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Destination {
    pub label: String,
    id: String,
}

fn valid_id(id: &str, prefixes: &[char]) -> bool {
    (9..=20).contains(&id.len())
        && id.starts_with(prefixes)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn client_link(text: &str) -> Option<(String, String)> {
    let url = dot_work::external(text)?;
    let mut segments = url.path_segments()?;
    if url.host_str()? != "app.slack.com" || segments.next()? != "client" {
        return None;
    }
    let team = segments.next()?;
    let channel = segments.next()?;
    (valid_id(team, &['T']) && valid_id(channel, &['C', 'G', 'D']) && segments.all(str::is_empty))
        .then(|| (team.to_owned(), channel.to_owned()))
}

fn direct(text: &str) -> Option<Destination> {
    let id = if let Some((_, channel)) = client_link(text) {
        channel
    } else if valid_id(text, &['C', 'G', 'D', 'U', 'W']) {
        text.to_owned()
    } else {
        let url = dot_work::external(text)?;
        if !url.host_str()?.ends_with(".slack.com") {
            return None;
        }
        let mut segments = url.path_segments()?;
        let kind = segments.next()?;
        let id = segments.next()?;
        if !segments.all(str::is_empty)
            || !(kind == "archives" && valid_id(id, &['C', 'G', 'D'])
                || kind == "team" && valid_id(id, &['U', 'W']))
        {
            return None;
        }
        id.to_owned()
    };
    Some(Destination {
        label: id.clone(),
        id,
    })
}

enum Action<'a> {
    Find(&'a str),
    Save(&'a Destination, &'a str),
}

impl Action<'_> {
    fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Find(name) => (
                LIST,
                json!({"query":name,"exclude_archived":true,"limit":30}),
            ),
            Self::Save(destination, message) => (
                DRAFT,
                json!({"channel_id":destination.id,"message":message}),
            ),
        }
    }
}

async fn invoke(action: Action<'_>) -> Result<Value> {
    let directory = tempfile::tempdir()?;
    let mut cmd = cli();
    cmd.current_dir(directory.path()).args([
        "app-server",
        "--disable",
        "plugins",
        "--disable",
        "hooks",
    ]);
    let config = match fs::read_to_string(crate::mcp::codex_config_path()) {
        Ok(text) => text.parse::<toml::Table>()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => toml::Table::new(),
        Err(error) => return Err(error.into()),
    };
    ensure!(
        config
            .get("features")
            .and_then(|table| table.get("apps"))
            .and_then(toml::Value::as_bool)
            != Some(false),
        "Apps disabled"
    );
    cmd.args(["--enable", "apps"]);
    if let Some(servers) = config.get("mcp_servers").and_then(toml::Value::as_table) {
        for name in servers.keys() {
            ensure!(
                name != "codex_apps"
                    && name
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')),
                "Check connector settings"
            );
            cmd.arg("-c")
                .arg(format!("mcp_servers.{name}.enabled=false"));
        }
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let lines = BufReader::new(child.stdout.take().context("Missing connector stream")?).lines();
    let mut server = Server {
        child,
        lines,
        sequence: 0,
    };
    server.exchange("initialize",json!({"clientInfo":{"name":"brainz","title":"Brainz","version":"1"},"capabilities":{"experimentalApi":true}}),||Ok(())).await?;
    server.send(json!({"method":"initialized"})).await?;
    let thread=server.exchange("thread/start",json!({"ephemeral":true,"cwd":directory.path(),"sandbox":"read-only","approvalPolicy":"never"}),||Ok(())).await?;
    let id = thread["thread"]["id"].as_str().context("Missing session")?;
    let catalog = server
        .exchange(
            "mcpServerStatus/list",
            json!({"threadId":id,"serverName":"codex_apps","detail":"toolsAndAuthOnly"}),
            || Ok(()),
        )
        .await?;
    let apps = catalog["data"]
        .as_array()
        .and_then(|list| list.iter().find(|entry| entry["name"] == "codex_apps"))
        .context("Apps unavailable")?;
    let (tool, arguments) = action.request();
    ensure!(
        apps["authStatus"] != "notLoggedIn"
            && apps["toolsError"].is_null()
            && apps["tools"][DRAFT].is_object()
            && apps["tools"][tool].is_object(),
        "Connect Slack"
    );
    server
        .exchange(
            "mcpServer/tool/call",
            json!({"threadId":id,"server":"codex_apps","tool":tool,"arguments":arguments}),
            || Ok(()),
        )
        .await
}

#[allow(
    clippy::disallowed_methods,
    reason = "a real 40 s cap on the external Codex process; there is no executor here"
)]
async fn call(action: Action<'_>) -> Result<Value> {
    smol::future::race(invoke(action), async {
        smol::Timer::after(Duration::from_secs(40)).await;
        anyhow::bail!("Slack timeout")
    })
    .await
}

fn channels(response: &Value, name: &str) -> Vec<Destination> {
    let mut matches = Vec::new();
    if response["isError"] == true || response["structuredContent"]["ok"] != true {
        return matches;
    }
    for channel in response["structuredContent"]["channels"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let (Some(id), Some(label)) = (channel["id"].as_str(), channel["name"].as_str()) else {
            continue;
        };
        if channel["is_archived"] == true
            || !valid_id(id, &['C', 'G'])
            || !label.contains(name)
            || !label
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        {
            continue;
        }
        matches.push(Destination {
            label: format!("#{label}"),
            id: id.to_string(),
        });
    }
    matches.sort_by_key(|item| item.label.len());
    matches.truncate(5);
    matches
}

pub(crate) async fn find(input: String) -> Result<Vec<Destination>> {
    let text = input.trim();
    if let Some(destination) = direct(text) {
        return Ok(vec![destination]);
    }
    let name = text.trim_start_matches('#').to_lowercase();
    ensure!(
        (2..=80).contains(&name.len())
            && name
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.')),
        "Enter a channel name, Slack channel link or DM link."
    );
    let response = call(Action::Find(&name))
        .await
        .map_err(|_| anyhow::anyhow!("Connect Slack in your Codex apps and retry."))?;
    ensure!(
        response["isError"] != true,
        "Check your Slack connection in Codex apps."
    );
    let matches = channels(&response, &name);
    ensure!(
        !matches.is_empty(),
        "No matching channels. Paste a Slack channel or DM link."
    );
    Ok(matches)
}

fn saved(response: Value, destination: &Destination) -> Result<String> {
    if response["isError"] == true && response.to_string().contains("attached_draft_exists") {
        anyhow::bail!("A draft already exists. Check Slack’s Drafts & Sent.");
    }
    let payload = if response["structuredContent"].is_object() {
        response["structuredContent"].clone()
    } else {
        response["content"][0]["text"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    };
    if response["isError"] != true
        && payload["ok"] != false
        && let Some((team, channel)) = payload["channel_link"].as_str().and_then(client_link)
        && (channel == destination.id
            || (destination.id.starts_with(['U', 'W']) && channel.starts_with('D')))
    {
        return Ok(format!("slack://channel?team={team}&id={channel}"));
    }
    anyhow::bail!("Draft unconfirmed. Check Slack’s Drafts & Sent before retrying.")
}

pub(crate) async fn save(destination: Destination, message: String) -> Result<String> {
    ensure!(
        !message.trim().is_empty() && message.chars().count() <= 40000,
        "Check the message length."
    );
    let response = call(Action::Save(&destination, &message))
        .await
        .map_err(|_| {
            anyhow::anyhow!("Check your Slack connection and Drafts & Sent before retrying.")
        })?;
    saved(response, &destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_user_selected_destinations_and_unsent_drafts() -> Result<()> {
        let offer = json!({"structuredContent":{"ok":true,"channels":[
            {"name":"test-one","id":"C12345678"},{"name":"test","id":"C98765432"},
            {"name":"gone-test","id":"C11111111","is_archived":true},{"name":"other","id":"C12345677"}]}});
        let results = channels(&offer, "test");
        assert_eq!(results.len(), 2);
        let first = results.first().context("first")?;
        assert_eq!(first.label, "#test");
        assert_eq!(
            Action::Save(first, "Review").request(),
            (
                "slack.slack_send_message_draft",
                json!({"channel_id":"C98765432","message":"Review"})
            )
        );
        assert!(direct("https://slack.com.bad/archives/C12345678").is_none());
        assert!(direct("https://team.slack.com/archives/C12345678/p123").is_none());
        assert!(direct("https://app.slack.com/client/T12345678/D12345678").is_some());
        assert!(
            saved(
                json!({"isError":true,"content":[{"text":"attached_draft_exists"}]}),
                first
            )
            .is_err()
        );
        assert!(saved(json!({"structuredContent":{"channel_link":"https://app.slack.com/client/T12345678/C12345678"}}),first).is_err());
        assert_eq!(
            saved(
                json!({"content":[{"text":r#"{"channel_link":"https://app.slack.com/client/T12345678/C98765432"}"#}]}),
                first
            )?,
            "slack://channel?team=T12345678&id=C98765432"
        );
        Ok(())
    }
}
