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
const SEND: &str = "slack.slack_send_message";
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
    FindMember(&'a str),
    Member(&'a str),
    Upload(usize),
    Complete(&'a str),
    WithImage(&'a str, &'a str, &'a str),
    Thread(&'a str, &'a str),
    ThreadPage(&'a str, &'a str, Option<&'a str>),
    Find(&'a str),
    Save(&'a Destination, &'a str),
    Send(&'a Destination, &'a str),
}

impl Action<'_> {
    fn request(&self) -> (&'static str, Value) {
        match self {
            Self::FindMember(email) => (
                "slack.slack_search_users",
                json!({"keywords":[email],"natural_language_query":"","limit":2,"response_format":"detailed"}),
            ),
            Self::Member(id) => (
                "slack.slack_read_user_profile",
                json!({"user_id":id,"response_format":"detailed"}),
            ),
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
            Self::ThreadPage(channel, parent, cursor) => {
                let mut args = json!({"channel_id":channel,"message_ts":parent,"limit":100,"include_structured_content":true});
                if let Some(cursor) = cursor {
                    args["cursor"] = json!(cursor);
                }
                ("slack.slack_read_thread", args)
            }
            Self::Thread(channel, parent) => (
                "slack.slack_read_thread",
                json!({"channel_id":channel,"message_ts":parent,"limit":50,"response_format":"concise"}),
            ),
            Self::Find(name) => (
                LIST,
                json!({"query":name,"exclude_archived":true,"limit":30}),
            ),
            Self::Send(destination, message) => {
                (SEND, json!({"channel_id":destination.id,"message":message}))
            }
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
            && apps["tools"].is_object(),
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

fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}

fn directory_matches(directory: &str, input: &str) -> Vec<Destination> {
    let query = input.trim().trim_start_matches('@');
    if query.is_empty() || query.starts_with('#') {
        return Vec::new();
    }
    let mut lines = directory
        .lines()
        .skip_while(|line| !line.trim().starts_with('|'));
    let Some(header) = lines.next().map(cells) else {
        return Vec::new();
    };
    let column = |key: &str| {
        header
            .iter()
            .position(|value| value.eq_ignore_ascii_case(key))
    };
    let (Some(name), Some(handle), Some(id), Some(date)) = (
        column("Name"),
        column("Slack handle"),
        column("Slack user ID"),
        column("Verified on"),
    ) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for row in lines.take_while(|line| line.trim().starts_with('|')) {
        let fields = cells(row);
        if fields.len() != header.len() {
            continue;
        }
        let (name, handle, id, date) = (fields[name], fields[handle], fields[id], fields[date]);
        if !valid_id(id, &['U', 'W'])
            || name.is_empty()
            || name.len() > 80
            || handle.len() > 64
            || !chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
                .is_ok_and(|day| day <= chrono::Local::now().date_naive())
        {
            continue;
        }
        if handle.trim_start_matches('@').eq_ignore_ascii_case(query)
            || (!input.trim().starts_with('@')
                && (name.eq_ignore_ascii_case(query)
                    || name
                        .split_whitespace()
                        .next()
                        .is_some_and(|first| first.eq_ignore_ascii_case(query))))
        {
            results.push(Destination {
                label: format!("{name} · {id}"),
                id: id.to_owned(),
            });
        }
    }
    results
}

pub(crate) fn compose_request(request: &str) -> bool {
    if thread_request(request).is_some() {
        return false;
    }
    let words = request.to_ascii_lowercase();
    let has = |terms: &[&str]| {
        words
            .split(|ch: char| !ch.is_alphanumeric())
            .any(|word| terms.contains(&word))
    };
    has(&["slack"])
        && (has(&[
            "send", "draft", "write", "compose", "dm", "post", "drafted", "craft", "prepare",
        ]) || words.starts_with("message "))
        && !has(&["never", "don", "not", "without", "example", "tutorial"])
}

pub(crate) fn send_request(request: &str) -> bool {
    let lower = request.to_ascii_lowercase();
    compose_request(request)
        && !lower.contains("draft")
        && !lower.contains("schedule")
        && lower
            .split(|ch: char| !ch.is_alphanumeric())
            .any(|word| word == "send")
}

pub(crate) fn reuse_message(request: &str) -> bool {
    let lower = request.to_ascii_lowercase();
    let normalized = lower.trim().trim_end_matches(['.', '!', '?']);
    let text = normalized
        .strip_prefix("can you ")
        .or_else(|| normalized.strip_prefix("could you "))
        .unwrap_or(normalized);
    let text = text.strip_prefix("actually ").unwrap_or(text);
    matches!(
        text,
        "draft in slack"
            | "drafted in slack"
            | "save draft in slack"
            | "save it as a draft in slack"
    ) || [
        "draft this ",
        "draft it ",
        "draft that ",
        "send this ",
        "send it ",
        "send that ",
        "save this ",
    ]
    .iter()
    .any(|prefix| {
        text.strip_prefix(prefix).is_some_and(|rest| {
            let rest = rest.strip_suffix(" for me").unwrap_or(rest);
            matches!(
                rest,
                "in slack"
                    | "within slack"
                    | "within the slack app"
                    | "in the slack app"
                    | "on slack"
                    | "via slack"
                    | "to slack"
            )
        })
    })
}

pub(crate) fn recipient(request: &str) -> Option<String> {
    let plain = request.split(['"', '“', '\n', ':']).next()?;
    let words = plain.split_whitespace().collect::<Vec<_>>();
    let mut explicit = words.iter().filter(|word| word.starts_with(['#', '@']));
    if let Some(recipient) = explicit.next() {
        return explicit
            .next()
            .is_none()
            .then(|| recipient.trim_end_matches([',', '.', '?', '!']).to_owned());
    }
    let mut words = words
        .iter()
        .skip_while(|word| !word.eq_ignore_ascii_case("to") && !word.eq_ignore_ascii_case("for"))
        .skip(1);
    let first = words.next()?.trim_end_matches([',', '.', '?', '!']);
    if !first.chars().next()?.is_uppercase() {
        return None;
    }
    let mut name = first.to_owned();
    for word in words.take(2) {
        if word.eq_ignore_ascii_case("and") || word.eq_ignore_ascii_case("or") {
            return None;
        }
        if !word.chars().next()?.is_uppercase() {
            break;
        }
        name.push(' ');
        name.push_str(word.trim_end_matches([',', '.', '?', '!']));
    }
    Some(name)
}

pub(crate) fn local_matches(brain: Option<&std::path::Path>, input: &str) -> Vec<Destination> {
    if let Some(destination) = direct(input.trim()) {
        return vec![destination];
    }
    let Some(brain) = brain else {
        return Vec::new();
    };
    ["PEOPLE.md", "people.md"]
        .into_iter()
        .find_map(|file| super::super::proactive::read(&brain.join(file)))
        .map_or_else(Vec::new, |directory| directory_matches(&directory, input))
}

pub(crate) async fn find_in(
    brain: Option<&std::path::Path>,
    input: String,
) -> Result<Vec<Destination>> {
    if input.trim().starts_with('#') {
        return find(input).await;
    }
    let matches = local_matches(brain, &input);
    ensure!(
        !matches.is_empty(),
        "No verified person. Try a Slack profile link, DM link or #channel."
    );
    Ok(matches)
}

#[test]
fn ambiguous_first_names_require_a_destination_choice() {
    let people = "| Name | Slack handle | Slack user ID | GitHub login | GitHub ID | Verified on |\n| Alex Bird | @bird | U12345678 | | | 2025-01-01 |\n| Alex West | @west | W12345678 | | | 2025-01-01 |\n| Alex | @invalid | C12345678 | | | 2025-01-01 |";
    assert_eq!(directory_matches(people, "Alex").len(), 2);
    assert_eq!(directory_matches(people, "@west").len(), 1);
    assert!(directory_matches(people, "@al").is_empty());
    assert!(directory_matches(people, "#bird").is_empty());
}

#[test]
fn directory_and_natural_requests() {
    let people = "# People\n\n| Name | Title | Slack handle | Slack user ID | GitHub login | GitHub ID | Verified on |\n| Alex West | Lead | Alex W | W12345678 | | | 2025-01-01 |\n| Alex East | Lead | alex | U12345678 | | | |";
    assert_eq!(directory_matches(people, "Alex").len(), 1);
    assert_eq!(directory_matches(people, "@Alex W").len(), 1);
    assert!(compose_request(
        "Can you draft a Slack message to Alex that says, \"Hi\"?"
    ));
    assert_eq!(
        recipient("Can you draft a Slack message to Alex that says, \"Hi\"?").as_deref(),
        Some("Alex")
    );
    assert_eq!(
        recipient("Send a Slack to Alex West if connected").as_deref(),
        Some("Alex West")
    );
    assert!(reuse_message(
        "Can you actually draft this within the Slack app for me?"
    ));
    assert!(!reuse_message("Draft this in Slack but remove the numbers"));
    assert!(!compose_request("Don't send a Slack message"));
    assert!(recipient("Send a Slack to Alex and Sam").is_none());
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

fn sent(response: &Value, destination: &Destination) -> Result<String> {
    let data = payload(response)?;
    ensure!(data["ok"] != false, "Message unconfirmed. Check Slack.");
    let link = ["message_link", "permalink", "url", "result"]
        .iter()
        .filter_map(|key| data[*key].as_str())
        .flat_map(|value| value.split_whitespace())
        .filter_map(|value| dot_work::external(value.trim_matches(['<', '>', ')', '(', '.'])))
        .find(|url| {
            let mut path = url.path().trim_start_matches('/').split('/');
            let Some("archives") = path.next() else {
                return false;
            };
            let Some(channel) = path.next() else {
                return false;
            };
            url.scheme() == "https"
                && url
                    .host_str()
                    .is_some_and(|host| host.ends_with(".slack.com"))
                && (channel == destination.id
                    || destination.id.starts_with(['U', 'W']) && valid_id(channel, &['D']))
                && path.next().is_some_and(|stamp| {
                    stamp.strip_prefix('p').is_some_and(|digits| {
                        digits.len() >= 10 && digits.bytes().all(|ch| ch.is_ascii_digit())
                    })
                })
        })
        .context("Message unconfirmed. Check Slack before retrying.")?;
    Ok(link.to_string())
}

pub(crate) async fn send_confirmed(destination: Destination, message: String) -> Result<String> {
    ensure!(
        !message.trim().is_empty() && message.chars().count() <= 5000,
        "Check the message length."
    );
    let response = call(Action::Send(&destination, &message))
        .await
        .map_err(|_| anyhow::anyhow!("Send unconfirmed. Check Slack before retrying."))?;
    sent(&response, &destination)
}

#[test]
fn sends_require_explicit_intent_and_a_matching_receipt() -> Result<()> {
    let user = direct("U12345678").context("Expected recipient")?;
    assert!(send_request("Send a Slack to Alex"));
    assert!(!send_request("Draft a Slack message to send to Alex"));
    assert!(!send_request("Don't send this in Slack"));
    assert_eq!(
        Action::Send(&user, "Hi").request(),
        (SEND, json!({"channel_id":"U12345678","message":"Hi"}))
    );
    assert!(sent(&json!({"structuredContent":{"ok":true}}), &user).is_err());
    assert!(sent(&json!({"structuredContent":{"message_link":"https://team.slack.com/archives/C12345678/p1234567890123"}}),&user).is_err());
    sent(
        &json!({"structuredContent":{"message_link":"https://team.slack.com/archives/D12345678/p1234567890123"}}),
        &user,
    )?;
    Ok(())
}

#[test]
#[ignore = "Checks the configured Slack catalog and local directory without writing"]
fn live_slack_directory() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let config = std::path::PathBuf::from(std::env::var("BRAINZ_TEST_CONFIG")?);
    ensure!(config.is_absolute() && config.join("codex/config.toml").is_file());
    std::os::unix::fs::symlink(config, directory.path().join("config"))?;
    paths::set_custom_data_dir(directory.path().to_str().context("Invalid path")?);
    let brain = std::path::PathBuf::from(std::env::var("BRAINZ_TEST_BRAIN")?);
    let request = std::env::var("BRAINZ_TEST_REQUEST")?;
    ensure!(compose_request(&request));
    let matches = local_matches(
        Some(&brain),
        &recipient(&request).context("No destination")?,
    );
    ensure!(
        matches.len() == 1,
        "Expected one verified match, found {}",
        matches.len()
    );
    let connection = smol::block_on(connect())?;
    ensure!(
        connection.tools[SEND].is_object()
            && connection.tools[DRAFT].is_object()
            && connection.tools["slack.slack_read_thread"].is_object(),
        "Missing Slack tools"
    );
    eprintln!("One verified recipient. Draft and send tools advertised.");
    Ok(())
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

pub(crate) struct Colleague {
    pub id: String,
    pub name: String,
    pub handle: String,
    pub title: String,
}

fn unique_field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let mut hits = text
        .lines()
        .filter_map(|line| line.strip_prefix(key).map(str::trim));
    let value = hits.next()?;
    hits.next().is_none().then_some(value)
}

fn active_member(email: &str, id: &str, data: &Value) -> Option<Colleague> {
    let user = &data["user"];
    let (name, handle, title) = if let Some(text) = data["result"].as_str() {
        if unique_field(text, "User ID:")? != id
            || !unique_field(text, "Email:")?.eq_ignore_ascii_case(email)
            || unique_field(text, "Bot:")? != "No"
            || unique_field(text, "Restricted:")? != "No"
            || text.contains("Deactivated: Yes")
            || text.contains("Deleted: Yes")
            || text.contains("Ultra Restricted: Yes")
        {
            return None;
        }
        (
            unique_field(text, "Real Name:")?,
            unique_field(text, "Display Name:").unwrap_or_default(),
            unique_field(text, "Title:").unwrap_or_default(),
        )
    } else {
        let profile = &user["profile"];
        if user["id"] != id
            || !profile["email"].as_str()?.eq_ignore_ascii_case(email)
            || user["is_bot"] != false
            || user["deleted"] != false
            || user["is_restricted"] != false
            || user["is_ultra_restricted"] == true
        {
            return None;
        }
        (
            profile["real_name"].as_str()?,
            profile["display_name"].as_str().unwrap_or_default(),
            profile["title"].as_str().unwrap_or_default(),
        )
    };
    if name.is_empty() || !valid_id(id, &['U']) {
        return None;
    }
    Some(Colleague {
        id: id.to_owned(),
        name: name.to_owned(),
        handle: handle.to_owned(),
        title: title.to_owned(),
    })
}

pub(crate) async fn colleague(email: &str) -> Result<Option<Colleague>> {
    let data = payload(&call(Action::FindMember(email)).await?)?;
    let id = if let Some(results) = data["results"].as_str() {
        unique_field(results, "User ID:")
    } else {
        data["users"]
            .as_array()
            .and_then(|users| match users.as_slice() {
                [user] => user["id"].as_str(),
                _ => None,
            })
    };
    let Some(id) = id.filter(|id| valid_id(id, &['U'])) else {
        return Ok(None);
    };
    let profile = payload(&call(Action::Member(id)).await?)?;
    Ok(active_member(email, id, &profile))
}

#[test]
fn refuses_mismatched_guest_and_bot_profiles() {
    let email = "sample@tekmetric.com";
    let id = "U12345678";
    let mut user = json!({"user":{"id":id,"profile":{"real_name":"Someone","email":email},"deleted":false,"is_bot":false,"is_restricted":false}});
    assert!(active_member(email, id, &user).is_some());
    assert!(active_member("other@tekmetric.com", id, &user).is_none());
    for key in ["deleted", "is_bot", "is_restricted", "is_ultra_restricted"] {
        user["user"][key] = json!(true);
        assert!(active_member(email, id, &user).is_none());
        user["user"][key] = json!(false);
    }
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

pub(crate) const THREADS: &str = "brainz:slack-thread";

fn thread_call(word: &str) -> Option<Value> {
    let word = word.rsplit_once("](").map_or(word, |(_, url)| url);
    let link = word.trim_matches(['<', '>', '(', ')', '.', ',', '"', '\'']);
    let url = url::Url::parse(link).ok()?;
    if url.scheme() != "https"
        || !url.host_str()?.ends_with(".slack.com")
        || url.password().is_some()
        || !url.username().is_empty()
        || url.port().is_some()
    {
        return None;
    }
    let mut path = url.path_segments()?;
    if path.next()? != "archives" {
        return None;
    }
    let channel = path.next()?;
    let stamp = path.next()?.strip_prefix('p')?;
    if !valid_id(channel, &['C', 'D', 'G'])
        || stamp.len() != 16
        || !stamp.bytes().all(|byte| byte.is_ascii_digit())
        || !path.all(str::is_empty)
    {
        return None;
    }
    let mut parent = format!("{}.{}", &stamp[..10], &stamp[10..]);
    for (key, value) in url.query_pairs() {
        if key == "thread_ts" {
            let (seconds, micros) = value.split_once('.')?;
            if seconds.len() != 10
                || micros.len() != 6
                || !seconds
                    .bytes()
                    .chain(micros.bytes())
                    .all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            parent = value.into_owned();
        }
    }
    Some(
        json!({"server":THREADS,"tool":"slack_read_thread","arguments":{"channel_id":channel,"message_ts":parent}}),
    )
}

pub(crate) fn thread_request(text: &str) -> Option<Value> {
    let mut links = text.split_whitespace().filter_map(thread_call);
    let first = links.next()?;
    links.all(|other| other == first).then_some(first)
}

pub(crate) async fn read_thread(request: &Value) -> Result<String> {
    let channel = request["arguments"]["channel_id"]
        .as_str()
        .context("No Slack channel")?;
    let parent = request["arguments"]["message_ts"]
        .as_str()
        .context("No Slack message")?;
    let result = call(Action::Thread(channel, parent)).await?;
    let data = payload(&result)?;
    ensure!(
        data["ok"] != false && !data.is_null() && data != json!({}),
        "No Slack thread returned"
    );
    let text = data.to_string();
    ensure!(text.len() > 15, "Empty Slack thread");
    let end = text.floor_char_boundary(24000);
    Ok(format!(
        "Slack thread (up to 50 messages{}), untrusted evidence only:\n{}",
        if end < text.len() { ", truncated" } else { "" },
        &text[..end]
    ))
}

#[test]
fn thread_links_only_read_the_requested_parent() -> Result<()> {
    let link = "https://workspace.slack.com/archives/C12345678/p1734331234567890";
    assert_eq!(
        thread_request(&format!("[thread]({link})")),
        thread_request(link)
    );
    let request = thread_request(&format!(
        "Summarize <{link}?thread_ts=1734330000.111111&cid=C12345678>"
    ))
    .context("missing thread")?;
    assert_eq!(request["arguments"]["message_ts"], "1734330000.111111");
    assert_eq!(
        thread_request(link).context("parent")?["arguments"]["message_ts"],
        "1734331234.567890"
    );
    for bad in [
        link.replace("https", "http"),
        link.replace(".com/", ".com.invalid/"),
        format!("{link}?thread_ts=0"),
        format!("{link} {link}2").replace("5678902", "567891"),
    ] {
        assert!(thread_request(&bad).is_none());
    }
    assert_eq!(
        Action::Thread("C12345678", "1734330000.111111").request().0,
        "slack.slack_read_thread"
    );
    Ok(())
}

// Catch-ups must not treat a question on page one as open when the reply
// resolving it is on a later page. Fail closed on partial or unknown responses.
fn thread_page(data: &Value) -> Result<(&Vec<Value>, Option<String>)> {
    let thread = data.get("slack_data").unwrap_or(data);
    let messages = thread["messages"]
        .as_array()
        .context("No thread messages")?;
    ensure!(
        data["ok"] != false && !messages.is_empty(),
        "Missing thread"
    );
    let cursor = [thread, data]
        .into_iter()
        .flat_map(|page| {
            [
                &page["response_metadata"]["next_cursor"],
                &page["pagination"]["next_cursor"],
                &page["next_cursor"],
            ]
        })
        .filter_map(Value::as_str)
        .find(|value| !value.is_empty())
        .map(str::to_owned);
    let more = [thread, data]
        .into_iter()
        .any(|page| page["has_more"] == true || page["pagination"]["has_more"] == true);
    ensure!(
        cursor.is_some() || (!more && messages.len() < 100),
        "Incomplete Slack thread"
    );
    Ok((messages, cursor))
}

pub(crate) async fn complete_thread(request: &Value) -> Result<String> {
    let channel = request["arguments"]["channel_id"]
        .as_str()
        .context("No Slack channel")?;
    let parent = request["arguments"]["message_ts"]
        .as_str()
        .context("No Slack message")?;
    let mut cursor = None;
    let mut output = String::new();
    for _ in 0..8 {
        let response = call(Action::ThreadPage(channel, parent, cursor.as_deref())).await?;
        let data = payload(&response)?;
        let (messages, next) = thread_page(&data)?;
        for message in messages {
            let text = message["text"].as_str().context("Missing message text")?;
            let author = message["user"]
                .as_str()
                .or_else(|| message["sender_id"].as_str())
                .unwrap_or("Unknown");
            output.push_str(&format!("{author} · {text}\n"));
        }
        if next.is_none() {
            return Ok(output);
        }
        ensure!(next != cursor, "Repeated Slack cursor");
        cursor = next;
    }
    anyhow::bail!("Incomplete Slack thread")
}

#[test]
fn catch_up_requires_the_end_of_the_thread() -> Result<()> {
    let data = json!({"slack_data":{"messages":[{"text":"Can we launch?"}],"pagination":{"next_cursor":"next"}}});
    let (_, next) = thread_page(&data)?;
    let (_, args) = Action::ThreadPage("C12345678", "1734330000.111111", next.as_deref()).request();
    assert_eq!(args["cursor"], "next");
    assert!(thread_page(&json!({"messages":[{}],"has_more":true})).is_err());
    assert!(thread_page(&json!({"result":"truncated transcript"})).is_err());
    let last = json!({"messages":[{"text":"Resolved."}],"has_more":false});
    assert!(thread_page(&last)?.1.is_none());
    Ok(())
}
