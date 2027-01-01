use super::{Job, Status, cli, with_job};
use crate::mcp::read_codex_servers;
use anyhow::{Context as _, Result, ensure};
use futures::{FutureExt as _, StreamExt as _};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use smol::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, Stdio},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Default, Clone)]
pub(super) struct Session {
    pub meeting_context: Option<String>,
    pub servers: Vec<String>,
    pub config: String,
    pub research: bool,
    pub polling: bool,
    pub native_fingerprint: Option<String>,
    pub pending: Option<Value>,
    pub approved: Option<Value>,
    pub history: Vec<Value>,
}

pub(super) fn eligible(root: &Path, server: &toml::Value) -> bool {
    if server
        .get("env")
        .and_then(|env| env.get("MYMAN_BRAIN_ROOT"))
        .is_some()
    {
        return false;
    }
    if server.get("enabled").and_then(|value| value.as_bool()) == Some(false) {
        return false;
    }
    if server
        .get("url")
        .and_then(|value| value.as_str())
        .and_then(crate::dot_work::external)
        .is_some()
    {
        return true;
    }
    let workspace = server
        .get("args")
        .and_then(|value| value.as_array())
        .and_then(|args| {
            args.windows(2)
                .find(|pair| pair.first().and_then(|v| v.as_str()) == Some("--workspace"))
        })
        .and_then(|pair| pair.last())
        .and_then(|value| value.as_str());
    workspace.is_some_and(|path| {
        super::proactive::route(Path::new(path))
            .ok()
            .flatten()
            .as_deref()
            == Some(root)
    })
}

pub(super) fn fingerprint(name: &str, config: &toml::Value) -> String {
    let mut hash = Sha256::new();
    hash.update(name);
    hash.update(config.to_string());
    format!("{:x}", hash.finalize())
}

const EVIDENCE: &str = "brainz:evidence";

fn wants_evidence(job: &Job) -> bool {
    job.automatic.is_none()
        && (job.work.prep_key.is_none()
            || (job.actions()
                && job
                    .work
                    .meeting
                    .as_ref()
                    .and_then(super::meeting::task_id)
                    .is_some()))
        && job.instructions.iter().any(|instruction| {
            let instruction = instruction.to_lowercase();
            [
                "screenshot",
                "screen shot",
                "visual evidence",
                "before and after",
                "before/after",
                "annotate",
                "mark up",
                "markup",
            ]
            .iter()
            .any(|phrase| instruction.contains(phrase))
        })
}

#[allow(
    clippy::disallowed_methods,
    reason = "checks for a stop while the user reviews the capture"
)]
async fn evidence_helper(
    root: &Path,
    job: &Job,
    brain: &Path,
    request: Option<&Value>,
) -> Result<Value> {
    let check = || -> Result<()> {
        ensure!(
            with_job(root, job.work.id, |current| current.work.status
                == Status::Working
                && current.revision == job.revision
                && !current.dismissed)?,
            "Task changed"
        );
        Ok(())
    };
    check()?;
    let mut command =
        std::process::Command::new(std::env::current_exe()?.with_file_name("brainz-capture"));
    super::prepare_child_signals(&mut command);
    command
        .arg("--workspace")
        .arg(brain)
        .arg(if request.is_some() {
            "evidence"
        } else {
            "evidence-tools"
        });
    let mut child = smol::process::Command::from(command)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(call) = request {
        let body = json!({"name":call["tool"], "arguments":call["arguments"]});
        child
            .stdin
            .take()
            .context("Capture disconnected")?
            .write_all(&serde_json::to_vec(&body)?)
            .await?;
    }
    let mut lines = BufReader::new(child.stdout.take().context("Capture disconnected")?).lines();
    let start = Instant::now();
    loop {
        check()?;
        ensure!(
            start.elapsed() < Duration::from_secs(300),
            "Capture timed out"
        );
        if let Some(line) = lines.next().now_or_never() {
            let reply = line.context("Capture failed")??;
            ensure!(
                reply.len() <= 32000 && child.status().await?.success(),
                "Capture failed"
            );
            return Ok(serde_json::from_str(&reply)?);
        }
        smol::Timer::after(Duration::from_millis(100)).await;
    }
}

fn local_tools(schemas: &Value, draft: bool) -> Result<Vec<Value>> {
    Ok(schemas.as_array().context("Invalid capture tools")?.iter()
        .filter(|schema| matches!(schema["name"].as_str(), Some("evidence_capture" | "evidence_markup" | "evidence_copy"))
            || (!draft && schema["name"] == "evidence_attach"))
        .map(|schema| json!({"server": EVIDENCE, "tool": schema["name"], "description":schema["description"],"input":schema["inputSchema"]}))
        .collect())
}

fn receipt(entry: &Value) -> Option<String> {
    let call = &entry["call"];
    let response = &entry["response"];
    if response.is_null() || response == "Not executed. User requested a revision." {
        return None;
    }
    let server = call["server"].as_str()?;
    let tool = call["tool"].as_str()?;
    let action = match (server, tool) {
        ("brainz:notes", "search_notes") => {
            if response["excerpts"]
                .as_str()
                .is_some_and(|notes| !notes.trim().is_empty())
            {
                "Matching excerpts".to_owned()
            } else {
                "No matching excerpts".to_owned()
            }
        }
        (_, "Get-Report" | "Get_Report") if server.to_lowercase().contains("mixpanel") => {
            let data = response
                .as_str()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
            let status = match data.as_ref().map(|value| &value["results"]) {
                Some(results)
                    if !results.is_null() && results != &json!([]) && results != &json!({}) =>
                {
                    "Results returned"
                }
                _ => "Results unconfirmed",
            };
            let id = call["arguments"]["bookmark_id"]
                .as_u64()
                .map(|id| format!(" {id}"))
                .unwrap_or_default();
            format!("Report{id} · {status}")
        }
        (_, "Search-Entities" | "Search_Entities") => "Catalog search".into(),
        (_, "Get-Business-Context" | "Get_Business_Context") => "Business context".into(),
        (_, "Get-Projects" | "Get_Projects") => "Project list".into(),
        _ => tool.to_owned(),
    };
    Some(format!("{} · {action}", super::integrations::label(server)))
}

pub(crate) fn research_reads(root: &Path, id: Uuid) -> Option<Vec<String>> {
    let queues = super::QUEUES.try_lock().ok()?;
    let job = queues.get(root)?.jobs.iter().find(|job| {
        job.work.id == id
            && (job.product_research()
                || job
                    .receipts
                    .iter()
                    .any(|receipt| receipt == "Slack · Linked thread read"))
            && !job.dismissed
    })?;
    Some(job.receipts.clone())
}

#[test]
fn receipts_distinguish_discovery_from_results_without_storing_content() {
    let mut entry = json!({"call":{"server":"mixpanel","tool":"Search-Entities","arguments":{"bookmark_id":42}},"response":"private search results"});
    assert_eq!(
        receipt(&entry).as_deref(),
        Some("Mixpanel · Catalog search")
    );
    entry["call"]["tool"] = json!("Get-Report");
    assert_eq!(
        receipt(&entry).as_deref(),
        Some("Mixpanel · Report 42 · Results unconfirmed")
    );
    entry["response"] = json!(r#"{"results":{"count":123}}"#);
    assert_eq!(
        receipt(&entry).as_deref(),
        Some("Mixpanel · Report 42 · Results returned")
    );
    entry["response"] = json!("Not executed. User requested a revision.");
    assert_eq!(receipt(&entry), None);
    assert_eq!(receipt(&json!({"call":{"server":"brainz:notes","tool":"search_notes"},"response":{"excerpts":null}})).as_deref(),Some("Brain notes · No matching excerpts"));
}

pub(super) async fn discover(root: &Path, job: &mut Job) -> Result<Vec<Value>> {
    ensure!(
        !job.tools
            .servers
            .iter()
            .any(|server| server.starts_with("brainz:")),
        "Reserved server name"
    );
    let local = job
        .tools
        .approved
        .as_ref()
        .is_some_and(|call| call["server"] == EVIDENCE);
    let mut catalog = Vec::new();
    if !job.tools.polling
        && !job.product_research()
        && wants_evidence(job)
        && let Some(brain) = job.brain.as_deref()
        && super::proactive::route(brain)?.as_deref() == Some(root)
        && std::env::current_exe()?
            .with_file_name("brainz-capture")
            .is_file()
    {
        let schemas = evidence_helper(root, job, brain, None).await?;
        catalog = local_tools(&schemas, job.slack_draft())?;
        if local {
            let call = job.tools.approved.take().context("Capture expired")?;
            ensure!(
                permitted(&catalog, &call),
                "Capture tool no longer available"
            );
            crate::activity::record(
                root,
                job.provider.name(),
                "Brainz capture",
                Some(job.work.id),
                call["tool"].as_str().unwrap_or_default(),
            );
            let response = evidence_helper(root, job, brain, Some(&call)).await?;
            job.tools
                .history
                .push(json!({"call":call,"response":response}));
            with_job(root, job.work.id, |current| {
                if current.revision == job.revision && current.work.status == Status::Working {
                    current.tools.history = job.tools.history.clone();
                }
            })?;
        }
    }
    ensure!(
        !local || job.tools.approved.is_none(),
        "Capture workspace changed"
    );
    if super::follow_through::investigation(job) {
        super::integrations::discover(root, job, &mut catalog).await?;
    }
    if job.actions() {
        if !job.product_research() {
            catalog.extend(super::actions::catalog());
        }
        if job.market_topic().is_none() {
            super::integrations::discover(root, job, &mut catalog).await?;
        }
    }
    if !job.tools.polling || job.tools.approved.is_some() {
        catalog.extend(discover_remote(root, job).await?);
    }
    ensure!(
        job.tools.approved.is_none(),
        "Requested connector unavailable"
    );
    if job.product_research() {
        catalog.retain(|entry| {
            job.research_read(
                &json!({"server":entry["server"],"tool":entry["tool"],"arguments":{}}),
                std::slice::from_ref(entry),
            )
        });
    }
    if job.actions()
        && !job.tools.polling
        && let Some(receipt) = job.tools.history.last().and_then(receipt)
        && job.receipts.last() != Some(&receipt)
    {
        job.receipts.push(receipt);
    }
    Ok(catalog)
}

impl Session {
    pub fn select(servers: Vec<String>, root: &Path) -> Result<Self> {
        Self::from_servers(servers, root, &read_codex_servers())
    }

    pub(super) fn from_servers(
        servers: Vec<String>,
        root: &Path,
        all: &toml::Table,
    ) -> Result<Self> {
        if servers.is_empty() {
            return Ok(Self::default());
        }
        let mut hash = Sha256::new();
        for name in &servers {
            let config = all
                .get(name)
                .filter(|config| eligible(root, config))
                .context("Check this Brain’s Codex connectors.")?;
            hash.update(name);
            hash.update(config.to_string());
        }
        Ok(Self {
            servers,
            config: format!("{:x}", hash.finalize()),
            ..Default::default()
        })
    }

    pub fn approve(&mut self) -> Result<()> {
        self.approved = Some(self.pending.take().context("Tool request expired.")?);
        Ok(())
    }
}

#[path = "slack.rs"]
pub(crate) mod slack;

struct Server {
    child: Child,
    lines: smol::io::Lines<BufReader<smol::process::ChildStdout>>,
    sequence: u32,
}
impl Server {
    async fn request(
        &mut self,
        root: &Path,
        job: &Job,
        method: &str,
        params: Value,
    ) -> Result<Value> {
        self.exchange(method, params, || {
            ensure!(
                with_job(root, job.work.id, |current| current.work.status
                    == Status::Working
                    && current.revision == job.revision)?,
                "Task changed"
            );
            Ok(())
        })
        .await
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "polls an external Codex process off the gpui executor"
    )]
    async fn exchange(
        &mut self,
        method: &str,
        params: Value,
        check: impl Fn() -> Result<()>,
    ) -> Result<Value> {
        check()?;
        self.sequence += 1;
        let id = self.sequence;
        let body = json!({"id":id,"method":method,"params":params});
        self.send(body).await?;
        let start = Instant::now();
        loop {
            ensure!(start.elapsed() < Duration::from_secs(60), "MCP timeout");
            check()?;
            let Some(line) = self.lines.next().now_or_never() else {
                smol::Timer::after(Duration::from_millis(50)).await;
                continue;
            };
            let reply: Value = serde_json::from_str(&line.context("MCP disconnected")??)?;
            if reply.get("method").is_some() {
                if let Some(id) = reply.get("id") {
                    self.send(json!({"id":id,"error":{"code":-32601,"message":"Additional access not permitted"}})).await?;
                }
            } else if reply["id"] == id {
                return reply.get("result").cloned().context("MCP request failed");
            }
        }
    }

    async fn send(&mut self, body: Value) -> Result<()> {
        self.child
            .stdin
            .as_mut()
            .context("Disconnected")?
            .write_all(format!("{body}\n").as_bytes())
            .await?;
        Ok(())
    }
}

async fn remote_catalog(
    root: &Path,
    job: &Job,
    enabled: impl Fn(&str) -> bool,
) -> Result<(tempfile::TempDir, Server, String, Vec<Value>)> {
    let directory = tempfile::tempdir()?;
    let mut cmd = cli();
    cmd.current_dir(directory.path()).args([
        "app-server",
        "--disable",
        "apps",
        "--disable",
        "plugins",
        "--disable",
        "hooks",
    ]);
    let servers = read_codex_servers();
    ensure!(
        Session::from_servers(job.tools.servers.clone(), root, &servers)?.config
            == job.tools.config,
        "Connector changed"
    );
    for name in servers.keys() {
        if !job.tools.servers.contains(name) || !enabled(name) {
            ensure!(
                name.chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')),
                "Unsupported server name"
            );
            cmd.arg("-c")
                .arg(format!("mcp_servers.{name}.enabled=false"));
        }
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let lines = BufReader::new(child.stdout.take().context("No MCP stream")?).lines();
    let mut server = Server {
        child,
        lines,
        sequence: 0,
    };
    server.request(root,job,"initialize",json!({"clientInfo":{"name":"brainz","title":"Brainz","version":"1"},"capabilities":{"experimentalApi":true}})).await?;
    server.send(json!({"method":"initialized"})).await?;
    let thread=server.request(root,job,"thread/start",json!({"ephemeral":true,"cwd":directory.path(),"sandbox":"read-only","approvalPolicy":"never"})).await?;
    let id = thread["thread"]["id"]
        .as_str()
        .context("Missing MCP session")?;
    let mut catalog = Vec::new();
    for name in job.tools.servers.iter().filter(|name| enabled(name)) {
        let response = server
            .request(
                root,
                job,
                "mcpServerStatus/list",
                json!({"threadId":id,"serverName":name,"detail":"toolsAndAuthOnly"}),
            )
            .await?;
        if let Some(config) = servers.get(name) {
            append_available_tools(&mut catalog, name, config, &response);
            if job.actions() && name.to_lowercase().contains("slack") {
                append_slack_actions(&mut catalog, name, config, &response);
            }
        }
    }
    Ok((directory, server, id.to_owned(), catalog))
}

pub(super) async fn interview_context(
    root: &Path,
    job: &Job,
    ids: &super::interview::Invite,
) -> Result<String> {
    use super::{
        grants::{Access, Grants},
        proactive,
    };
    let grants = Grants::load_for(root, job.provider)?;
    let mut scoped = job.clone();
    scoped.tools = grants.session(root)?;
    let servers = read_codex_servers();
    let allowed = |name: &str| {
        grants.access(name) == Some(Access::Research)
            && servers
                .get(name)
                .and_then(|config| config.get("url")?.as_str())
                .is_some_and(|url| ids.matches_server(name, url))
    };
    if !scoped.tools.servers.iter().any(|name| allowed(name)) {
        return Ok(String::new());
    }
    let (_directory, mut server, id, catalog) = remote_catalog(root, &scoped, allowed).await?;
    let mut result = String::new();
    for name in ["greenhouse", "brighthire"] {
        let Some((tool, arguments)) = catalog
            .iter()
            .filter(|entry| entry["server"] == name)
            .filter_map(|entry| Some((entry["tool"].as_str()?, ids.arguments(entry)?)))
            .min_by_key(|(tool, _)| *tool == "list_applications")
        else {
            continue;
        };
        let current = Grants::load_for(root, job.provider)?;
        ensure!(
            proactive::Settings::load(root)?.connected_prep
                && current.access(name) == Some(Access::Research)
                && current.session(root)?.config == scoped.tools.config,
            "Interview permission changed"
        );
        super::stage(root, job, "Reading interview plan", Some(name))?;
        let response = server
            .request(
                root,
                job,
                "mcpServer/tool/call",
                json!({"threadId":id,"server":name,"tool":tool,"arguments":arguments}),
            )
            .await?;
        if response["isError"] == true {
            continue;
        }
        let text = if !response["structuredContent"].is_null() {
            response["structuredContent"].to_string()
        } else {
            response["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let text = if tool == "list_applications" {
            let Some(stage) = ids.stage(&text) else {
                continue;
            };
            stage
        } else {
            text
        };
        if !text.trim().is_empty() {
            result.push_str(&format!(
                "\n\n{} · {} (reference only)\n{}",
                super::integrations::label(name),
                tool,
                super::prep_context::excerpt(&text, 2400)
            ));
        }
    }
    Ok(result)
}

async fn discover_remote(root: &Path, job: &mut Job) -> Result<Vec<Value>> {
    let market = job.market_topic().is_some();
    let research = super::follow_through::investigation(job)
        .then(|| super::grants::Grants::load_for(root, job.provider))
        .transpose()?;
    // Recruiting tools are available only through invitation-bound lookups.
    let enabled = |name: &str| {
        !matches!(
            crate::mcp::connector_key(name).as_str(),
            "greenhouse" | "brighthire"
        ) && (!market || super::market::source(name))
            && research
                .as_ref()
                .is_none_or(|grants| grants.access(name) == Some(super::grants::Access::Research))
    };
    if job.slack_draft() || !job.tools.servers.iter().any(|name| enabled(name)) {
        return Ok(Vec::new());
    }
    ensure!(
        super::grants::Grants::load_for(root, job.provider)?
            .session(root)?
            .config
            == job.tools.config,
        "MCP permission changed"
    );
    let (_directory, mut server, id, mut catalog) = remote_catalog(root, job, enabled).await?;
    catalog.retain(|entry| {
        let name = entry["server"].as_str().unwrap_or_default().to_lowercase();
        !(job.actions()
            || name.contains("mobbin")
            || name.contains("looker")
            || name.contains("mixpanel"))
            || super::integrations::allowed_remote(entry)
    });
    if matches!(job.automatic, Some(super::proactive::Origin::Meeting(_))) || job.product_research()
    {
        let grants = super::grants::Grants::load_for(root, job.provider)?;
        let prep = job.automatic.is_some();
        if prep
            && (!super::proactive::Settings::load(root)?.connected_prep
                || job.tools.history.len() >= 3 && job.tools.approved.is_none())
        {
            catalog.clear();
        }
        catalog.retain(|entry| {
            let probe = json!({"server":entry["server"],"tool":entry["tool"],"arguments":{}});
            let one = std::slice::from_ref(entry);
            if prep {
                grants.automatic(&probe, one)
            } else {
                job.research_read(&probe, one)
            }
        });
    }
    if job.work.is_live()
        && !(job.actions()
            && job
                .work
                .meeting
                .as_ref()
                .and_then(super::meeting::task_id)
                .is_some())
    {
        catalog.retain(|entry| {
            entry["annotations"]["readOnlyHint"] == true
                && entry["annotations"]["destructiveHint"] != true
        });
    }
    if let Some(call) = job.tools.approved.take() {
        ensure!(permitted(&catalog, &call), "Tool no longer available");
        {
            let grants = super::grants::Grants::load_for(root, job.provider)?;
            ensure!(
                grants.session(root)?.config == job.tools.config,
                "MCP permission changed"
            );
            ensure!(
                !job.tools.polling || super::grants::recognized_read(&call, &catalog),
                "Watch permissions changed"
            );
            ensure!(
                !job.tools.research || grants.automatic(&call, &catalog),
                "Research permission revoked"
            );
        }
        crate::activity::record(
            root,
            job.provider.name(),
            "MCP request",
            Some(job.work.id),
            &format!(
                "{} · {}",
                call["server"].as_str().unwrap_or_default(),
                call["tool"].as_str().unwrap_or_default()
            ),
        );
        super::stage(root, job, "Using tool", call["server"].as_str())?;
        let result=server.request(root,job,"mcpServer/tool/call",json!({"threadId":id,"server":call["server"],"tool":call["tool"],"arguments":call["arguments"]})).await?;
        super::stage(root, job, "Reading result", call["server"].as_str())?;
        ensure!(result["isError"] != true, "Connector returned an error");
        job.record(root, "MCP response");
        let text = result["content"]
            .as_array()
            .context("Missing result")?
            .iter()
            .filter_map(|item| item["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let excerpt =
            if (job.actions() && !result["structuredContent"].is_null()) || text.is_empty() {
                result["structuredContent"].to_string()
            } else {
                text
            };
        job.tools
            .history
            .push(json!({"call":call,"response":excerpt.chars().take(20000).collect::<String>()}));
        if !job.tools.polling {
            with_job(root, job.work.id, |current| {
                if current.revision == job.revision && current.work.status == Status::Working {
                    current.tools.history = job.tools.history.clone()
                }
            })?;
        }
    }
    Ok(catalog)
}

fn append_slack_actions(
    catalog: &mut Vec<Value>,
    name: &str,
    config: &toml::Value,
    response: &Value,
) {
    let Some(tools) = response["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == name))
        .filter(|status| status["authStatus"] != "notLoggedIn" && status["toolsError"].is_null())
        .and_then(|status| status["tools"].as_object())
    else {
        return;
    };
    for tool in ["slack_send_message", "slack_post_message"] {
        if let Some(schema) = tools.get(tool)
            && enabled(config, tool)
        {
            catalog.push(json!({"server":name,"tool":tool,"description":schema["description"],"input":schema["inputSchema"]}));
        }
    }
}

fn append_available_tools(
    catalog: &mut Vec<Value>,
    name: &str,
    config: &toml::Value,
    response: &Value,
) {
    let Some(tools) = response["data"]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["name"] == name))
        .filter(|status| status["authStatus"] != "notLoggedIn" && status["toolsError"].is_null())
        .and_then(|status| status["tools"].as_object())
    else {
        return;
    };
    for (tool, schema) in tools {
        if tool == "uploadAttachmentToJiraIssue"
            || !allowed_for_slack(name, tool, schema)
            || !enabled(config, tool)
        {
            continue;
        }
        catalog.push(json!({"server":name,"tool":tool,"annotations":schema["annotations"],"description":schema["description"],"input":schema["inputSchema"]}));
    }
}

fn enabled(config: &toml::Value, tool: &str) -> bool {
    let listed = |list: &toml::Value| {
        list.as_array()
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(tool)))
    };
    config.get("enabled_tools").is_none_or(listed)
        && !config.get("disabled_tools").is_some_and(listed)
        && config
            .get("tools")
            .and_then(|tools| tools.get(tool))
            .and_then(|rule| rule.get("enabled"))
            .and_then(|value| value.as_bool())
            != Some(false)
}

// Delivery is registered separately for explicit Actions tasks only.
fn allowed_for_slack(server: &str, tool: &str, schema: &Value) -> bool {
    let slack = server.to_ascii_lowercase().contains("slack")
        || tool.to_ascii_lowercase().contains("slack");
    !slack
        || (schema["annotations"]["readOnlyHint"] == true
            && !["send", "post", "schedule", "publish", "write"]
                .iter()
                .any(|verb| tool.to_ascii_lowercase().contains(verb)))
}

pub(super) fn permitted(catalog: &[Value], call: &Value) -> bool {
    // Rovo exposes uploads both directly and via executeWrite. Neither path
    // shows the user the actual pixels or binds approval to the reviewed PNG.
    call["arguments"].is_object()
        && call["tool"] != "uploadAttachmentToJiraIssue"
        && call["arguments"]["name"] != "uploadAttachmentToJiraIssue"
        && catalog
            .iter()
            .any(|entry| entry["server"] == call["server"] && entry["tool"] == call["tool"])
}

pub(super) fn review(job: &mut Job, call: Value) -> Result<()> {
    let arguments = if job.actions() || call["server"] == super::meeting_source::SERVER {
        super::actions::preview(&call)?
    } else {
        serde_json::to_string_pretty(&call["arguments"])?
    };
    job.tools.native_fingerprint = call["server"]
        .as_str()
        .and_then(super::integrations::fingerprint);
    ensure!(
        arguments.len() <= if job.actions() { 16000 } else { 4000 },
        "Argument preview too large"
    );
    if call["server"] == super::meeting_source::SERVER && call["tool"] == "project_catch_up" {
        job.work.decision = Some("Use these project sources?".into());
        job.work.reason = Some(format!(
            "Share excerpts with {} for this catch-up only. Read only the listed Slack threads.",
            job.provider.name()
        ));
    } else if call["server"] == super::meeting_source::SERVER {
        job.work.decision = Some(
            if call["source"].is_null() {
                "Search Brain notes?"
            } else if super::meeting::manual(job) {
                super::meeting_source::CHAT_PROMPT
            } else {
                "Use these meeting sources?"
            }
            .into(),
        );
        job.work.reason = Some(format!(
            "Brainz will share excerpts from the sources below with {} for this answer only.",
            job.provider.name()
        ));
    } else if call["server"] == slack::THREADS {
        job.work.decision = Some("Read this Slack thread?".into());
        job.work.reason=Some("Share up to 50 messages from the linked thread with your selected AI provider for this task.".into());
    } else if job.actions()
        && let Some((title, reason)) = super::actions::decision(&call)
    {
        job.work.decision = Some(title.into());
        let server = call["server"].as_str().unwrap_or_default();
        job.work.reason = Some(format!("{} · {reason}", super::integrations::label(server)));
    } else if call["server"] == EVIDENCE && call["tool"] == "evidence_attach" {
        job.work.decision = Some("Review screenshot attachment?".into());
        job.work.reason =
            Some("Next, check the image and ticket. Only Upload PNG shares the screenshot.".into());
    } else {
        job.work.decision = Some(format!("Allow {} · {} once?", call["server"], call["tool"]));
        job.work.reason =
            Some("Review the exact arguments below. This may change external data.".into());
    }
    job.work.approval = Some((Uuid::new_v4(), arguments));
    job.tools.pending = Some(call);
    job.update(Status::NeedsYou, "Waiting for approval.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_is_explicit_and_slack_never_has_uploads() -> Result<()> {
        let mut job = Job::new("Draft Slack update".to_owned(), None, None);
        assert!(!wants_evidence(&job));
        job.instructions.push("Use before/after screenshots".into());
        assert!(wants_evidence(&job));
        let tools =
            json!([{"name":"evidence_capture"},{"name":"evidence_attach"},{"name":"capture_read"}]);
        assert_eq!(local_tools(&tools, job.slack_draft())?.len(), 1);
        assert_eq!(local_tools(&tools, false)?.len(), 2);
        assert!(!eligible(
            Path::new("unused"),
            &toml::from_str("url='https://example.org/mcp'\n[env]\nMYMAN_BRAIN_ROOT='legacy'")?
        ));
        Ok(())
    }

    #[test]
    fn jira_uploads_require_the_reviewed_image_path() {
        let catalog = vec![
            json!({"server":"atlassian","tool":"executeWrite"}),
            json!({"server":"atlassian","tool":"uploadAttachmentToJiraIssue"}),
            json!({"server":EVIDENCE,"tool":"evidence_attach"}),
        ];
        assert!(!permitted(
            &catalog,
            &json!({"server":"atlassian","tool":"executeWrite","arguments":{"name":"uploadAttachmentToJiraIssue"}})
        ));
        assert!(!permitted(
            &catalog,
            &json!({"server":"atlassian","tool":"uploadAttachmentToJiraIssue","arguments":{}})
        ));
        assert!(permitted(
            &catalog,
            &json!({"server":"atlassian","tool":"executeWrite","arguments":{"name":"createJiraIssue"}})
        ));
        assert!(permitted(
            &catalog,
            &json!({"server":EVIDENCE,"tool":"evidence_attach","arguments":{"destination":"jira","issue":"QA-42","id":Uuid::new_v4()}})
        ));
    }

    #[test]
    fn slack_delivery_is_not_a_reviewable_tool() {
        let read = json!({"annotations":{"readOnlyHint":true}});
        assert!(allowed_for_slack("Slack", "search", &read));
        assert!(!allowed_for_slack("Slack", "chat.postMessage", &read));
        assert!(!allowed_for_slack("suite", "slack_send_message", &read));
        assert!(!allowed_for_slack("Slack", "unknown", &json!({})));
    }

    #[test]
    fn only_selected_tools_with_reviewable_arguments_are_permitted() -> Result<()> {
        let config = toml::from_str::<toml::Value>(
            "enabled_tools=['search','send']\ndisabled_tools=['send']",
        )?;
        assert!(enabled(&config, "search"));
        assert!(!enabled(&config, "send"));
        assert!(!enabled(&config, "delete"));
        let catalog = vec![json!({"server":"notes","tool":"search"})];
        let request = json!({"server":"notes","tool":"search","arguments":{"query":"launch"}});
        assert!(permitted(&catalog, &request));
        assert!(!permitted(
            &catalog,
            &json!({"server":"other","tool":"search","arguments":{}})
        ));
        assert!(!permitted(
            &catalog,
            &json!({"server":"notes","tool":"search","arguments":"bad"})
        ));
        let mut job = Job::new("Look up launch".to_owned(), None, None);
        review(&mut job, request.clone())?;
        assert!(
            job.work
                .approval
                .as_ref()
                .is_some_and(|(_, args)| args.contains("launch"))
        );
        assert!(job.tools.approved.is_none());
        job.tools.approve()?;
        assert_eq!(job.tools.approved, Some(request));
        assert!(job.tools.approve().is_err());
        Ok(())
    }

    #[test]
    fn disconnected_services_do_not_hide_healthy_tools_or_relax_filters() -> Result<()> {
        let mut catalog = Vec::new();
        let config = toml::from_str("disabled_tools=['blocked']")?;
        let response = json!({"data":[
            {"name":"offline","authStatus":"notLoggedIn","tools":{"read":{}}},
            {"name":"broken","toolsError":"offline","tools":{"read":{}}},
            {"name":"online","tools":{"search":{}, "blocked":{}, "slack_post_message":{}}}
        ]});
        for name in ["offline", "online", "broken", "missing"] {
            append_available_tools(&mut catalog, name, &config, &response);
        }
        assert_eq!(catalog.len(), 1);
        assert!(permitted(
            &catalog,
            &json!({"server":"online","tool":"search","arguments":{}})
        ));
        assert!(!permitted(
            &catalog,
            &json!({"server":"offline","tool":"read","arguments":{}})
        ));
        Ok(())
    }

    #[test]
    fn disabled_and_unscoped_servers_are_unavailable() -> Result<()> {
        let root = Path::new("unassigned");
        assert!(!eligible(root, &toml::from_str("command='cli'")?));
        assert!(!eligible(
            root,
            &toml::from_str("url='https://example.org/mcp'\nenabled=false")?
        ));
        assert!(eligible(
            root,
            &toml::from_str("url='https://example.org/mcp'")?
        ));
        Ok(())
    }
}
