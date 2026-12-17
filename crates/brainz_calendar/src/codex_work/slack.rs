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
    Profile,
    Upload(usize),
    Complete(&'a str),
    WithImage(&'a str, &'a str, &'a str),
    Find(&'a str),
    Save(&'a Destination, &'a str),
}

impl Action<'_> {
    fn request(&self) -> (&'static str, Value) {
        match self {
            Self::Profile => ("slack.slack_read_user_profile", json!({})),
            Self::Upload(size) => (
                "slack.slack_get_file_upload_url",
                json!({"filename":"Brainz-review.png","content_length":size}),
            ),
            Self::Complete(file) => (
                "slack.slack_complete_file_upload",
                json!({"file_id":file,"title":"Brainz review"}),
            ),
            Self::WithImage(id, message, file) => (
                DRAFT,
                json!({"channel_id":id,"message":message,"file_ids":[file]}),
            ),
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

struct Connection {
    _directory: tempfile::TempDir,
    server: Server,
    id: String,
    tools: Value,
}

async fn connect() -> Result<Connection> {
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
    ensure!(
        apps["authStatus"] != "notLoggedIn"
            && apps["toolsError"].is_null()
            && apps["tools"][DRAFT].is_object(),
        "Connect Slack"
    );
    Ok(Connection {
        _directory: directory,
        server,
        id: id.to_owned(),
        tools: apps["tools"].clone(),
    })
}

impl Connection {
    async fn invoke(&mut self, action: Action<'_>) -> Result<Value> {
        let (tool, arguments) = action.request();
        ensure!(self.tools[tool].is_object(), "Slack tool unavailable");
        let id = &self.id;
        self.server
            .exchange(
                "mcpServer/tool/call",
                json!({"threadId":id,"server":"codex_apps","tool":tool,"arguments":arguments}),
                || Ok(()),
            )
            .await
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "a real 40 s cap on the external Codex process; there is no executor here"
)]
async fn call(action: Action<'_>) -> Result<Value> {
    smol::future::race(async { connect().await?.invoke(action).await }, async {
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

fn directory_matches(directory: &str, input: &str) -> Vec<Destination> {
    let mut results = Vec::new();
    let query = input.trim().trim_start_matches('@');
    if query.is_empty() || query.starts_with('#') {
        return results;
    }
    for row in directory.lines() {
        let fields = row
            .trim()
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect::<Vec<_>>();
        let [name, handle, id, _, _, _] = fields.as_slice() else {
            continue;
        };
        if valid_id(id, &['U', 'W'])
            && !name.is_empty()
            && name.len() <= 80
            && handle.len() <= 64
            && (handle.trim_start_matches('@').eq_ignore_ascii_case(query)
                || !input.trim().starts_with('@')
                    && (name.eq_ignore_ascii_case(query)
                        || name
                            .split_whitespace()
                            .next()
                            .is_some_and(|first| first.eq_ignore_ascii_case(query))))
        {
            results.push(Destination {
                label: format!("{name} · {handle} · {id}"),
                id: id.to_string(),
            });
        }
    }
    results
}

pub(crate) async fn find_in(
    brain: Option<&std::path::Path>,
    input: String,
) -> Result<Vec<Destination>> {
    if direct(input.trim()).is_none()
        && !input.trim().starts_with('#')
        && let Some(people) =
            brain.and_then(|brain| super::super::proactive::read(&brain.join("PEOPLE.md")))
    {
        let matches = directory_matches(&people, &input);
        if !matches.is_empty() {
            return Ok(matches);
        }
    }
    ensure!(
        !input.trim().starts_with('@'),
        "No verified handle. Paste a Slack profile or DM link."
    );
    find(input).await
}

#[test]
fn ambiguous_first_names_require_a_destination_choice() {
    let people = "| Alex Bird | @bird | U12345678 | | | |\n| Alex West | @west | W12345678 | | | |\n| Alex | @invalid | C12345678 | | | |";
    assert_eq!(directory_matches(people, "Alex").len(), 2);
    assert_eq!(directory_matches(people, "@west").len(), 1);
    assert!(directory_matches(people, "@al").is_empty());
    assert!(directory_matches(people, "#bird").is_empty());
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

fn payload(response: &Value) -> Result<Value> {
    ensure!(response["isError"] != true, "Slack unavailable");
    if response["structuredContent"].is_object() {
        return Ok(response["structuredContent"].clone());
    }
    let text = response["content"][0]["text"]
        .as_str()
        .context("Missing response")?;
    Ok(serde_json::from_str(text).unwrap_or_else(|_| json!({"result":text})))
}

fn own_profile(data: &Value) -> Result<(String, String)> {
    let line = |label: &str| {
        data["result"]
            .as_str()?
            .lines()
            .find_map(|line| line.strip_prefix(label))
            .map(str::trim)
    };
    let user = &data["user"];
    let id = user["id"]
        .as_str()
        .or_else(|| line("User ID:"))
        .context("Missing Slack user")?;
    let name = user["name"]
        .as_str()
        .or_else(|| line("Username:"))
        .context("Missing Slack username")?
        .trim_start_matches('@');
    ensure!(
        valid_id(id, &['U', 'W'])
            && !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-')),
        "Invalid profile"
    );
    Ok((id.into(), name.into()))
}

// This private pipe accepts a reviewed DM link, never a public channel, file ID or API method.
#[derive(Default)]
struct Review {
    connection: Option<Connection>,
    profile: Option<(String, String)>,
    direct_message: Option<String>,
    upload: Option<String>,
}

impl Review {
    async fn call(&mut self, action: Action<'_>) -> Result<Value> {
        if self.connection.is_none() {
            self.connection = Some(connect().await?);
        }
        self.connection
            .as_mut()
            .context("Slack connection unavailable")?
            .invoke(action)
            .await
    }

    async fn step(&mut self, request: &Value) -> Result<Value> {
        match request["step"].as_str() {
            Some("profile") => {
                *self = Self::default();
                let (id, name) = own_profile(&payload(&self.call(Action::Profile).await?)?)?;
                self.profile = Some((id.clone(), name.clone()));
                if request["settings"] == true {
                    self.connection = None;
                }
                Ok(json!({"id":id,"name":name}))
            }
            Some("upload") => {
                ensure!(
                    self.profile.is_some() && self.upload.is_none(),
                    "Review the account"
                );
                if let Some(link) = request["dm"].as_str().filter(|link| !link.is_empty()) {
                    let channel = direct(link)
                        .filter(|item| item.id.starts_with('D'))
                        .context("Invalid DM")?;
                    self.direct_message = Some(channel.id);
                }
                let length = request["size"]
                    .as_u64()
                    .filter(|n| (1..=32_000_000).contains(n))
                    .context("Invalid image")?;
                let data = payload(&self.call(Action::Upload(length as usize)).await?)?;
                let file = data["file_id"]
                    .as_str()
                    .filter(|id| valid_id(id, &['F']))
                    .context("Missing file")?;
                let url = data["upload_url"].as_str().context("No upload URL")?;
                ensure!(
                    dot_work::external(url).is_some_and(|parsed| parsed.scheme() == "https"
                        && parsed.host_str() == Some("files.slack.com")),
                    "Invalid upload"
                );
                self.upload = Some(file.to_owned());
                Ok(json!({"url":url}))
            }
            Some("draft") => {
                let (id, name) = self.profile.take().context("No account")?;
                let file = self.upload.take().context("No file")?;
                let message = request["message"]
                    .as_str()
                    .filter(|m| (1..=5000).contains(&m.len()))
                    .context("Invalid draft")?;
                ensure!(
                    own_profile(&payload(&self.call(Action::Profile).await?)?)?
                        == (id.clone(), name),
                    "Slack account changed"
                );
                let id = self.direct_message.take().unwrap_or(id);
                let complete = payload(&self.call(Action::Complete(&file)).await?)?;
                ensure!(complete["ok"] != false, "Upload failed");
                let response = self.call(Action::WithImage(&id, message, &file)).await?;
                self.connection = None;
                if response["isError"] == true
                    && response.to_string().contains("attached_draft_exists")
                {
                    return Ok(json!({"exists":true}));
                }
                let link = saved(
                    response,
                    &Destination {
                        id,
                        label: String::new(),
                    },
                )?;
                Ok(json!({"link":link}))
            }
            _ => anyhow::bail!("Invalid demo request"),
        }
    }
}

pub(crate) async fn review_pipe(child: &mut smol::process::Child) -> Result<()> {
    use futures::StreamExt as _;
    use smol::io::AsyncWriteExt as _;
    let mut lines = BufReader::new(child.stdout.take().context("Missing pipe")?).lines();
    let mut input = child.stdin.take().context("Missing reply pipe")?;
    let mut review = Review::default();
    while let Some(line) = lines.next().await {
        let line = line?;
        ensure!(line.len() < 16000, "Invalid demo request");
        let request: Value = serde_json::from_str(&line)?;
        let result = match review.step(&request).await {
            Ok(value) => value,
            Err(_) => json!({"error":true}),
        };
        input.write_all(format!("{result}\n").as_bytes()).await?;
    }
    Ok(())
}

#[test]
fn image_draft_never_shares_a_file_or_posts_a_message() -> Result<()> {
    let profile = json!({"result":"User ID: U12345678\nUsername: demo_user\n"});
    assert_eq!(
        own_profile(&profile)?,
        ("U12345678".into(), "demo_user".into())
    );
    assert!(own_profile(&json!({"result":"Username: demo_user"})).is_err());
    let (method, params) = Action::Complete("F12345678").request();
    assert_eq!(method, "slack.slack_complete_file_upload");
    assert!(params.get("channel_id").is_none());
    let (method, params) = Action::WithImage("U12345678", "Review", "F12345678").request();
    assert_eq!(method, DRAFT);
    assert_eq!(params["file_ids"], json!(["F12345678"]));
    Ok(())
}
