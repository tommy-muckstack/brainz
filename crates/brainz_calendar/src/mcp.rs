//! Brainz: an MCP connectors tab. Lists the MCP servers Claude (Brainz's own
//! config) and Codex know about, with app logos where we have them.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, anyhow};
use gpui::{
    App, Entity, EventEmitter, FocusHandle, Focusable, Global, Subscription, Task, WeakEntity,
    Window, actions,
};
use terminal_view::terminal_panel::TerminalPanel;
use ui::{ContextMenu, PopoverMenu, Tooltip, prelude::*};
use workspace::{Item, Workspace, dock::DockPosition};

/// Which CLI owns a connector's sign-in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum McpClient {
    Claude,
    Codex,
}

impl McpClient {
    pub fn name(self) -> &'static str {
        match self {
            McpClient::Claude => "Claude",
            McpClient::Codex => "Codex",
        }
    }

    /// The CLI the ACP adapter installed, falling back to whatever is on PATH.
    pub(crate) fn binary(self) -> String {
        let registry = paths::data_dir().join("external_agents/registry/npx");
        let bundled = match self {
            McpClient::Claude => registry.join(
                "claude-acp/node_modules/@anthropic-ai/claude-agent-sdk-darwin-arm64/claude",
            ),
            McpClient::Codex => registry.join(
                "codex-acp/node_modules/@openai/codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex",
            ),
        };
        if bundled.is_file() {
            bundled.to_string_lossy().into_owned()
        } else {
            match self {
                McpClient::Claude => "claude".to_owned(),
                McpClient::Codex => "codex".to_owned(),
            }
        }
    }

    pub(crate) fn env(self) -> collections::HashMap<String, String> {
        let (variable, dir) = match self {
            McpClient::Claude => ("CLAUDE_CONFIG_DIR", "claude"),
            McpClient::Codex => ("CODEX_HOME", "codex"),
        };
        let mut env = collections::HashMap::default();
        env.insert(
            variable.to_owned(),
            paths::config_dir().join(dir).to_string_lossy().into_owned(),
        );
        env
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SignIn {
    Checking,
    Waiting,
    Connected,
    Required,
    Unverified,
    Failed,
}

fn claude_status(stdout: &[u8]) -> SignIn {
    // Other lines can contain headers, URLs or arbitrary server descriptions.
    // Only consume the CLI's status field and never log its output.
    let text = String::from_utf8_lossy(stdout);
    let status = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("Status:").map(str::trim));
    match status {
        Some("✔ Connected" | "✓ Connected" | "Connected") => SignIn::Connected,
        Some("! Needs authentication" | "Needs authentication") => SignIn::Required,
        _ => SignIn::Unverified,
    }
}

#[allow(
    clippy::disallowed_methods,
    reason = "wall clock limit for CLI sign-in checks"
)]
async fn check_claude(server: &str) -> SignIn {
    let client = McpClient::Claude;
    let mut command = smol::process::Command::new(client.binary());
    command
        .kill_on_drop(true)
        .envs(client.env())
        .env("NO_COLOR", "1")
        .current_dir(paths::config_dir().join("claude"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .args(["mcp", "get", "--", server]);
    smol::future::race(
        async {
            match command.output().await {
                Ok(output) if output.status.success() => claude_status(&output.stdout),
                _ => SignIn::Unverified,
            }
        },
        async {
            smol::Timer::after(Duration::from_secs(15)).await;
            SignIn::Unverified
        },
    )
    .await
}

#[test]
fn sign_in_needs_exact_cli_confirmation() {
    assert_eq!(
        claude_status("Status: ✔ Connected".as_bytes()),
        SignIn::Connected
    );
    assert_eq!(
        claude_status(b"Status: ! Needs authentication"),
        SignIn::Required
    );
    assert_eq!(
        claude_status(b"Description: Connected\nStatus: Unknown"),
        SignIn::Unverified
    );
}

fn codex_statuses(data: &[u8]) -> BTreeMap<String, SignIn> {
    let Ok(entries) = serde_json::from_slice::<Vec<serde_json::Value>>(data) else {
        return BTreeMap::new();
    };
    entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry["name"].as_str()?.to_owned();
            let state = match entry["auth_status"].as_str() {
                _ if entry["enabled"] != true => SignIn::Unverified,
                Some("o_auth" | "oauth") => SignIn::Connected,
                Some("not_logged_in") => SignIn::Required,
                _ => SignIn::Unverified,
            };
            Some((name, state))
        })
        .collect()
}

#[allow(
    clippy::disallowed_methods,
    reason = "wall clock limit for CLI sign-in checks"
)]
async fn check_codex() -> BTreeMap<String, SignIn> {
    let client = McpClient::Codex;
    let mut command = smol::process::Command::new(client.binary());
    command
        .kill_on_drop(true)
        .envs(client.env())
        .current_dir(paths::config_dir().join("codex"))
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .args(["mcp", "list", "--json"]);
    smol::future::race(
        async {
            match command.output().await {
                Ok(output) if output.status.success() => codex_statuses(&output.stdout),
                _ => BTreeMap::new(),
            }
        },
        async {
            smol::Timer::after(Duration::from_secs(35)).await;
            BTreeMap::new()
        },
    )
    .await
}

#[test]
fn codex_configuration_alone_does_not_verify_access() {
    let statuses=codex_statuses(br#"[{"name":"configured","enabled":true},{"name":"ready","enabled":true,"auth_status":"o_auth"},{"name":"disabled","enabled":false,"auth_status":"o_auth"}]"#);
    assert_eq!(statuses.get("configured"), Some(&SignIn::Unverified));
    assert_eq!(statuses.get("ready"), Some(&SignIn::Connected));
    assert_eq!(statuses.get("disabled"), Some(&SignIn::Unverified));
}

fn claude_auth_cache_path() -> PathBuf {
    paths::config_dir()
        .join("claude")
        .join("mcp-needs-auth-cache.json")
}

/// Claude Code records the servers whose sign-in has lapsed in a small
/// cache file; Brainz reads it to show "sign-in needed" without probing.
pub fn needs_sign_in(client: McpClient, server: &str) -> bool {
    if client != McpClient::Claude {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(claude_auth_cache_path()) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    value
        .as_object()
        .is_some_and(|map| map.keys().any(|key| key.eq_ignore_ascii_case(server)))
}

fn clear_sign_in_needed(server: &str) {
    let path = claude_auth_cache_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    if let Some(map) = value.as_object_mut() {
        map.retain(|key, _| !key.eq_ignore_ascii_case(server));
        if let Ok(text) = serde_json::to_string(&value) {
            std::fs::write(&path, text).ok();
        }
    }
}

/// The configured Claude connector names, for matching a name an agent
/// mentions ("granola") back to the real server key.
pub fn claude_server_names() -> Vec<String> {
    read_claude_servers().keys().cloned().collect()
}

/// The connector names one client has configured, so a Codex chat never
/// gets told to reconnect a server only Claude knows about.
pub fn server_names_for(client: McpClient) -> Vec<String> {
    match client {
        McpClient::Claude => claude_server_names(),
        McpClient::Codex => read_codex_servers().keys().cloned().collect(),
    }
}

/// The spelling-insensitive key two connector names share ("granola",
/// "granola-mcp", "Granola"), for matching a name a chat mentions.
pub fn connector_key(name: &str) -> String {
    Connector::key(name)
}

/// The name the client's own config uses for a connector, since Claude
/// and Codex spell the same server differently ("Amplitude" vs
/// "amplitude") and `mcp login` only knows its own spelling.
pub fn server_name_for(client: McpClient, name: &str) -> Option<String> {
    server_names_for(client)
        .into_iter()
        .find(|known| Connector::key(known) == Connector::key(name))
}

/// Runs `claude mcp login <server>` (or the Codex equivalent) in the
/// terminal panel, which is shown while the browser sign-in happens and
/// swapped back for whatever panel was up when it finishes.
pub fn spawn_mcp_login(
    workspace: WeakEntity<Workspace>,
    client: McpClient,
    server: String,
    window: &mut Window,
    cx: &mut App,
) -> Task<Result<()>> {
    let Some(workspace_entity) = workspace.upgrade() else {
        return Task::ready(Err(anyhow!("workspace closed")));
    };
    let Some(server) = server_name_for(client, &server) else {
        return Task::ready(Err(anyhow!(
            "{} has no connector named {server}; add it from the MCP tab first",
            client.name()
        )));
    };
    let Some(terminal_panel) = workspace_entity.read(cx).panel::<TerminalPanel>(cx) else {
        return Task::ready(Err(anyhow!("Terminal panel is unavailable")));
    };
    let previous_panel = workspace_entity
        .read(cx)
        .dock_at_position(DockPosition::Bottom)
        .read(cx)
        .active_panel_index();
    let label = format!("Reconnect {server} ({})", client.name());
    let spawn = task::SpawnInTerminal {
        id: task::TaskId(format!("brainz-mcp-login-{}-{server}", client.name())),
        full_label: label.clone(),
        label: label.clone(),
        command: None,
        args: Vec::new(),
        command_label: label,
        env: client.env(),
        use_new_terminal: true,
        allow_concurrent_runs: true,
        cwd: Some(paths::config_dir().join(client.name().to_ascii_lowercase())),
        hide: task::HideStrategy::OnSuccess,
        shell: task::Shell::WithArguments {
            program: client.binary(),
            args: vec!["mcp".to_owned(), "login".to_owned(), server.clone()],
            title_override: None,
        },
        ..Default::default()
    };
    window.spawn(cx, async move |cx| {
        let terminal = terminal_panel
            .update_in(cx, |terminal_panel, window, cx| {
                terminal_panel.spawn_task(&spawn, window, cx)
            })?
            .await?;
        workspace
            .update_in(cx, |workspace, window, cx| {
                workspace.open_panel::<TerminalPanel>(window, cx);
            })
            .ok();
        let exit = terminal
            .read_with(cx, |terminal, cx| terminal.wait_for_completed_task(cx))?
            .await;
        let result = match exit {
            Some(status) if status.success() => {
                if client == McpClient::Claude {
                    match check_claude(&server).await {
                        SignIn::Connected => clear_sign_in_needed(&server),
                        SignIn::Required => {
                            return Err(anyhow!(
                                "Finish sign-in in your browser, then retry {server}."
                            ));
                        }
                        _ => {
                            return Err(anyhow!(
                                "Couldn’t verify {server} in Claude. Refresh to check again."
                            ));
                        }
                    }
                }
                Ok(())
            }
            Some(status) => Err(anyhow!(
                "`{} mcp login {server}` exited with {:?}",
                client.name().to_lowercase(),
                status.code()
            )),
            None => Err(anyhow!("the sign-in command ended without an exit status")),
        };
        if result.is_err() {
            return result;
        }
        workspace
            .update_in(cx, |workspace, window, cx| {
                if let Some(index) = previous_panel {
                    workspace
                        .dock_at_position(DockPosition::Bottom)
                        .update(cx, |dock, cx| dock.activate_panel(index, window, cx));
                }
            })
            .ok();
        result.with_context(|| format!("reconnecting {server}"))
    })
}

/// After this many dismissals the banner stops asking about a connector,
/// until it is reconnected from the Connectors tab or anywhere else.
const DISMISSALS_BEFORE_QUIET: u32 = 3;

fn dismissals_file() -> std::path::PathBuf {
    paths::data_dir().join("mcp-reconnect-dismissals.json")
}

/// How many times each connector's reconnect banner has been dismissed,
/// kept across launches.
fn load_dismissals() -> std::collections::HashMap<String, u32> {
    std::fs::read_to_string(dismissals_file())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_dismissals(counts: &std::collections::HashMap<String, u32>) {
    if let Ok(text) = serde_json::to_string_pretty(counts) {
        if let Err(error) = std::fs::write(dismissals_file(), text) {
            log::warn!("saving reconnect dismissals: {error}");
        }
    }
}

/// Brainz: the "needs reconnecting" banner above the file tree, styled like
/// the Sync and prep banners. Fed by a chat that hits a lapsed connector
/// (which also hands over what to do once it is back) and by Claude's own
/// needs-auth cache, so it shows for any connector, chat or not.
pub struct McpBanner {
    pending: Option<PendingReconnect>,
    reconnecting: bool,
    dismissed: std::collections::HashSet<String>,
    /// Dismissals per connector, saved; at [`DISMISSALS_BEFORE_QUIET`] the
    /// banner never asks about that connector again.
    dismiss_counts: std::collections::HashMap<String, u32>,
    _task: Option<Task<()>>,
}

struct PendingReconnect {
    server: String,
    client: McpClient,
    /// Runs after a successful sign-in: the chat resends the message that
    /// hit the wall.
    after: Option<Box<dyn FnOnce(&mut Window, &mut App)>>,
}

struct GlobalMcpBanner(Entity<McpBanner>);

impl Global for GlobalMcpBanner {}

pub fn banner_state(cx: &App) -> Option<Entity<McpBanner>> {
    cx.try_global::<GlobalMcpBanner>().map(|g| g.0.clone())
}

/// A conversation found a connector whose sign-in has lapsed.
pub fn flag_reconnect(
    server: String,
    client: McpClient,
    after: Option<Box<dyn FnOnce(&mut Window, &mut App)>>,
    cx: &mut App,
) {
    let Some(state) = banner_state(cx) else {
        return;
    };
    state.update(cx, |state, cx| {
        if state.reconnecting {
            return;
        }
        let same = state
            .pending
            .as_ref()
            .is_some_and(|pending| Connector::key(&pending.server) == Connector::key(&server));
        if same && after.is_none() {
            return;
        }
        if state.is_quiet(&server) {
            return;
        }
        state.dismissed.remove(&Connector::key(&server));
        state.pending = Some(PendingReconnect {
            server,
            client,
            after,
        });
        cx.notify();
    });
}

impl McpBanner {
    /// Dismissed often enough that it should not ask again.
    fn is_quiet(&self, server: &str) -> bool {
        self.dismiss_counts
            .get(&Connector::key(server))
            .is_some_and(|count| *count >= DISMISSALS_BEFORE_QUIET)
    }

    /// Nothing pending from a chat: fall back to Claude's needs-auth cache.
    fn adopt_from_cache(&mut self) {
        if self.pending.is_some() || self.reconnecting {
            return;
        }
        let lapsed = claude_server_names().into_iter().find(|server| {
            needs_sign_in(McpClient::Claude, server)
                && !self.dismissed.contains(&Connector::key(server))
                && !self.is_quiet(server)
        });
        if let Some(server) = lapsed {
            self.pending = Some(PendingReconnect {
                server,
                client: McpClient::Claude,
                after: None,
            });
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.pending.take() {
            let key = Connector::key(&pending.server);
            *self.dismiss_counts.entry(key.clone()).or_default() += 1;
            save_dismissals(&self.dismiss_counts);
            self.dismissed.insert(key);
        }
        cx.notify();
    }

    fn reconnect(
        &mut self,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pending) = self.pending.as_ref() else {
            return;
        };
        if self.reconnecting {
            return;
        }
        let server = pending.server.clone();
        let client = pending.client;
        self.reconnecting = true;
        cx.notify();
        let task = spawn_mcp_login(workspace.clone(), client, server.clone(), window, cx);
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let after = this
                .update(cx, |this, cx| {
                    this.reconnecting = false;
                    let after = match &result {
                        Ok(()) => this.pending.take().and_then(|pending| pending.after),
                        Err(_) => None,
                    };
                    // Reconnected: it is wanted again, so start counting
                    // dismissals afresh.
                    if result.is_ok()
                        && this.dismiss_counts.remove(&Connector::key(&server)).is_some()
                    {
                        save_dismissals(&this.dismiss_counts);
                    }
                    cx.notify();
                    after
                })
                .ok()
                .flatten();
            let message = match &result {
                Ok(()) if after.is_some() => format!("{server} reconnected. Your message is being sent again."),
                Ok(()) => format!("{server} reconnected."),
                Err(error) => format!("Could not reconnect {server}: {error:#}"),
            };
            workspace
                .update_in(cx, |workspace, window, cx| {
                    if let Some(after) = after {
                        after(window, cx);
                    }
                    let id = workspace::notifications::NotificationId::unique::<McpBanner>();
                    workspace.show_notification(id.clone(), cx, |cx| {
                        cx.new(|cx| {
                            workspace::notifications::simple_message_notification::MessageNotification::new(message, cx)
                        })
                    });
                    cx.spawn(async move |workspace, cx| {
                        cx.background_executor().timer(Duration::from_secs(8)).await;
                        workspace
                            .update(cx, |workspace, cx| workspace.dismiss_notification(&id, cx))
                            .ok();
                    })
                    .detach();
                })
                .ok();
        }));
    }
}

/// The banner element for the project panel, or nothing when no connector
/// needs attention.
pub fn render_banner(workspace: &WeakEntity<Workspace>, cx: &mut App) -> Option<gpui::AnyElement> {
    let state = banner_state(cx)?;
    state.update(cx, |state, _| state.adopt_from_cache());
    let (server, client_name, reconnecting) = {
        let state = state.read(cx);
        let pending = state.pending.as_ref()?;
        (
            pending.server.clone(),
            pending.client.name(),
            state.reconnecting,
        )
    };
    let colors = cx.theme().colors();
    let glyph: gpui::AnyElement = match logo_for(&server) {
        Some(path) => gpui::img(path.to_owned())
            .size(px(14.))
            .object_fit(gpui::ObjectFit::Contain)
            .into_any_element(),
        None => Icon::new(IconName::BrainzMcp)
            .size(IconSize::Small)
            .color(Color::Muted)
            .into_any_element(),
    };
    // Brainz: a quiet row, not a card: the connector, a short note, and a
    // text link to sign in again. The dismiss shows on hover.
    let action: gpui::AnyElement = if reconnecting {
        div()
            .flex_none()
            .w(px(28.))
            .child(ui::bouncing_dots(
                "brainz-mcp-banner-dots",
                colors.text_accent,
            ))
            .into_any_element()
    } else {
        div()
            .id("brainz-mcp-banner-reconnect")
            .flex_none()
            .text_size(TextSize::Small.rems(cx))
            .text_color(colors.text_accent)
            .cursor_pointer()
            .hover(|this| this.underline())
            .child("Reconnect")
            .tooltip(Tooltip::text(format!(
                "Sign in again in {client_name}: a short sign-in in the panel that finishes in your browser"
            )))
            .on_click({
                let state = state.clone();
                let workspace = workspace.clone();
                move |_, window, cx| {
                    state.update(cx, |state, cx| {
                        state.reconnect(workspace.clone(), window, cx)
                    });
                }
            })
            .into_any_element()
    };
    Some(
        h_flex()
            .id("brainz-mcp-banner")
            .group("brainz-mcp-banner")
            .w_full()
            .px_1()
            .child(
                h_flex()
                    .w_full()
                    .h(px(30.))
                    .pl(px(13.))
                    .pr(px(5.))
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .hover(|this| this.bg(colors.element_hover))
                    .child(
                        div()
                            .flex_none()
                            .size(px(16.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(glyph),
                    )
                    .child(
                        div().min_w_0().flex_1().child(
                            Label::new(server)
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        ),
                    )
                    .child(action)
                    .child(
                        div().visible_on_hover("brainz-mcp-banner").child(
                            IconButton::new("brainz-mcp-banner-dismiss", IconName::Close)
                                .icon_size(IconSize::XSmall)
                                .icon_color(Color::Muted)
                                .tooltip(Tooltip::text("Dismiss"))
                                .on_click({
                                    let state = state.clone();
                                    move |_, _, cx| {
                                        state.update(cx, |state, cx| state.dismiss(cx));
                                    }
                                }),
                        ),
                    ),
            )
            .into_any_element(),
    )
}

const HEALTH_INTERVAL: Duration = Duration::from_secs(60);

/// Brainz: reachability of each connector, refreshed every minute. Keyed by
/// connector name; `None` means healthy, `Some(reason)` means down.
pub struct McpHealth {
    results: BTreeMap<String, Option<String>>,
    _poll: Option<Task<()>>,
}

struct GlobalMcpHealth(Entity<McpHealth>);

impl Global for GlobalMcpHealth {}

pub fn health(cx: &App) -> Option<Entity<McpHealth>> {
    cx.try_global::<GlobalMcpHealth>().map(|g| g.0.clone())
}

impl McpHealth {
    pub fn failing(&self) -> Vec<(String, String)> {
        self.results
            .iter()
            .filter_map(|(name, result)| result.clone().map(|reason| (name.clone(), reason)))
            .collect()
    }

    fn status_of(&self, name: &str) -> Option<&Option<String>> {
        self.results.get(name)
    }

    fn start_polling(&mut self, cx: &mut Context<Self>) {
        self._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                let results = cx
                    .background_spawn(async move {
                        load_connectors()
                            .into_iter()
                            .map(|connector| {
                                pin_refresh_scopes_once(&connector);
                                let reason = probe(&connector);
                                (connector.name, reason)
                            })
                            .collect::<BTreeMap<_, _>>()
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if this.results != results {
                            this.results = results;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(HEALTH_INTERVAL).await;
            }
        }));
    }
}

/// Claude Code only requests the scopes a server's protected-resource
/// metadata lists, so when `offline_access` is advertised by the
/// authorization server but not there (Amplitude, Granola), it never gets
/// a refresh token and the sign-in lapses when the access token expires,
/// usually daily. Pinning `oauth.scopes` on the server entry makes Claude
/// add `offline_access`, so the next sign-in sticks. Once per server per
/// launch; servers with their own `oauth` block are left alone.
/// Blocking on purpose: only ever runs on the background executor.
#[allow(clippy::disallowed_methods)]
fn pin_refresh_scopes_once(connector: &Connector) {
    static DONE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let done = DONE.get_or_init(Default::default);
    if !done
        .lock()
        .map(|mut set| set.insert(connector.name.clone()))
        .unwrap_or(false)
    {
        return;
    }
    let Some(config) = &connector.claude else {
        return;
    };
    if !matches!(
        config.get("type").and_then(|value| value.as_str()),
        Some("http") | Some("sse")
    ) || config.get("oauth").is_some()
    {
        return;
    }
    let Some(url) = config.get("url").and_then(|value| value.as_str()) else {
        return;
    };
    let Ok(parsed) = url::Url::parse(url) else {
        return;
    };
    let origin = parsed.origin().ascii_serialization();
    let fetch_json = |url: &str| -> Option<serde_json::Value> {
        let output = std::process::Command::new("/usr/bin/curl")
            .args([
                "-sS",
                "--max-time",
                "8",
                "-H",
                "accept: application/json",
                url,
            ])
            .output()
            .ok()?;
        serde_json::from_slice(&output.stdout).ok()
    };
    let resource =
        fetch_json(&format!("{origin}/.well-known/oauth-protected-resource")).or_else(|| {
            fetch_json(&format!(
                "{origin}/.well-known/oauth-protected-resource{}",
                parsed.path()
            ))
        });
    let Some(resource) = resource else {
        return;
    };
    let strings = |value: Option<&serde_json::Value>| -> Vec<String> {
        value
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let resource_scopes = strings(resource.get("scopes_supported"));
    let auth_server = strings(resource.get("authorization_servers"))
        .into_iter()
        .next()
        .unwrap_or_else(|| origin.clone());
    let auth_server = auth_server.trim_end_matches('/').to_owned();
    let metadata = fetch_json(&format!(
        "{auth_server}/.well-known/oauth-authorization-server"
    ))
    .or_else(|| fetch_json(&format!("{auth_server}/.well-known/openid-configuration")));
    let Some(metadata) = metadata else {
        return;
    };
    let server_scopes = strings(metadata.get("scopes_supported"));
    if resource_scopes.is_empty()
        || resource_scopes
            .iter()
            .any(|scope| scope == "offline_access")
        || !server_scopes.iter().any(|scope| scope == "offline_access")
    {
        return;
    }
    let mut scopes = resource_scopes;
    scopes.push("offline_access".to_owned());
    let scopes = scopes.join(" ");
    match set_claude_server_oauth_scopes(&connector.name, &scopes) {
        Ok(()) => log::info!(
            "brainz mcp: pinned oauth scopes for {} so Claude keeps a refresh token: {scopes}",
            connector.name
        ),
        Err(error) => log::warn!(
            "brainz mcp: could not pin scopes for {}: {error:#}",
            connector.name
        ),
    }
}

/// Writes `oauth.scopes` on one server in Brainz's Claude config, leaving
/// the rest of the entry as it is.
fn set_claude_server_oauth_scopes(name: &str, scopes: &str) -> Result<()> {
    let path = claude_config_path();
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let mut json: serde_json::Value = serde_json::from_str(&text)?;
    let server = json
        .get_mut("mcpServers")
        .and_then(|servers| servers.get_mut(name))
        .and_then(|server| server.as_object_mut())
        .ok_or_else(|| anyhow!("{name} is not in mcpServers"))?;
    server.insert("oauth".into(), serde_json::json!({ "scopes": scopes }));
    std::fs::write(&path, serde_json::to_string_pretty(&json)?)?;
    Ok(())
}

/// Checks one connector without touching its auth: an HTTP server counts as
/// up when it answers at all (401/403 from an OAuth server is fine); a stdio
/// server counts as up when its command can be found.
/// Blocking on purpose: probes only ever run on the background executor.
#[allow(clippy::disallowed_methods)]
fn probe(connector: &Connector) -> Option<String> {
    if connector.transport == "HTTP" || connector.transport == "SSE" {
        let url = connector.detail.trim();
        if url.is_empty() {
            return Some("no URL configured".into());
        }
        let output = std::process::Command::new("/usr/bin/curl")
            .args([
                "-sS",
                "-o",
                "/dev/null",
                "-w",
                "%{http_code}",
                "--max-time",
                "8",
                "-X",
                "POST",
                "-H",
                "content-type: application/json",
                "--data",
                "{}",
                url,
            ])
            .output();
        match output {
            Ok(output) if output.status.success() => {
                let code = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                match code.parse::<u16>() {
                    Ok(code) if code >= 500 => Some(format!("server error (HTTP {code})")),
                    Ok(0) | Err(_) => Some("no response".into()),
                    Ok(_) => None,
                }
            }
            Ok(output) => Some(
                String::from_utf8_lossy(&output.stderr)
                    .trim()
                    .trim_start_matches("curl: ")
                    .to_owned(),
            ),
            Err(error) => Some(format!("couldn't run curl: {error}")),
        }
    } else {
        let command = connector
            .detail
            .split_whitespace()
            .next()
            .unwrap_or_default();
        if command.is_empty() {
            return Some("no command configured".into());
        }
        let path = std::env::var("PATH").unwrap_or_default();
        let search = format!("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:{path}");
        let found = std::path::Path::new(command).is_file()
            || std::env::split_paths(&search).any(|dir| dir.join(command).is_file());
        if found {
            None
        } else {
            Some(format!("command `{command}` not found"))
        }
    }
}

actions!(
    brainz_mcp,
    [
        /// Opens the MCP connectors tab.
        OpenMcp
    ]
);

pub fn init(cx: &mut App) {
    if cx.try_global::<GlobalMcpBanner>().is_none() {
        let banner = cx.new(|_| McpBanner {
            pending: None,
            reconnecting: false,
            dismissed: Default::default(),
            dismiss_counts: load_dismissals(),
            _task: None,
        });
        cx.set_global(GlobalMcpBanner(banner));
    }
    let health = cx.new(|cx| {
        let mut health = McpHealth {
            results: BTreeMap::new(),
            _poll: None,
        };
        health.start_polling(cx);
        health
    });
    cx.set_global(GlobalMcpHealth(health));
    // Agents get the brain's canvas tools without a setting or a Connect
    // click: each brain that opens is added to Brainz's Claude and Codex.
    cx.observe_new(|_: &mut Workspace, window, cx| {
        let Some(window) = window else {
            return;
        };
        cx.spawn_in(window, async move |workspace, cx| {
            for _ in 0..50 {
                let root = workspace
                    .read_with(cx, |workspace, cx| {
                        workspace.root_paths(cx).first().cloned()
                    })
                    .ok()
                    .flatten();
                if let Some(root) = root {
                    cx.background_spawn(async move {
                        if let Err(error) = connect_canvas(&root) {
                            log::info!("brainz mcp: canvas tools not connected: {error:#}");
                        }
                    })
                    .await;
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
        })
        .detach();
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &OpenMcp, window, cx| {
            McpView::open(workspace, window, cx);
        });
    })
    .detach();
}

#[derive(Debug, Clone)]
struct Connector {
    name: String,
    transport: String,
    detail: String,
    logo: Option<&'static str>,
    /// The server as Claude's `.claude.json` has it, if present.
    claude: Option<serde_json::Value>,
    /// The server as Codex's `config.toml` has it, if present.
    codex: Option<toml::Value>,
}

impl Connector {
    fn hosted_login(&self) -> bool {
        HOSTED_CONNECTORS.iter().any(|entry| {
            let HostedTransport::Http { url } = entry.transport else {
                return false;
            };
            Self::key(entry.name) == Self::key(&self.name)
                && self
                    .claude
                    .as_ref()
                    .is_none_or(|config| config["type"] == "http" && config["url"] == url)
                && self.codex.as_ref().is_none_or(|config| {
                    config.get("url").and_then(toml::Value::as_str) == Some(url)
                })
        })
    }

    fn canvas(&self) -> Option<String> {
        if !self.name.starts_with("brainz-canvas-") {
            return None;
        }
        let args = self
            .claude
            .as_ref()
            .and_then(|item| item.get("args"))
            .cloned()
            .or_else(|| serde_json::to_value(self.codex.as_ref()?.get("args")?).ok())?;
        let values = args.as_array()?;
        if values.first()?.as_str()? != "canvas" || values.get(1)?.as_str()? != "--workspace" {
            return None;
        }
        Some(
            std::path::Path::new(values.get(2)?.as_str()?)
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn key(name: &str) -> String {
        name.trim()
            .to_lowercase()
            .replace("-mcp", "")
            .replace("_mcp", "")
    }
}

pub(crate) fn logo_for(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    if lower == "calendar" || lower == "brainz:calendar" {
        Some("icons/brainz/calendar.svg")
    } else if lower == "github" {
        Some("icons/github.svg")
    } else if lower == "notes" {
        Some("icons/brainz/brief.svg")
    } else if matches!(lower.as_str(), "drive" | "gmail" | "slides" | "sheets") {
        Some("icons/ai_google.svg")
    } else if lower == "looker" {
        Some("icons/brainz/logos/looker.png")
    } else if lower == "salesforce" {
        Some("icons/brainz/logos/salesforce.svg")
    } else if lower.contains("greenhouse") {
        Some("icons/brainz/brief.svg")
    } else if lower.contains("brighthire") {
        Some("icons/brainz/meeting.svg")
    } else if lower.contains("amplitude") {
        Some("icons/brainz/logos/amplitude.png")
    } else if lower.contains("mobbin") {
        Some("icons/brainz/logos/mobbin.png")
    } else if lower.contains("mixpanel") {
        Some("icons/brainz/logos/mixpanel.svg")
    } else if lower.contains("posthog") {
        Some("icons/brainz/logos/posthog.png")
    } else if lower.contains("slack") {
        Some("icons/brainz/logos/slack.png")
    } else if lower.contains("granola") {
        Some("icons/brainz/logos/granola.png")
    } else if lower.contains("dropbox") {
        Some("icons/brainz/logos/dropbox.png")
    } else if lower.contains("linear") {
        Some("icons/brainz/logos/linear.png")
    } else if lower.contains("figma") {
        Some("icons/brainz/logos/figma.png")
    } else if lower.contains("vapi") {
        Some("icons/brainz/logos/vapi.png")
    } else if lower.contains("atlassian") || lower.contains("jira") || lower.contains("confluence")
    {
        Some("icons/brainz/logos/atlassian.png")
    } else if lower.contains("glean") {
        Some("icons/brainz/logos/glean.png")
    } else if lower.contains("asana") {
        Some("icons/brainz/logos/asana.png")
    } else if lower.contains("notion") {
        Some("icons/brainz/logos/notion.png")
    } else if lower.contains("miro") {
        Some("icons/brainz/logos/miro.png")
    } else if lower.contains("vercel") {
        Some("icons/brainz/logos/vercel.png")
    } else if lower.contains("railway") {
        Some("icons/brainz/logos/railway.png")
    } else if lower.contains("wispr") {
        Some("icons/brainz/logos/wisprflow.png")
    } else if lower.contains("myman") || lower.contains("my-man") || lower.contains("my_man") {
        Some("icons/brainz/logos/myman.png")
    } else {
        None
    }
}

/// A hosted (remote, OAuth) connector Brainz can set up in one click, so
/// "let's connect Notion" does not end in a shell command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostedConnector {
    pub name: &'static str,
    pub label: &'static str,
    pub transport: HostedTransport,
    pub blurb: &'static str,
}

/// How a catalog connector is reached: a remote OAuth server, or a local
/// command (no sign-in; Connect just writes the config).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostedTransport {
    Http {
        url: &'static str,
    },
    Stdio {
        command: &'static str,
        args: &'static [&'static str],
    },
}

pub const HOSTED_CONNECTORS: &[HostedConnector] = &[
    HostedConnector {
        name: "greenhouse",
        label: "Greenhouse",
        transport: HostedTransport::Http {
            url: "https://mcp.greenhouse.io/mcp",
        },
        blurb: "Interview kits and questions · Connect Codex for meeting prep",
    },
    HostedConnector {
        name: "granola",
        label: "Granola",
        transport: HostedTransport::Http {
            url: "https://mcp.granola.ai/mcp",
        },
        blurb: "Search meeting notes and transcripts from Granola",
    },
    HostedConnector {
        name: "notion",
        label: "Notion",
        transport: HostedTransport::Http {
            url: "https://mcp.notion.com/mcp",
        },
        blurb: "Pages, databases, and search in your Notion workspace",
    },
    HostedConnector {
        name: "atlassian",
        label: "Jira",
        transport: HostedTransport::Http {
            url: "https://mcp.atlassian.com/v2/mcp",
        },
        blurb: "Search and update Jira issues through Atlassian Rovo",
    },
    HostedConnector {
        name: "mixpanel",
        label: "Mixpanel",
        transport: HostedTransport::Http {
            url: "https://mcp.mixpanel.com/mcp",
        },
        blurb: "Research adoption, funnels and experiments",
    },
    HostedConnector {
        name: "mobbin",
        label: "Mobbin",
        transport: HostedTransport::Http {
            url: "https://api.mobbin.com/mcp",
        },
        blurb: "Find design references across screens, flows and sections",
    },
    HostedConnector {
        name: "miro",
        label: "Miro",
        // Miro's OAuth-enabled remote MCP endpoint, scoped to the team
        // selected during sign-in.
        transport: HostedTransport::Http {
            url: "https://mcp.miro.com/",
        },
        blurb: "Read and create boards, diagrams, documents, and comments in Miro",
    },
    HostedConnector {
        name: "vercel",
        label: "Vercel",
        transport: HostedTransport::Http {
            url: "https://mcp.vercel.com",
        },
        blurb: "Projects, deployments, and logs on Vercel",
    },
    HostedConnector {
        name: "railway",
        label: "Railway",
        transport: HostedTransport::Http {
            url: "https://mcp.railway.com",
        },
        blurb: "Projects, services, deployments, and logs on Railway",
    },
    HostedConnector {
        name: "dropbox",
        label: "Dropbox",
        // From https://help.dropbox.com/integrations/connect-dropbox-mcp-server
        transport: HostedTransport::Http {
            url: "https://mcp.dropbox.com/mcp",
        },
        blurb: "Files, folders, and search in your Dropbox",
    },
    HostedConnector {
        name: "wisprflow",
        label: "Wispr Flow",
        // From https://api.wisprflow.ai/.well-known/oauth-protected-resource
        transport: HostedTransport::Http {
            url: "https://api.wisprflow.ai/connect/mcp",
        },
        blurb: "Meetings, notes, and calendar from Wispr Flow",
    },
    HostedConnector {
        name: crate::myman::READ_CONNECTOR,
        label: "My Man",
        // My Man ships its own read-only companion inside the export
        // folder; it reads the folder from MYMAN_BRAIN_ROOT.
        transport: HostedTransport::Stdio {
            command: "node",
            args: &["~/MyManBrain/tools/server.mjs"],
        },
        blurb: "Search meetings, notes, screenshots, and dictations from My Man",
    },
    HostedConnector {
        name: crate::myman::ACTIONS_CONNECTOR,
        label: "My Man actions",
        // The app-actions companion talks to the running app over its local
        // socket; My Man's Settings → Agents decides what it may do.
        transport: HostedTransport::Stdio {
            command: "node",
            args: &["~/MyManBrain/tools/app-server.mjs"],
        },
        blurb: "Take screenshots, start recordings, and save notes in My Man",
    },
];

impl HostedConnector {
    pub fn title(&self) -> String {
        self.label.to_owned()
    }

    pub fn logo(&self) -> Option<&'static str> {
        logo_for(self.name)
    }

    fn is_jira(server: &str) -> bool {
        matches!(Connector::key(server).as_str(), "jira" | "atlassian")
    }

    fn is_configured(&self, configured: &[String]) -> bool {
        configured.iter().any(|server| {
            Connector::key(server) == Connector::key(self.name)
                || (self.name == "atlassian" && Self::is_jira(server))
        })
    }

    pub fn mentioned_needing_setup(
        text: &str,
        client: McpClient,
    ) -> Option<&'static HostedConnector> {
        Self::mentioned_missing(text, &server_names_for(client))
    }

    fn mentioned_missing(text: &str, configured: &[String]) -> Option<&'static HostedConnector> {
        let lower = text.to_lowercase();
        if !["connect", "integrat", "mcp", "install", "plugin"]
            .iter()
            .any(|word| lower.contains(word))
        {
            return None;
        }
        let reported_unavailable = [
            "isn't connected",
            "isn’t connected",
            "not connected",
            "not installed",
            "isn't installed",
            "isn’t installed",
        ]
        .iter()
        .any(|phrase| lower.contains(phrase));
        HOSTED_CONNECTORS.iter().find(|hosted| {
            !hosted.is_myman()
                && (lower.contains(hosted.name) || lower.contains(&hosted.label.to_lowercase()))
                && (!hosted.is_configured(configured) || reported_unavailable)
        })
    }

    /// Writes the connector into the client's config; the caller then runs
    /// the sign-in.
    pub fn add(&self, client: McpClient, myman: Option<&crate::myman::MyMan>) -> Result<()> {
        if self.is_myman() {
            let companion = myman.context("Install and configure the optional companion first.")?;
            anyhow::ensure!(companion.has_companion(), "No companion found.");
            #[cfg(target_os = "macos")]
            if self.name == crate::myman::ACTIONS_CONNECTOR {
                crate::myman::register_actions(&companion.root)?;
                let launch = serde_json::json!({"type":"stdio","command":std::env::current_exe()?,"args":["--brainz-myman-actions"]});
                return match client {
                    McpClient::Claude => connect_claude(self.name, launch),
                    McpClient::Codex => connect_codex(self.name, claude_to_codex(&launch)),
                };
            }
        }
        match (client, self.transport) {
            (McpClient::Claude, HostedTransport::Http { url }) => {
                connect_claude(self.name, serde_json::json!({ "type": "http", "url": url }))
            }
            (McpClient::Claude, HostedTransport::Stdio { command, args }) => {
                let (args, env) = self.stdio_launch(args, myman);
                let mut config = serde_json::json!({
                    "type": "stdio",
                    "command": command,
                    "args": args,
                });
                if !env.is_empty() {
                    let env: serde_json::Map<String, serde_json::Value> = env
                        .into_iter()
                        .map(|(key, value)| (key, value.into()))
                        .collect();
                    config["env"] = serde_json::Value::Object(env);
                }
                connect_claude(self.name, config)
            }
            (McpClient::Codex, HostedTransport::Http { url }) => {
                let mut table = toml::map::Map::new();
                table.insert("url".into(), toml::Value::String(url.into()));
                connect_codex(self.name, toml::Value::Table(table))
            }
            (McpClient::Codex, HostedTransport::Stdio { command, args }) => {
                let (args, env) = self.stdio_launch(args, myman);
                let mut table = toml::map::Map::new();
                table.insert("command".into(), toml::Value::String(command.into()));
                table.insert(
                    "args".into(),
                    toml::Value::Array(args.into_iter().map(toml::Value::String).collect()),
                );
                if !env.is_empty() {
                    let env: toml::map::Map<String, toml::Value> = env
                        .into_iter()
                        .map(|(key, value)| (key, toml::Value::String(value)))
                        .collect();
                    table.insert("env".into(), toml::Value::Table(env));
                }
                connect_codex(self.name, toml::Value::Table(table))
            }
        }
    }

    /// The expanded arguments and env for a local connector. The My Man
    /// pair gets the configured export folder and machine id.
    fn stdio_launch(
        &self,
        args: &[&str],
        myman: Option<&crate::myman::MyMan>,
    ) -> (Vec<String>, Vec<(String, String)>) {
        let home = paths::home_dir().to_string_lossy().into_owned();
        let expand = |arg: &str| arg.replacen("~", &home, 1);
        if !self.is_myman() {
            return (args.iter().map(|arg| expand(arg)).collect(), Vec::new());
        }
        let root = myman
            .map(|myman| myman.root.clone())
            .unwrap_or_else(|| paths::home_dir().join(crate::myman::DEFAULT_ROOT));
        let default_root = format!("~/{}", crate::myman::DEFAULT_ROOT);
        let args = args
            .iter()
            .map(|arg| expand(&arg.replacen(&default_root, &root.to_string_lossy(), 1)))
            .collect();
        (args, crate::myman::companion_env(&root))
    }

    pub fn is_myman(&self) -> bool {
        self.name.starts_with(crate::myman::READ_CONNECTOR)
    }

    /// Every My Man connector already configured in a client gets its
    /// launch rewritten: a newly saved credential reaches the servers, and
    /// the older filesystem-server shape from before the bundled companion
    /// becomes the companion. Blocking file I/O: background executor.
    pub fn refresh_configured(myman: Option<&crate::myman::MyMan>) -> Result<()> {
        let claude = read_claude_servers();
        let codex = read_codex_servers();
        for hosted in HOSTED_CONNECTORS.iter().filter(|hosted| hosted.is_myman()) {
            if claude.contains_key(hosted.name) {
                hosted.add(McpClient::Claude, myman)?;
            }
            if codex.contains_key(hosted.name) {
                hosted.add(McpClient::Codex, myman)?;
            }
        }
        Ok(())
    }

    pub fn needs_login(&self) -> bool {
        matches!(self.transport, HostedTransport::Http { .. })
    }

    pub fn transport_label(&self) -> &'static str {
        match self.transport {
            HostedTransport::Http { .. } => "HTTP",
            HostedTransport::Stdio { .. } => "local",
        }
    }
}

fn claude_config_path() -> PathBuf {
    paths::config_dir().join("claude").join(".claude.json")
}

pub(crate) fn codex_config_path() -> PathBuf {
    paths::config_dir().join("codex").join("config.toml")
}

fn join_args(args: Option<&[String]>) -> String {
    args.map(|args| args.join(" ")).unwrap_or_default()
}

fn describe_claude(config: &serde_json::Value) -> (String, String) {
    let kind = config
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or("stdio");
    match kind {
        "http" | "sse" => (
            kind.to_uppercase(),
            config
                .get("url")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_owned(),
        ),
        _ => {
            let command = config
                .get("command")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let args: Vec<String> = config
                .get("args")
                .and_then(|value| value.as_array())
                .map(|args| {
                    args.iter()
                        .filter_map(|arg| arg.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default();
            (
                "STDIO".to_owned(),
                format!("{command} {}", join_args(Some(&args)))
                    .trim()
                    .to_owned(),
            )
        }
    }
}

fn describe_codex(config: &toml::Value) -> (String, String) {
    if let Some(url) = config.get("url").and_then(|value| value.as_str()) {
        return ("HTTP".to_owned(), url.to_owned());
    }
    let command = config
        .get("command")
        .and_then(|value| value.as_str())
        .unwrap_or_default();
    let args: Vec<String> = config
        .get("args")
        .and_then(|value| value.as_array())
        .map(|args| {
            args.iter()
                .filter_map(|arg| arg.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    (
        "STDIO".to_owned(),
        format!("{command} {}", join_args(Some(&args)))
            .trim()
            .to_owned(),
    )
}

fn read_claude_servers() -> serde_json::Map<String, serde_json::Value> {
    std::fs::read_to_string(claude_config_path())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|json| json.get("mcpServers").and_then(|v| v.as_object()).cloned())
        .unwrap_or_default()
}

pub(crate) fn read_codex_servers() -> toml::map::Map<String, toml::Value> {
    std::fs::read_to_string(codex_config_path())
        .ok()
        .and_then(|text| text.parse::<toml::Value>().ok())
        .and_then(|value| value.get("mcp_servers").and_then(|v| v.as_table()).cloned())
        .unwrap_or_default()
}

fn load_connectors() -> Vec<Connector> {
    let mut by_key: std::collections::BTreeMap<String, Connector> = Default::default();

    for (name, config) in read_claude_servers() {
        let (transport, detail) = describe_claude(&config);
        by_key
            .entry(Connector::key(&name))
            .or_insert_with(|| Connector {
                logo: logo_for(&name),
                name: name.clone(),
                transport,
                detail,
                claude: None,
                codex: None,
            })
            .claude = Some(config);
    }
    for (name, config) in read_codex_servers() {
        let (transport, detail) = describe_codex(&config);
        let entry = by_key
            .entry(Connector::key(&name))
            .or_insert_with(|| Connector {
                logo: logo_for(&name),
                name: name.clone(),
                transport,
                detail,
                claude: None,
                codex: None,
            });
        entry.codex = Some(config);
    }
    by_key.into_values().collect()
}

/// Translates a Codex `[mcp_servers.x]` table into Claude's JSON shape.
fn codex_to_claude(config: &toml::Value) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    if let Some(url) = config.get("url").and_then(|value| value.as_str()) {
        out.insert("type".into(), "http".into());
        out.insert("url".into(), url.into());
        if let Some(headers) = config.get("http_headers").and_then(|v| v.as_table()) {
            let headers: serde_json::Map<String, serde_json::Value> = headers
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.into())))
                .collect();
            out.insert("headers".into(), headers.into());
        }
    } else {
        out.insert("type".into(), "stdio".into());
        if let Some(command) = config.get("command").and_then(|value| value.as_str()) {
            out.insert("command".into(), command.into());
        }
        if let Some(args) = config.get("args").and_then(|value| value.as_array()) {
            let args: Vec<serde_json::Value> = args
                .iter()
                .filter_map(|arg| arg.as_str().map(|arg| arg.into()))
                .collect();
            out.insert("args".into(), args.into());
        }
        if let Some(env) = config.get("env").and_then(|value| value.as_table()) {
            let env: serde_json::Map<String, serde_json::Value> = env
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.into())))
                .collect();
            out.insert("env".into(), env.into());
        }
    }
    serde_json::Value::Object(out)
}

/// Translates a Claude `mcpServers.x` object into Codex's TOML shape.
fn claude_to_codex(config: &serde_json::Value) -> toml::Value {
    let mut out = toml::map::Map::new();
    let kind = config
        .get("type")
        .and_then(|value| value.as_str())
        .unwrap_or("stdio");
    if matches!(kind, "http" | "sse") {
        if let Some(url) = config.get("url").and_then(|value| value.as_str()) {
            out.insert("url".into(), toml::Value::String(url.into()));
        }
        if let Some(headers) = config.get("headers").and_then(|v| v.as_object()) {
            let headers: toml::map::Map<String, toml::Value> = headers
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.clone(), toml::Value::String(v.into())))
                })
                .collect();
            out.insert("http_headers".into(), toml::Value::Table(headers));
        }
    } else {
        if let Some(command) = config.get("command").and_then(|value| value.as_str()) {
            out.insert("command".into(), toml::Value::String(command.into()));
        }
        if let Some(args) = config.get("args").and_then(|value| value.as_array()) {
            let args: Vec<toml::Value> = args
                .iter()
                .filter_map(|arg| arg.as_str().map(|arg| toml::Value::String(arg.into())))
                .collect();
            out.insert("args".into(), toml::Value::Array(args));
        }
        if let Some(env) = config.get("env").and_then(|v| v.as_object()) {
            let env: toml::map::Map<String, toml::Value> = env
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str()
                        .map(|v| (k.clone(), toml::Value::String(v.into())))
                })
                .collect();
            out.insert("env".into(), toml::Value::Table(env));
        }
    }
    toml::Value::Table(out)
}

/// Adds the brain's canvas server to Brainz's Claude and Codex, leaving
/// them alone when it is already there. Development builds have no `cli`
/// helper beside the app, so they skip it.
fn connect_canvas(root: &std::path::Path) -> Result<()> {
    let root = root.canonicalize()?;
    match std::fs::read(paths::config_dir().join("canvas-workspace.json")) {
        Ok(bytes) => {
            let allowed: PathBuf = serde_json::from_slice(&bytes)?;
            if allowed.canonicalize()? != root {
                return Ok(());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let executable = std::env::current_exe()?
        .parent()
        .context("Brainz has no application folder")?
        .join("cli");
    anyhow::ensure!(executable.is_file(), "no canvas helper in this build");
    let suffix = brainz_canvas::legacy_board_id(&root);
    let name = format!(
        "brainz-canvas-{}",
        suffix.chars().skip(7).take(12).collect::<String>()
    );
    let config = serde_json::json!({"type":"stdio","command":executable,"args":["canvas","--workspace",root,"mcp"]});
    let claude_path = claude_config_path();
    let configured = std::fs::read_to_string(&claude_path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .is_some_and(|json| json["mcpServers"][&name] == config);
    if !configured {
        connect_claude(&name, config.clone())?;
    }
    let codex = claude_to_codex(&config);
    let codex_configured = std::fs::read_to_string(codex_config_path())
        .ok()
        .and_then(|text| text.parse::<toml::Value>().ok())
        .is_some_and(|value| {
            value
                .get("mcp_servers")
                .and_then(|servers| servers.get(&name))
                == Some(&codex)
        });
    if !codex_configured {
        connect_codex(&name, codex)?;
    }
    Ok(())
}

fn connect_claude(name: &str, config: serde_json::Value) -> anyhow::Result<()> {
    connect_claude_at(&claude_config_path(), name, config)
}

fn connect_claude_at(path: &std::path::Path, name: &str, config: serde_json::Value) -> Result<()> {
    let mut json = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<serde_json::Value>(&text).with_context(|| {
            format!(
                "{} contains invalid JSON; it has not been changed",
                path.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(error) => return Err(error.into()),
    };
    let object = json
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("{} is not a JSON object", path.display()))?;
    let servers = object
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    let servers = servers
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("mcpServers is not an object"))?;
    servers.insert(name.to_owned(), config);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    brainz_canvas::atomic_json(path, &json)
}

fn connect_codex(name: &str, config: toml::Value) -> anyhow::Result<()> {
    connect_codex_at(&codex_config_path(), name, config)
}

fn connect_codex_at(path: &std::path::Path, name: &str, config: toml::Value) -> Result<()> {
    use std::io::Write as _;
    let mut value = match std::fs::read_to_string(path) {
        Ok(text) => text.parse::<toml::Value>().with_context(|| {
            format!(
                "{} contains invalid TOML; it has not been changed",
                path.display()
            )
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            toml::Value::Table(Default::default())
        }
        Err(error) => return Err(error.into()),
    };
    let table = value
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("{} is not a TOML table", path.display()))?;
    let servers = table
        .entry("mcp_servers")
        .or_insert_with(|| toml::Value::Table(Default::default()));
    let servers = servers
        .as_table_mut()
        .ok_or_else(|| anyhow::anyhow!("mcp_servers is not a table"))?;
    let key = name.to_lowercase().replace(' ', "-");
    servers.insert(key, config);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary =
        tempfile::NamedTempFile::new_in(path.parent().context("Config has no containing folder")?)?;
    temporary.write_all(toml::to_string_pretty(&value)?.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct LookerSettings {
    editors: Option<[Entity<editor::Editor>; 3]>,
    previous: Option<String>,
    busy: bool,
    error: Option<String>,
}

pub(crate) fn brighthire_endpoint(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value.trim()).ok()?;
    let host = url.host_str()?;
    (url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && ["brighthire.com", "brighthire.ai"]
            .iter()
            .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
        && url.path().split('/').any(|segment| segment == "mcp"))
    .then_some(url)
}

pub struct McpView {
    #[cfg(target_os = "macos")]
    looker: LookerSettings,
    focus_handle: FocusHandle,
    workspace: WeakEntity<Workspace>,
    connectors: Vec<Connector>,
    /// Whether a My Man agent credential is saved; the actions connector
    /// shows a paste field until one is.
    myman_token_saved: bool,
    myman_token_editor: Option<Entity<editor::Editor>>,
    brighthire_editor: Option<Entity<editor::Editor>>,
    /// The open brain's note backup, read on refresh.
    backup: Option<(PathBuf, crate::backup::BrainBackup)>,
    notion_token_saved: bool,
    notion_token_editor: Option<Entity<editor::Editor>>,
    _backup_watch: Option<Task<()>>,
    sign_in: BTreeMap<(String, McpClient), SignIn>,
    setup: Option<&'static str>,
    copied: Option<String>,
    loading: bool,
    error: Option<String>,
    _load: Option<Task<()>>,
    _health_subscription: Option<Subscription>,
}

type Client = McpClient;

impl McpView {
    fn backup_running(&self) -> bool {
        self.backup
            .as_ref()
            .is_some_and(|(root, _)| crate::backup::is_running(root))
    }

    /// A backup started by a sync runs on its own; follow it until it ends.
    fn watch_backup(&mut self, cx: &mut Context<Self>) {
        self._backup_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok(running) = this.read_with(cx, |this, _| this.backup_running()) else {
                    return;
                };
                if !running {
                    break;
                }
            }
            this.update(cx, |this, cx| {
                this._backup_watch = None;
                this.refresh(cx);
            })
            .ok();
        }));
    }

    fn backup_now(&mut self, cx: &mut Context<Self>) {
        let Some((root, _)) = self.backup.clone() else {
            return;
        };
        self._backup_watch = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { crate::backup::run(&root) })
                .await;
            this.update(cx, |this, cx| {
                this._backup_watch = None;
                // The run records its own failure on the card; this catches
                // the ones that stop it before it starts.
                if let Err(error) = result {
                    log::warn!("brainz backup: {error:#}");
                }
                this.refresh(cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn set_backup_target(
        &mut self,
        target: crate::backup::Target,
        vault: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some((root, _)) = self.backup.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn({
                    let root = root.clone();
                    async move { crate::backup::set_target(&root, target, vault) }
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.error = None;
                    this.backup = Some((root.clone(), crate::backup::settings(&root)));
                    let ready = match target {
                        crate::backup::Target::Off => false,
                        crate::backup::Target::Obsidian => true,
                        crate::backup::Target::Notion => this.notion_token_saved,
                    };
                    if ready {
                        this.backup_now(cx);
                    }
                    cx.notify();
                }
                Err(error) => {
                    this.error = Some(format!("Couldn't change the backup: {error:#}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn choose_vault(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Back up notes here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(folder) = paths.into_iter().next()
            {
                this.update(cx, |this, cx| {
                    this.set_backup_target(crate::backup::Target::Obsidian, Some(folder), cx)
                })
                .ok();
            }
        })
        .detach();
    }

    fn save_notion_token(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.notion_token_editor.clone() else {
            return;
        };
        let token = editor.read(cx).text(cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { crate::backup::save_notion_token(&token) })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.error = None;
                    this.notion_token_saved = true;
                    this.notion_token_editor = None;
                    this.backup_now(cx);
                }
                Err(error) => {
                    this.error = Some(format!("Couldn't save the Notion token: {error:#}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn forget_notion_token(&mut self, cx: &mut Context<Self>) {
        match crate::backup::forget_notion_token() {
            Ok(()) => self.notion_token_saved = false,
            Err(error) => self.error = Some(format!("Couldn't remove the Notion token: {error:#}")),
        }
        cx.notify();
    }

    fn render_backup_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        use crate::backup::Target;
        let (root, backup) = self.backup.clone()?;
        let busy = self._backup_watch.is_some() || self.backup_running();
        let border = cx.theme().colors().border;
        let editor_background = cx.theme().colors().editor_background;
        let choice =
            |id: &'static str, label: &'static str, target: Target, cx: &mut Context<Self>| {
                Button::new(id, label)
                    .style(if backup.target == target {
                        ButtonStyle::Filled
                    } else {
                        ButtonStyle::Subtle
                    })
                    .toggle_state(backup.target == target)
                    .label_size(LabelSize::Small)
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.set_backup_target(target, None, cx)),
                    )
            };
        let mut card = v_flex()
            .w_full()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(border)
            .bg(cx.theme().colors().surface_background)
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div()
                            .size_10()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(cx.theme().colors().element_background)
                            .child(Icon::new(IconName::Archive)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new("Back up notes").weight(gpui::FontWeight::SEMIBOLD))
                            .child(
                                Label::new("Keep a second copy after every sync.")
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .rounded_md()
                            .p_1()
                            .bg(cx.theme().colors().element_background)
                            .child(choice("brainz-backup-off", "Off", Target::Off, cx))
                            .child(choice(
                                "brainz-backup-obsidian",
                                "Obsidian",
                                Target::Obsidian,
                                cx,
                            ))
                            .child(choice("brainz-backup-notion", "Notion", Target::Notion, cx)),
                    ),
            );
        match backup.target {
            Target::Off => return Some(card.into_any_element()),
            Target::Obsidian => {
                let vault = backup.vault(&root);
                let shown = vault
                    .strip_prefix(paths::home_dir())
                    .map(|rest| format!("~/{}", rest.display()))
                    .unwrap_or_else(|_| vault.display().to_string());
                card = card
                    .child(Label::new(format!("Copies go to {shown}")).size(LabelSize::Small))
                    .child(
                        Label::new("To read them in Obsidian, choose Open folder as vault and pick this folder.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("brainz-backup-vault", "Change folder")
                                    .label_size(LabelSize::Small)
                                    .on_click(cx.listener(|this, _, _, cx| this.choose_vault(cx))),
                            )
                            .child(
                                Button::new("brainz-backup-reveal", "Show in Finder")
                                    .label_size(LabelSize::Small)
                                    .disabled(!vault.is_dir())
                                    .on_click(move |_, _, cx| crate::reveal_in_finder(&vault, cx)),
                            ),
                    );
            }
            Target::Notion if !self.notion_token_saved => {
                let editor = self
                    .notion_token_editor
                    .get_or_insert_with(|| {
                        cx.new(|cx| {
                            let mut editor = editor::Editor::single_line(window, cx);
                            editor.set_placeholder_text("Paste the Notion token", window, cx);
                            editor
                        })
                    })
                    .clone();
                card = card
                    .child(
                        Label::new("Make a personal access token with the Notion API capability, then paste it here. Notes go to a private page only you can see.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("brainz-backup-notion-get", "Get a token")
                                    .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall))
                                    .label_size(LabelSize::Small)
                                    .on_click(|_, _, cx| cx.open_url(crate::backup::NOTION_TOKEN_URL)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(border)
                                    .bg(editor_background)
                                    .child(editor),
                            )
                            .child(
                                Button::new("brainz-backup-notion-save", "Save")
                                    .style(ButtonStyle::Filled)
                                    .label_size(LabelSize::Small)
                                    .on_click(cx.listener(|this, _, _, cx| this.save_notion_token(cx))),
                            ),
                    );
                return Some(card.into_any_element());
            }
            Target::Notion => {
                card = card
                    .child(
                        Label::new("Notes go to a private “Brainz backup” page in your Notion, one page per note.")
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .when_some(backup.notion_url.clone(), |row, url| {
                                row.child(
                                    Button::new("brainz-backup-notion-open", "Open in Notion")
                                        .end_icon(Icon::new(IconName::ArrowUpRight).size(IconSize::XSmall))
                                        .label_size(LabelSize::Small)
                                        .on_click(move |_, _, cx| cx.open_url(&url)),
                                )
                            })
                            .child(
                                Button::new("brainz-backup-notion-forget", "Remove token")
                                    .label_size(LabelSize::Small)
                                    .on_click(cx.listener(|this, _, _, cx| this.forget_notion_token(cx))),
                            ),
                    );
            }
        }
        let status = if busy {
            "Backing up…".to_owned()
        } else if let Some(last_run) = backup.last_run {
            format!(
                "Last backup {} · {} {}",
                last_run
                    .with_timezone(&chrono::Local)
                    .format("%b %-d, %-I:%M %p"),
                backup.last_count,
                if backup.last_count == 1 {
                    "note"
                } else {
                    "notes"
                }
            )
        } else {
            "Not backed up yet".to_owned()
        };
        card = card.child(
            h_flex()
                .w_full()
                .gap_2()
                .justify_between()
                .child(
                    Label::new(status)
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                )
                .child(
                    Button::new("brainz-backup-now", "Back up now")
                        .label_size(LabelSize::Small)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.backup_now(cx))),
                ),
        );
        if let Some(error) = backup.last_error.filter(|_| !busy) {
            card = card.child(Label::new(error).size(LabelSize::Small).color(Color::Error));
        }
        Some(card.into_any_element())
    }

    pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        telemetry::event!("Brainz View Opened", view = "connectors");
        let existing = workspace.items_of_type::<McpView>(cx).next();
        if let Some(existing) = existing {
            workspace.activate_item(&existing, true, true, window, cx);
            existing.update(cx, |view, cx| view.refresh(cx));
        } else {
            let weak = cx.entity().downgrade();
            let view = cx.new(|cx| McpView::new(weak, cx));
            workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
        }
    }

    fn new(workspace: WeakEntity<Workspace>, cx: &mut Context<Self>) -> Self {
        let health_subscription =
            health(cx).map(|health| cx.observe(&health, |_, _, cx| cx.notify()));
        let mut this = Self {
            focus_handle: cx.focus_handle(),
            workspace,
            connectors: Vec::new(),
            #[cfg(target_os = "macos")]
            looker: LookerSettings::default(),
            myman_token_saved: false,
            myman_token_editor: None,
            brighthire_editor: None,
            backup: None,
            notion_token_saved: false,
            notion_token_editor: None,
            _backup_watch: None,
            sign_in: BTreeMap::new(),
            setup: None,
            copied: None,
            loading: true,
            error: None,
            _load: None,
            _health_subscription: health_subscription,
        };
        this.refresh(cx);
        this
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        cx.notify();
        let workspace = self.workspace.clone();
        self._load = Some(cx.spawn(async move |this, cx| {
            // Opening or reactivating this tab holds the workspace's mutable
            // lease, so read its root only after that action has returned.
            let root = workspace
                .read_with(cx, |workspace, cx| {
                    workspace.root_paths(cx).first().cloned()
                })
                .ok()
                .flatten();
            let (connectors, token_saved, backup, notion_token_saved) = cx
                .background_spawn(async move {
                    let connectors = load_connectors();
                    let token_saved = connectors
                        .iter()
                        .any(|item| Connector::key(&item.name) == crate::myman::ACTIONS_CONNECTOR)
                        && crate::myman::saved_token().is_some();
                    let backup = root.map(|root| {
                        let settings = crate::backup::settings(&root);
                        (root.to_path_buf(), settings)
                    });
                    (
                        connectors,
                        token_saved,
                        backup,
                        crate::backup::saved_notion_token().is_some(),
                    )
                })
                .await;
            let codex = connectors
                .iter()
                .filter(|item| {
                    item.codex.is_some() && (item.hosted_login() || item.name == "brighthire")
                })
                .map(|item| item.name.clone())
                .collect::<Vec<_>>();
            let checks = connectors
                .iter()
                .filter(|item| item.claude.is_some() && item.hosted_login())
                .map(|item| item.name.clone())
                .collect::<Vec<_>>();
            this.update(cx, |this, cx| {
                this.sign_in.retain(|(name, _), state| {
                    *state == SignIn::Waiting || connectors.iter().any(|item| item.name == *name)
                });
                for key in checks
                    .iter()
                    .cloned()
                    .map(|name| (name, McpClient::Claude))
                    .chain(codex.iter().cloned().map(|name| (name, McpClient::Codex)))
                {
                    if this.sign_in.get(&key) != Some(&SignIn::Waiting) {
                        this.sign_in.insert(key, SignIn::Checking);
                    }
                }
                this.connectors = connectors;
                this.myman_token_saved = token_saved;
                this.backup = backup;
                this.notion_token_saved = notion_token_saved;
                this.loading = false;
                if this.backup_running() && this._backup_watch.is_none() {
                    this.watch_backup(cx);
                }
                cx.notify();
            })
            .ok();
            let statuses = (!codex.is_empty()).then(|| cx.background_spawn(check_codex()));
            use futures::StreamExt as _;
            let mut pending = futures::stream::iter(checks)
                .map(|name| async move {
                    let status = check_claude(&name).await;
                    (name, status)
                })
                .buffer_unordered(3);
            while let Some((name, status)) = pending.next().await {
                if this
                    .update(cx, |this, cx| {
                        let key = (name, McpClient::Claude);
                        if this.sign_in.get(&key) == Some(&SignIn::Checking) {
                            this.sign_in.insert(key, status);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
            if let Some(statuses) = statuses {
                let statuses = statuses.await;
                this.update(cx, |this, cx| {
                    for name in codex {
                        let key = (name.clone(), McpClient::Codex);
                        if this.sign_in.get(&key) == Some(&SignIn::Checking) {
                            this.sign_in.insert(
                                key,
                                statuses.get(&name).copied().unwrap_or(SignIn::Unverified),
                            );
                        }
                    }
                    cx.notify();
                })
                .ok();
            }
        }));
    }

    /// Stores the credential pasted from My Man's Settings → Agents and
    /// rewrites the My Man connectors so the servers receive it.
    fn save_myman_token(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.myman_token_editor.clone() else {
            return;
        };
        let token = editor.read(cx).text(cx);
        let myman = self.myman(cx);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    crate::myman::save_token(&token)
                        .and_then(|()| HostedConnector::refresh_configured(myman.as_ref()))
                })
                .await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.error = None;
                    this.myman_token_editor = None;
                    this.refresh(cx);
                }
                Err(error) => {
                    this.error = Some(format!("Couldn't save the My Man credential: {error:#}"));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The My Man folder for the open brain (its `[myman] root`), or the
    /// default folder when no brain is open.
    fn myman(&self, cx: &App) -> Option<crate::myman::MyMan> {
        let root = self
            .workspace
            .upgrade()
            .and_then(|workspace| workspace.read(cx).root_paths(cx).first().cloned());
        crate::myman::MyMan::detect_for(root.as_deref())
    }

    /// The paste field under the My Man actions row while no credential is
    /// saved: My Man refuses app actions from unnamed agents.
    #[cfg(target_os = "macos")]
    fn update_looker(&mut self, cx: &mut Context<Self>) {
        if self.looker.busy {
            return;
        }
        let inputs = self
            .looker
            .editors
            .take()
            .map(|editors| editors.map(|editor| editor.read(cx).text(cx)));
        let previous = self.looker.previous.take();
        self.looker.busy = true;
        self.looker.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { crate::looker::change(previous, inputs) })
                .await;
            this.update(cx, |this, cx| {
                this.looker.busy = false;
                this.looker.error = result.err().map(|error| error.to_string());
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    fn product_connectors(&self, cx: &Context<Self>) -> impl IntoElement {
        use crate::codex_work::integrations::{DRIVE, SALESFORCE, executable};
        let mut cards = v_flex().gap_2();
        for (server, name, logo, description) in [
            (
                DRIVE,
                "Google Workspace",
                "icons/ai_google.svg",
                "Calendar, Drive, Gmail, Docs, Slides and Sheets",
            ),
            (
                SALESFORCE,
                "Salesforce",
                "icons/brainz/logos/salesforce.svg",
                "Accounts, contacts and opportunities",
            ),
        ] {
            let installed = executable(server).is_some();
            let open = self.setup == Some(server);
            let mut card = v_flex()
                .gap_2()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().colors().border)
                .bg(cx.theme().colors().surface_background)
                .child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_none()
                                .size_10()
                                .rounded_md()
                                .bg(gpui::white())
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    gpui::img(logo)
                                        .size_8()
                                        .object_fit(gpui::ObjectFit::Contain),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(Label::new(name).weight(gpui::FontWeight::SEMIBOLD))
                                .child(
                                    Label::new(description)
                                        .size(LabelSize::Small)
                                        .truncate()
                                        .color(Color::Muted),
                                ),
                        )
                        .child(
                            Label::new(if installed {
                                "CLI installed"
                            } else {
                                "Setup needed"
                            })
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                        )
                        .child(
                            Button::new(
                                server,
                                if open {
                                    "Done"
                                } else if installed {
                                    "Sign in"
                                } else {
                                    "Set up"
                                },
                            )
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.setup = (!open).then_some(server);
                                    this.copied = None;
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if open {
                let (guide, url, steps) = if server == SALESFORCE {
                    (
                        "Install Salesforce CLI",
                        "https://developer.salesforce.com/tools/salesforcecli",
                        vec![
                            (
                                "1. Install Salesforce CLI, then open Terminal.",
                                "Check CLI",
                                "sf --version",
                            ),
                            (
                                "2. Sign in to your work org in the browser.",
                                "Copy sign-in",
                                "sf org login web --alias brainz",
                            ),
                            (
                                "3. Check that brainz is listed as connected.",
                                "Copy check",
                                "sf org list",
                            ),
                        ],
                    )
                } else {
                    (
                        "Google Cloud CLI setup",
                        "https://cloud.google.com/sdk/docs/install",
                        vec![
                            (
                                "1. Install Node.js and Google Cloud CLI. Run gcloud init in Terminal.",
                                "Copy install",
                                r#"npm install --prefix "$HOME/.config/brainz/actions" --save-exact --no-audit --no-fund @googleworkspace/cli@0.22.5"#,
                            ),
                            (
                                "2. Set up a Google Cloud project and OAuth credentials.",
                                "Copy setup",
                                r#""$HOME/.config/brainz/actions/node_modules/.bin/gws" auth setup"#,
                            ),
                            (
                                "3. Sign in with your work account. Review the requested services.",
                                "Copy sign-in",
                                r#""$HOME/.config/brainz/actions/node_modules/.bin/gws" auth login --services calendar,gmail,drive,docs,slides,sheets"#,
                            ),
                            (
                                "3b. For the People directory, use this read-only sign-in instead. Enable the Meet and People APIs in Google Cloud first.",
                                "Copy directory sign-in",
                                r#""$HOME/.config/brainz/actions/node_modules/.bin/gws" auth login --scopes https://www.googleapis.com/auth/calendar.readonly,https://www.googleapis.com/auth/meetings.space.readonly,https://www.googleapis.com/auth/directory.readonly"#,
                            ),
                            (
                                "4. Confirm the signed-in account.",
                                "Copy check",
                                r#""$HOME/.config/brainz/actions/node_modules/.bin/gws" auth status"#,
                            ),
                        ],
                    )
                };
                card = card.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new(format!("guide-{server}"), guide)
                                .on_click(move |_, _, cx| cx.open_url(url)),
                        )
                        .child(
                            Label::new("Paste each command in Terminal.")
                                .size(LabelSize::Small)
                                .color(Color::Muted),
                        ),
                );
                if server == DRIVE
                    && let Some((brain, _)) = &self.backup
                {
                    use crate::codex_work::integrations::people;
                    let brain = brain.clone();
                    let enabled = people::enabled(&brain);
                    card=card.child(h_flex().gap_2()
                        .child(v_flex().flex_1().min_w_0()
                            .child(Label::new("Update PEOPLE.md during Google Meet calls"))
                            .child(Label::new("Adds verified people from your own email domain who join your Google Meet calls, using Slack for their role. Needs Calendar Auto-read. Only names, roles, Slack handles, IDs and dates are saved.").size(LabelSize::Small).color(Color::Muted)))
                        .child(Button::new("people-directory",if enabled {"Turn off"} else {"Turn on"}).style(ButtonStyle::Filled)
                            .on_click(cx.listener(move |this,_,_,cx|{
                                this.error=people::set_enabled(&brain,!enabled).err().map(|error|error.to_string());
                                cx.notify();
                            }))));
                }
                for (index, (step, button, command)) in steps.into_iter().enumerate() {
                    let command = if server == DRIVE
                        && installed
                        && !paths::home_dir()
                            .join(".config/brainz/actions/node_modules/.bin/gws")
                            .is_file()
                    {
                        command.replace(
                            r#""$HOME/.config/brainz/actions/node_modules/.bin/gws""#,
                            "gws",
                        )
                    } else {
                        command.to_owned()
                    };
                    card = card.child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .child(Label::new(step).size(LabelSize::Small)),
                            )
                            .child(
                                Button::new(
                                    (server, index),
                                    if self.copied.as_ref() == Some(&command) {
                                        "Copied"
                                    } else {
                                        button
                                    },
                                )
                                .tooltip(Tooltip::text(command.clone()))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            command.to_owned(),
                                        ));
                                        this.copied = Some(command.clone());
                                        cx.notify();
                                    },
                                )),
                            ),
                    );
                }
                card=card.child(Label::new("Refresh Connectors, then choose permissions in Crew settings → Connector access.").size(LabelSize::Small).color(Color::Muted));
            }
            cards = cards.child(card);
        }
        cards
    }

    #[cfg(target_os = "macos")]
    fn looker_card(&self, cx: &Context<Self>) -> impl IntoElement {
        let connection = crate::looker::revision();
        let connected = connection.is_some();
        let mut card = v_flex()
            .gap_2()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().colors().border);
        let mut header = h_flex()
            .gap_3()
            .child(
                div()
                    .size_10()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(gpui::white())
                    .child(
                        gpui::img("icons/brainz/logos/looker.png")
                            .size_8()
                            .object_fit(gpui::ObjectFit::Contain),
                    ),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(Label::new("Looker").weight(gpui::FontWeight::SEMIBOLD))
                    .child(
                        Label::new("Explore dashboards and run saved queries")
                            .color(Color::Muted)
                            .size(LabelSize::Small)
                            .truncate(),
                    ),
            );
        if self.looker.busy {
            header = header.child(Label::new("Updating…").color(Color::Muted));
        } else if self.looker.editors.is_none() {
            if connected {
                header = header
                    .child(
                        Label::new("Connected")
                            .color(Color::Success)
                            .size(LabelSize::Small),
                    )
                    .child(
                        Button::new("disconnect-looker", "Disconnect").on_click(cx.listener({
                            let connection = connection.clone();
                            move |this, _, _, cx| {
                                this.looker.previous = connection.clone();
                                this.update_looker(cx);
                            }
                        })),
                    );
            }
            header = header.child(
                Button::new(
                    "configure-looker",
                    if connected { "Replace" } else { "Connect" },
                )
                .style(ButtonStyle::Filled)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let editors = [
                        "Instance URL · https://company.looker.com",
                        "Client ID",
                        "Client secret",
                    ]
                    .map(|placeholder| {
                        cx.new(|cx| {
                            let mut input = editor::Editor::single_line(window, cx);
                            input.set_placeholder_text(placeholder, window, cx);
                            input.set_masked(placeholder == "Client secret", cx);
                            input
                        })
                    });
                    window.focus(&editors[0].focus_handle(cx), cx);
                    this.looker.previous = connection.clone();
                    this.looker.editors = Some(editors);
                    this.looker.error = None;
                    cx.notify();
                })),
            );
        }
        card = card.child(header).child(Label::new("Read saved reports in Research and Product discovery. Credentials stay in Mac Keychain.").size(LabelSize::Small).color(Color::Muted));
        if let Some(editors) = &self.looker.editors {
            for editor in editors {
                card = card.child(
                    div()
                        .rounded_md()
                        .px_2()
                        .py_1()
                        .border_1()
                        .border_color(cx.theme().colors().border)
                        .child(editor.clone()),
                );
            }
            card = card.child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("cancel-looker", "Cancel").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.looker = LookerSettings::default();
                            cx.notify();
                        },
                    )))
                    .child(
                        Button::new("save-looker", "Test & save")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, _, cx| this.update_looker(cx))),
                    ),
            );
        }
        if let Some(error) = &self.looker.error {
            card = card.child(
                Label::new(error.clone())
                    .size(LabelSize::Small)
                    .color(Color::Error),
            );
        }
        card
    }

    fn render_myman_token_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let editor = self
            .myman_token_editor
            .get_or_insert_with(|| {
                cx.new(|cx| {
                    let mut editor = editor::Editor::single_line(window, cx);
                    editor.set_placeholder_text("Paste the agent credential", window, cx);
                    editor
                })
            })
            .clone();
        v_flex()
            .w_full()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_lg()
            .border_1()
            .border_color(cx.theme().colors().text_accent.opacity(0.5))
            .child(
                Label::new(
                    "My Man only acts for a named agent. In My Man, open Settings → Agents, \
                     add an agent called Brainz with the actions you want to allow, and \
                     paste its credential here. Brainz keeps it in its own config folder.",
                )
                .size(LabelSize::Small)
                .color(Color::Muted),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(cx.theme().colors().border)
                            .bg(cx.theme().colors().editor_background)
                            .child(editor),
                    )
                    .child(
                        Button::new("brainz-mcp-myman-token-save", "Save")
                            .start_icon(Icon::new(IconName::Save))
                            .style(ButtonStyle::Filled)
                            .label_size(LabelSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.save_myman_token(cx))),
                    ),
            )
    }

    fn brighthire_setup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let field = self
            .brighthire_editor
            .get_or_insert_with(|| {
                cx.new(|cx| {
                    let mut editor = editor::Editor::single_line(window, cx);
                    editor.set_placeholder_text("BrightHire MCP URL from your admin", window, cx);
                    editor
                })
            })
            .clone();
        h_flex().w_full().gap_2().p_2()
            .child(Label::new("BrightHire"))
            .child(div().flex_1().min_w_0().px_2().py_1().rounded_md().border_1()
                .border_color(cx.theme().colors().border).child(field.clone()))
            .child(Button::new("connect-brighthire","Connect Codex").style(ButtonStyle::Filled)
                .disabled(self.sign_in.get(&("brighthire".into(),McpClient::Codex))==Some(&SignIn::Waiting))
                .on_click(cx.listener(move |this,_,window,cx|{
                    let Some(url)=brighthire_endpoint(&field.read(cx).text(cx)) else {
                        this.error=Some("Enter the HTTPS BrightHire MCP endpoint without credentials or query parameters.".into());
                        cx.notify();
                        return;
                    };
                    let mut config=toml::Table::new();
                    config.insert("url".into(),url.to_string().into());
                    match connect_codex("brighthire",toml::Value::Table(config)) {
                        Ok(())=>{this.error=None;this.reconnect(McpClient::Codex,"brighthire".into(),window,cx);}
                        Err(error)=>{this.error=Some(format!("Couldn’t connect BrightHire: {error:#}"));cx.notify();}
                    }
                })))
    }

    /// Adds a hosted connector and runs its sign-in.
    fn connect_hosted(
        &mut self,
        hosted: &'static HostedConnector,
        client: McpClient,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let myman = hosted.is_myman().then(|| self.myman(cx)).flatten();
        match hosted.add(client, myman.as_ref()) {
            Ok(()) if hosted.needs_login() => {
                self.error = None;
                self.reconnect(client, hosted.name.to_owned(), window, cx);
            }
            Ok(()) => {
                self.error = None;
                self.refresh(cx);
            }
            Err(error) => {
                log::error!("brainz mcp connect {}: {error:#}", hosted.name);
                self.error = Some(format!("Couldn't add {}: {error:#}", hosted.title()));
                cx.notify();
            }
        }
    }

    fn render_hosted(
        &self,
        ix: usize,
        hosted: &'static HostedConnector,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let logo: gpui::AnyElement = match hosted.logo() {
            Some(path) => gpui::img(path.to_owned())
                .size_8()
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None => Icon::new(IconName::BrainzMcp)
                .size(IconSize::Medium)
                .color(Color::Muted)
                .into_any_element(),
        };
        let connecting = self
            .sign_in
            .iter()
            .any(|((name, _), state)| name == hosted.name && *state == SignIn::Waiting);
        h_flex()
            .id(("brainz-mcp-hosted", ix))
            .w_full()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_dashed()
            .border_color(cx.theme().colors().border)
            .child(
                div()
                    .flex_none()
                    .size_10()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(cx.theme().colors().element_background)
                    .child(logo),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Label::new(hosted.title()).weight(gpui::FontWeight::SEMIBOLD))
                            .child(
                                Label::new(hosted.transport_label())
                                    .size(LabelSize::Small)
                                    .color(Color::Muted),
                            ),
                    )
                    .child(
                        Label::new(hosted.blurb)
                            .size(LabelSize::Small)
                            .color(Color::Muted)
                            .truncate(),
                    ),
            )
            .child(if connecting {
                h_flex()
                    .h(px(24.))
                    .px_2()
                    .items_center()
                    .child(Label::new("Finish sign-in in your browser…").size(LabelSize::Small))
                    .into_any_element()
            } else if matches!(
                hosted.name,
                "atlassian" | "mixpanel" | "mobbin" | "greenhouse"
            ) {
                h_flex()
                    .gap_2()
                    .children(
                        [McpClient::Claude, McpClient::Codex]
                            .into_iter()
                            .map(|client| {
                                Button::new(
                                    format!("brainz-add-{}-{}", hosted.name, client.name()),
                                    client.name(),
                                )
                                .style(ButtonStyle::Filled)
                                .label_size(LabelSize::Small)
                                .tooltip(Tooltip::text(format!(
                                    "Connect {} to {}",
                                    hosted.label,
                                    client.name()
                                )))
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        this.connect_hosted(hosted, client, window, cx);
                                    },
                                ))
                            })
                            .collect::<Vec<_>>(),
                    )
                    .into_any_element()
            } else {
                Button::new(("brainz-mcp-hosted-connect", ix), "Connect")
                    .style(ButtonStyle::Filled)
                    .label_size(LabelSize::Small)
                    .tooltip(Tooltip::text(if hosted.needs_login() {
                        format!(
                            "Add {} to Claude and sign in; a terminal opens with the link",
                            hosted.title()
                        )
                    } else {
                        format!("Add {} to Claude", hosted.title())
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.connect_hosted(hosted, McpClient::Claude, window, cx);
                    }))
                    .into_any_element()
            })
    }

    /// Adds the server to the other client's config, translated to its shape.
    fn connect(&mut self, ix: usize, client: Client, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connector) = self.connectors.get(ix).cloned() else {
            return;
        };
        let result = match client {
            Client::Claude => match (&connector.claude, &connector.codex) {
                (Some(_), _) => Ok(()),
                (None, Some(codex)) => connect_claude(&connector.name, codex_to_claude(codex)),
                (None, None) => Ok(()),
            },
            Client::Codex => match (&connector.codex, &connector.claude) {
                (Some(_), _) => Ok(()),
                (None, Some(claude)) => connect_codex(&connector.name, claude_to_codex(claude)),
                (None, None) => Ok(()),
            },
        };
        match result {
            Ok(()) => {
                self.error = None;
                if connector.hosted_login() {
                    self.reconnect(client, connector.name, window, cx);
                }
                self.refresh(cx);
            }
            Err(error) => {
                log::error!("brainz mcp connect: {error:#}");
                self.error = Some(format!("Couldn't update the config: {error:#}"));
                cx.notify();
            }
        }
    }

    fn render_client_badge(
        &self,
        ix: usize,
        client: Client,
        connector: &Connector,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let (icon, configured) = match client {
            Client::Claude => (IconName::BrainzClaude, connector.claude.is_some()),
            Client::Codex => (IconName::BrainzCodex, connector.codex.is_some()),
        };
        let server = connector.name.clone();
        let state = self.sign_in.get(&(server.clone(), client)).copied();
        let oauth =
            connector.hosted_login() || server == "brighthire" || needs_sign_in(client, &server);
        let label = match state {
            Some(SignIn::Waiting) => "In browser…",
            _ if !configured => "Add",
            Some(SignIn::Connected) if client == Client::Codex => "Signed in",
            Some(SignIn::Connected) => "Connected",
            Some(SignIn::Checking) => "Checking…",
            Some(SignIn::Required) => "Sign in",
            Some(SignIn::Failed) => "Retry",
            Some(SignIn::Unverified) => "Verify",
            None if oauth => "Sign in",
            None => "Configured",
        };
        let busy = matches!(state, Some(SignIn::Waiting | SignIn::Checking));
        let hint = if busy {
            "Checking sign-in. Complete any browser prompt."
        } else if !configured {
            "Add this connector"
        } else if state == Some(SignIn::Connected) {
            "Sign-in confirmed. Click to reconnect."
        } else if state == Some(SignIn::Unverified) {
            "Couldn’t verify sign-in. Click to reconnect."
        } else if oauth {
            "Configuration alone does not verify access. Click to sign in."
        } else {
            "Configured in this client"
        };
        Button::new(
            (
                "brainz-mcp-client",
                ix * 2 + usize::from(client == Client::Codex),
            ),
            format!("{} · {label}", client.name()),
        )
        .label_size(LabelSize::Small)
        .start_icon(Icon::new(icon).size(IconSize::Small))
        .style(ButtonStyle::Filled)
        .color(match state {
            Some(SignIn::Connected) => Color::Success,
            Some(SignIn::Failed | SignIn::Required) => Color::Accent,
            _ => Color::Default,
        })
        .tooltip(Tooltip::text(hint))
        .disabled(busy)
        .on_click(cx.listener(move |this, _, window, cx| {
            if !configured {
                this.connect(ix, client, window, cx)
            } else if oauth {
                this.reconnect(client, server.clone(), window, cx)
            } else {
                this.refresh(cx)
            }
        }))
    }

    fn reconnect(
        &mut self,
        client: McpClient,
        server: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = (server.clone(), client);
        if self.sign_in.get(&key) == Some(&SignIn::Waiting) {
            return;
        }
        self.error = None;
        self.sign_in.insert(key.clone(), SignIn::Waiting);
        cx.notify();
        let task = spawn_mcp_login(self.workspace.clone(), client, server, window, cx);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.sign_in.insert(
                    key,
                    if result.is_ok() {
                        SignIn::Connected
                    } else {
                        SignIn::Failed
                    },
                );
                if let Err(error) = result {
                    this.error = Some(format!("{error:#}"));
                }
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    fn jira_settings(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let helper = std::env::current_exe()?.with_file_name("brainz-capture");
                    smol::process::Command::new(helper)
                        .arg("jira-settings")
                        .status()
                        .await
                })
                .await;
            if !matches!(result, Ok(status) if status.success()) {
                if let Err(error) = this.update(cx, |view, cx| {
                    view.error = Some(
                        "Couldn’t open screenshot settings. Check your Brainz installation.".into(),
                    );
                    cx.notify();
                }) {
                    log::error!("Jira settings unavailable: {error:#}");
                }
            }
        })
        .detach();
    }

    fn render_connector_menu(
        &self,
        ix: usize,
        connector: &Connector,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = cx.weak_entity();
        let name = connector.name.clone();
        let has_claude = connector.claude.is_some();
        let has_codex = connector.codex.is_some();
        PopoverMenu::new(("brainz-mcp-menu", ix))
            .trigger(
                IconButton::new(("brainz-mcp-more", ix), IconName::Ellipsis)
                    .icon_size(IconSize::Small)
                    .icon_color(Color::Muted)
                    .tooltip(Tooltip::text("Connector settings")),
            )
            .anchor(gpui::Anchor::TopRight)
            .menu(move |window, cx| {
                let view = view.clone();
                let name = name.clone();
                Some(ContextMenu::build(window, cx, move |mut menu, _, _| {
                    #[cfg(target_os = "macos")]
                    if HostedConnector::is_jira(&name) {
                        let settings_view = view.clone();
                        menu = menu.entry("Screenshot attachments…", None, move |_, cx| {
                            if let Err(error) = settings_view.update(cx, |view, cx| {
                                view.jira_settings(cx);
                            }) {
                                log::error!("Jira settings unavailable: {error:#}");
                            }
                        });
                    }
                    menu = menu.header("Sign in again");
                    for (client, present) in [
                        (McpClient::Claude, has_claude),
                        (McpClient::Codex, has_codex),
                    ] {
                        if !present {
                            continue;
                        }
                        let view = view.clone();
                        let name = name.clone();
                        menu = menu.entry(
                            format!("Reconnect in {}", client.name()),
                            None,
                            move |window, cx| {
                                view.update(cx, |view, cx| {
                                    view.reconnect(client, name.clone(), window, cx)
                                })
                                .ok();
                            },
                        );
                    }
                    menu
                }))
            })
    }

    fn render_connector(
        &self,
        ix: usize,
        connector: &Connector,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let logo: gpui::AnyElement = match connector.logo {
            Some(path) => gpui::img(path.to_owned())
                .size_8()
                .object_fit(gpui::ObjectFit::Contain)
                .into_any_element(),
            None => Icon::new(IconName::BrainzMcp)
                .size(IconSize::Medium)
                .color(Color::Muted)
                .into_any_element(),
        };
        let status =
            health(cx).and_then(|health| health.read(cx).status_of(&connector.name).cloned());
        let canvas = connector.canvas();
        let claude = self
            .sign_in
            .get(&(connector.name.clone(), McpClient::Claude));
        let sign_in_needed = claude == Some(&SignIn::Required)
            || (claude.is_none()
                && connector.claude.is_some()
                && needs_sign_in(McpClient::Claude, &connector.name));
        let (dot_color, status_text): (gpui::Hsla, SharedString) = match &status {
            Some(Some(reason)) => (cx.theme().status().error, format!("Down: {reason}").into()),
            _ if sign_in_needed => (
                cx.theme().colors().text_accent,
                format!("Claude needs to sign in to {} again", connector.name).into(),
            ),
            Some(None) => (
                cx.theme().colors().icon_muted,
                "Reachable · check each client for sign-in".into(),
            ),
            None => (cx.theme().colors().icon_muted, "Checking…".into()),
        };
        h_flex()
            .id(("brainz-mcp-connector", ix))
            .w_full()
            .gap_3()
            .p_3()
            .rounded_lg()
            .border_1()
            .border_color(if matches!(status, Some(Some(_))) {
                cx.theme().status().error.opacity(0.6)
            } else {
                cx.theme().colors().border
            })
            .bg(cx.theme().colors().surface_background)
            .child(
                div()
                    .flex_none()
                    .relative()
                    .size_10()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(cx.theme().colors().element_background)
                    .child(logo)
                    .child(
                        div()
                            .id(("brainz-mcp-status", ix))
                            .absolute()
                            .bottom_neg_0p5()
                            .right_neg_0p5()
                            .size_3()
                            .rounded_full()
                            .border_2()
                            .border_color(cx.theme().colors().surface_background)
                            .bg(dot_color)
                            .tooltip(Tooltip::text(status_text)),
                    ),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Label::new(if canvas.is_some() {
                                    "Brainz Canvas".to_owned()
                                } else if connector.name == "atlassian" {
                                    "Jira · Atlassian".to_owned()
                                } else {
                                    connector.name.clone()
                                })
                                .weight(gpui::FontWeight::SEMIBOLD),
                            )
                            .when(!connector.transport.is_empty(), |this| {
                                this.child(
                                    Label::new(connector.transport.clone())
                                        .size(LabelSize::Small)
                                        .color(Color::Muted),
                                )
                            }),
                    )
                    .when(!connector.detail.is_empty(), |this| {
                        this.child(
                            Label::new(canvas.unwrap_or_else(|| connector.detail.clone()))
                                .size(LabelSize::Small)
                                .color(Color::Muted)
                                .truncate(),
                        )
                    }),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_1p5()
                    .child(self.render_client_badge(ix, Client::Claude, connector, cx))
                    .child(self.render_client_badge(ix, Client::Codex, connector, cx))
                    .child(self.render_connector_menu(ix, connector, cx)),
            )
    }
}

impl EventEmitter<()> for McpView {}

impl Focusable for McpView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for McpView {
    type Event = ();

    fn to_item_events(_: &Self::Event, _: &mut dyn FnMut(workspace::item::ItemEvent)) {}

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "Connectors".into()
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::BrainzMcp))
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        None
    }
}

impl Render for McpView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let header = h_flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .child(Icon::new(IconName::BrainzMcp).color(Color::Muted))
                    .child(Label::new("Connectors").size(LabelSize::Large)),
            )
            .child(
                IconButton::new("brainz-mcp-refresh", IconName::ArrowCircle)
                    .icon_size(IconSize::Small)
                    .tooltip(Tooltip::text("Refresh"))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            );

        let body: Vec<gpui::AnyElement> = if self.loading && self.connectors.is_empty() {
            vec![
                Label::new("Reading connector configs…")
                    .color(Color::Muted)
                    .into_any_element(),
            ]
        } else {
            let mut rows: Vec<gpui::AnyElement> = Vec::new();
            if let Some(error) = &self.error {
                rows.push(
                    Label::new(error.clone())
                        .color(Color::Error)
                        .into_any_element(),
                );
            }
            #[cfg(target_os = "macos")]
            {
                rows.push(self.looker_card(cx).into_any_element());
                rows.push(self.product_connectors(cx).into_any_element());
            }
            if let Some(card) = self.render_backup_card(window, cx) {
                rows.push(card);
            }
            rows.push(
                Label::new("Each client signs in separately. Tasks use Codex connectors even with a Claude lead. Refresh to check sign-in. Choose task permissions in Crew settings.")
                    .size(LabelSize::Small)
                    .color(Color::Muted)
                    .into_any_element(),
            );
            let connectors = self.connectors.clone();
            let token_saved = self.myman_token_saved;
            for (ix, connector) in connectors.iter().enumerate() {
                rows.push(
                    ui::reveal(
                        ("brainz-mcp-connector-reveal", ix),
                        ix,
                        self.render_connector(ix, connector, cx),
                    )
                    .into_any_element(),
                );
                if !token_saved
                    && Connector::key(&connector.name) == crate::myman::ACTIONS_CONNECTOR
                {
                    rows.push(self.render_myman_token_card(window, cx).into_any_element());
                }
            }
            let configured: Vec<String> = connectors.iter().map(|c| c.name.clone()).collect();
            if !configured
                .iter()
                .any(|name| connector_key(name) == "brighthire")
            {
                rows.push(self.brighthire_setup(window, cx).into_any_element());
            }
            let available: Vec<&'static HostedConnector> = HOSTED_CONNECTORS
                .iter()
                .filter(|hosted| !hosted.is_configured(&configured))
                .collect();
            if !available.is_empty() {
                rows.push(
                    Label::new("Available")
                        .size(LabelSize::Small)
                        .color(Color::Muted)
                        .into_any_element(),
                );
                for (ix, hosted) in available.into_iter().enumerate() {
                    rows.push(self.render_hosted(ix, hosted, cx).into_any_element());
                }
            }
            rows
        };

        v_flex()
            .id("brainz-mcp")
            .key_context("BrainzMcp")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .bg(cx.theme().colors().editor_background)
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(760.))
                    .mx_auto()
                    .pt_6()
                    .pb_10()
                    .px_4()
                    .gap_3()
                    .child(header)
                    .children(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every catalog connector's logo must be a real file under assets/, or
    /// its tile silently falls back to the generic MCP glyph.
    #[test]
    fn hosted_connector_logos_exist() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        for hosted in HOSTED_CONNECTORS {
            let logo = hosted
                .logo()
                .unwrap_or_else(|| panic!("{} has no logo", hosted.name));
            assert!(
                assets.join(logo).is_file(),
                "{} logo missing at assets/{logo}",
                hosted.name
            );
        }
    }

    #[test]
    fn connector_install_preserves_other_settings_and_refuses_invalid_config_files() {
        let directory = tempfile::tempdir().expect("config directory");
        let claude = directory.path().join("claude.json");
        std::fs::write(
            &claude,
            r#"{"theme":"dark","mcpServers":{"existing":{"command":"safe"}}}"#,
        )
        .expect("fixture");
        connect_claude_at(
            &claude,
            "canvas",
            serde_json::json!({"type":"stdio","command":"brainz"}),
        )
        .expect("install");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&claude).expect("read")).expect("parse");
        assert_eq!(saved["theme"], "dark");
        assert_eq!(saved["mcpServers"]["existing"]["command"], "safe");
        std::fs::write(&claude, b"{interrupted").expect("invalid JSON");
        assert!(connect_claude_at(&claude, "canvas", serde_json::json!({})).is_err());
        assert_eq!(std::fs::read(&claude).expect("preserved"), b"{interrupted");
        let codex = directory.path().join("config.toml");
        std::fs::write(&codex, b"model = [invalid").expect("invalid TOML");
        assert!(
            connect_codex_at(&codex, "canvas", toml::Value::Table(Default::default())).is_err()
        );
        assert_eq!(
            std::fs::read(&codex).expect("preserved"),
            b"model = [invalid"
        );
    }

    #[test]
    fn offers_granola_from_install_and_connection_replies() {
        for text in [
            "You'll need to click Install for Granola and authorize your account to finish setup. It isn't connected yet.",
            "Please install Granola",
            "The Granola plugin is not installed",
            "Can we connect Granola?",
        ] {
            let hosted = HostedConnector::mentioned_missing(text, &[])
                .expect("Granola setup should offer an action");
            assert_eq!(hosted.name, "granola");
            assert_eq!(
                hosted.transport,
                HostedTransport::Http {
                    url: "https://mcp.granola.ai/mcp"
                }
            );
        }
        assert!(HostedConnector::mentioned_missing("My Granola meeting notes", &[]).is_none());
        assert!(
            HostedConnector::mentioned_missing(
                "Click Install for Granola. It isn't connected yet.",
                &["granola".into()]
            )
            .is_some()
        );
        assert!(
            HostedConnector::mentioned_missing("Granola is connected", &["granola".into()])
                .is_none()
        );
        assert!(
            HostedConnector::mentioned_missing("Install Granola", &["Granola".into()]).is_none()
        );
        assert!(
            HostedConnector::mentioned_missing("Install Granola", &["notion".into()]).is_some()
        );
    }

    #[test]
    fn jira_setup_recognizes_atlassian_without_duplicating_existing_connections() -> Result<()> {
        for text in ["Connect Jira", "Install Atlassian MCP"] {
            let jira =
                HostedConnector::mentioned_missing(text, &[]).context("Missing Jira connector")?;
            assert_eq!(jira.label, "Jira");
            assert_eq!(jira.logo(), Some("icons/brainz/logos/atlassian.png"));
            assert_eq!(
                jira.transport,
                HostedTransport::Http {
                    url: "https://mcp.atlassian.com/v2/mcp"
                }
            );
            for existing in ["Jira", "atlassian-mcp", "jira_mcp"] {
                assert!(HostedConnector::mentioned_missing(text, &[existing.into()]).is_none());
            }
        }
        assert!(HostedConnector::mentioned_missing("Show Jira issues", &[]).is_none());
        Ok(())
    }

    #[test]
    fn miro_uses_its_official_oauth_mcp_endpoint() {
        let miro = HOSTED_CONNECTORS
            .iter()
            .find(|connector| connector.name == "miro")
            .expect("Miro is available in Connectors");
        assert_eq!(miro.label, "Miro");
        assert_eq!(
            miro.transport,
            HostedTransport::Http {
                url: "https://mcp.miro.com/"
            }
        );
        assert_eq!(miro.logo(), Some("icons/brainz/logos/miro.png"));
        assert_eq!(
            HostedConnector::mentioned_missing("Can you connect Miro MCP?", &[])
                .map(|connector| connector.name),
            Some("miro")
        );
    }

    #[gpui::test]
    async fn opening_and_reopening_connectors_does_not_read_a_leased_workspace(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| {
            let settings = settings::SettingsStore::test(cx);
            cx.set_global(settings);
            cx.set_global(db::AppDatabase::test_new());
            theme_settings::init(theme::LoadThemes::JustBase, cx);
        });
        let fs = project::FakeFs::new(cx.executor());
        let project = project::Project::test(fs, [], cx).await;
        let (workspace, cx) =
            cx.add_window_view(|window, cx| Workspace::test_new(project, window, cx));

        workspace.update_in(cx, |workspace, window, cx| {
            McpView::open(workspace, window, cx);
            let first = workspace
                .items_of_type::<McpView>(cx)
                .next()
                .expect("Connectors should open");
            McpView::open(workspace, window, cx);
            assert_eq!(workspace.items_of_type::<McpView>(cx).count(), 1);
            assert_eq!(
                workspace.active_item(cx).expect("active tab").item_id(),
                first.entity_id()
            );
            first.update(cx, |view, _| {
                assert!(view.loading);
                // Keep the regression test independent of real connector
                // credentials and config migrations on the test machine.
                assert!(view._load.take().is_some());
            });
        });
    }
}
