//! Brainz: one place for everything Brainz and its agents may do.
//!
//! The Permissions tab shows macOS access, what agents may do without
//! asking, each connector, the Chrome companion and a log of agent actions
//! that reached outside the brain. The agent guard is a Claude Code
//! `PreToolUse` hook that runs before every tool call, so "ask before acting
//! outside the brain" holds for every connector and shell command at once,
//! including connectors the user allowed wholesale.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use gpui::{App, EventEmitter, FocusHandle, Focusable, Task, Window, actions};
use serde::{Deserialize, Serialize};
use ui::{Switch, ToggleState, prelude::*};
use util::ResultExt as _;
use workspace::{Item, Workspace};

actions!(
    brainz_access,
    [
        /// Opens the Permissions tab: macOS access, agent rules, connectors
        /// and recent agent actions in one place.
        OpenPermissions
    ]
);

const GUARD_NAME: &str = "brainz-guard.sh";
const ACTIVITY_NAME: &str = "agent-activity.jsonl";
const ACTIVITY_SHOWN: usize = 40;
const CHANGES_NAME: &str = "agent-changes.jsonl";
const CHANGES_SHOWN: usize = 30;

/// Tool-name words that mean an action leaves the brain: something is sent,
/// changed or removed somewhere else.
const OUTWARD_TOOL_WORDS: &str = "send|reply|forward|post|create|update|edit|delete|remove|trash|archive|cancel|respond|schedule|share|invite|publish|merge|deploy|call|pay|transfer|purchase|buy|write|upload|submit|approve|reject";

/// Shell commands that reach outside the brain or can't be undone.
const OUTWARD_SHELL: &str = r#"git[[:space:]]+push|gh[[:space:]]+(pr[[:space:]]+(merge|create|close|comment|review|edit)|issue[[:space:]]+(create|close|comment|edit)|release|repo[[:space:]]+(create|delete|edit)|api)|curl[^|;]*(-X[[:space:]]*(POST|PUT|PATCH|DELETE)|--data|[[:space:]]-d[[:space:]]|[[:space:]]-F[[:space:]])|osascript|vercel|railway|npm[[:space:]]+publish|(^|[;&|[:space:]"])rm[[:space:]]"#;

fn claude_dir() -> PathBuf {
    paths::config_dir().join("claude")
}

fn settings_path() -> PathBuf {
    claude_dir().join("settings.json")
}

fn guard_path() -> PathBuf {
    claude_dir().join("hooks").join(GUARD_NAME)
}

fn activity_path() -> PathBuf {
    paths::config_dir().join(ACTIVITY_NAME)
}

fn changes_path() -> PathBuf {
    paths::config_dir().join(CHANGES_NAME)
}

fn undo_dir() -> PathBuf {
    paths::config_dir().join("agent-undo")
}

fn policy_path() -> PathBuf {
    paths::config_dir().join("access.json")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
struct Policy {
    /// Ask before any agent action that reaches outside the brain.
    ask_before_outward: bool,
    /// Delete call audio after 30 days, keeping notes and transcripts.
    #[serde(default)]
    delete_call_audio: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            ask_before_outward: true,
            delete_call_audio: false,
        }
    }
}

const CALL_AUDIO_DAYS: i64 = 30;
const CLEANUP_EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 60 * 60);

impl Policy {
    fn load() -> Self {
        std::fs::read_to_string(policy_path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let path = policy_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&path, serde_json::to_string_pretty(self)?)
            .with_context(|| format!("writing {}", path.display()))
    }
}

/// Applies the saved policy at launch, so the guard is in place before any
/// agent runs, and stays current when Brainz updates the script.
pub fn init(cx: &mut App) {
    cx.background_spawn(async move {
        apply_guard(Policy::load().ask_before_outward).log_err();
    })
    .detach();
    cx.spawn(async move |cx| {
        loop {
            cx.background_spawn(async {
                if Policy::load().delete_call_audio {
                    crate::capture_menu::native_capture::delete_old_call_audio(
                        chrono::Duration::days(CALL_AUDIO_DAYS),
                    )
                    .log_err();
                }
            })
            .await;
            cx.background_executor().timer(CLEANUP_EVERY).await;
        }
    })
    .detach();
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &OpenPermissions, window, cx| {
            PermissionsView::open(workspace, window, cx);
        });
    })
    .detach();
}

fn guard_script() -> String {
    let activity = activity_path();
    format!(
        r#"#!/bin/sh
# Brainz agent guard, written by Brainz (Permissions tab). Runs before every
# agent tool call: file edits are backed up so they can be undone, and
# anything that reaches outside the brain asks first and is logged. Edits
# here are replaced when Brainz starts.
input=$(cat)
tool=$(printf '%s' "$input" | sed -n 's/.*"tool_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
detail=""
case "$tool" in
  Edit|Write|MultiEdit|NotebookEdit)
    file=$(printf '%s' "$input" | sed -nE 's/.*"(file_path|notebook_path)"[[:space:]]*:[[:space:]]*"([^"\\]*)".*/\2/p' | head -n 1)
    [ -n "$file" ] || exit 0
    undo='{undo}'
    mkdir -p "$undo" && chmod 700 "$undo"
    find "$undo" -type f -mtime +14 -delete 2>/dev/null
    id="$(date +%s)-$$"
    existed=false
    if [ -f "$file" ]; then
      [ "$(stat -f%z "$file" 2>/dev/null || echo 0)" -le 5242880 ] || exit 0
      cp -p "$file" "$undo/$id" || exit 0
      existed=true
    fi
    printf '{{"at":"%s","id":"%s","path":"%s","existed":%s}}\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$id" "$file" "$existed" >> '{changes}'
    exit 0
    ;;
  mcp__*)
    name=$(printf '%s' "$tool" | sed 's/^mcp__.*__//')
    printf '%s' "$name" | grep -Eiq '(^|[_.-])({words})' || exit 0
    detail="$name"
    ;;
  Bash)
    printf '%s' "$input" | grep -Eq '{shell}' || exit 0
    detail=$(printf '%s' "$input" | sed -n 's/.*"command"[[:space:]]*:[[:space:]]*"\(.\{{0,140\}}\).*/\1/p' | head -n 1)
    ;;
  *) exit 0 ;;
esac
clean=$(printf '%s' "$detail" | tr -d '"\\' | tr '\n\t' '  ')
printf '{{"at":"%s","tool":"%s","detail":"%s"}}\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$tool" "$clean" >> '{activity}'
printf '{{"hookSpecificOutput":{{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":"Brainz asks before agents act outside your brain"}}}}\n'
exit 0
"#,
        words = OUTWARD_TOOL_WORDS,
        shell = OUTWARD_SHELL.replace('\'', r"'\''"),
        activity = activity.display(),
        undo = undo_dir().display(),
        changes = changes_path().display(),
    )
}

/// Installs or removes the guard hook in Brainz's Claude settings, keeping
/// every other setting and hook. Blocking file I/O.
fn apply_guard(on: bool) -> Result<()> {
    let guard = guard_path();
    if on {
        if let Some(parent) = guard.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&guard, guard_script())
            .with_context(|| format!("writing {}", guard.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&guard, std::fs::Permissions::from_mode(0o755))?;
        }
    }
    update_settings(&settings_path(), |settings| {
        set_guard_hook(settings, &guard, on);
        Ok(())
    })
}

fn set_guard_hook(settings: &mut serde_json::Value, guard: &Path, on: bool) {
    let command = guard.to_string_lossy().into_owned();
    let Some(object) = settings.as_object_mut() else {
        return;
    };
    let hooks = object
        .entry("hooks")
        .or_insert_with(|| serde_json::json!({}));
    let Some(hooks) = hooks.as_object_mut() else {
        return;
    };
    let pre = hooks
        .entry("PreToolUse")
        .or_insert_with(|| serde_json::json!([]));
    let Some(entries) = pre.as_array_mut() else {
        return;
    };
    entries.retain(|entry| {
        !entry["hooks"]
            .as_array()
            .is_some_and(|list| list.iter().any(|hook| hook["command"] == command.as_str()))
    });
    if on {
        entries.push(serde_json::json!({
            "matcher": "Bash|mcp__.*|Edit|Write|MultiEdit|NotebookEdit",
            "hooks": [{ "type": "command", "command": command }],
        }));
    }
    if entries.is_empty() {
        hooks.remove("PreToolUse");
    }
    if hooks.is_empty() {
        object.remove("hooks");
    }
}

fn update_settings(
    path: &Path,
    change: impl FnOnce(&mut serde_json::Value) -> Result<()>,
) -> Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "{}".to_owned(),
        Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
    };
    let mut value: serde_json::Value =
        serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    anyhow::ensure!(value.is_object(), "{} is not an object", path.display());
    change(&mut value)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&value)?)
        .with_context(|| format!("writing {}", path.display()))
}

/// Something agents may do without asking, and the allow rules behind it.
#[derive(Clone, Debug, PartialEq)]
struct Grant {
    title: SharedString,
    detail: SharedString,
    rules: Vec<String>,
}

fn grants(brain: Option<&Path>, servers: &[String]) -> Vec<Grant> {
    let home = util::paths::home_dir().to_string_lossy().into_owned();
    let mut grants = vec![Grant {
        title: "Read files in your home folder".into(),
        detail: "Notes, documents and code, to answer questions".into(),
        rules: vec![format!("Read(//{}/**)", home.trim_start_matches('/'))],
    }];
    if let Some(brain) = brain {
        let brain = brain.to_string_lossy();
        let brain = brain.trim_start_matches('/');
        grants.push(Grant {
            title: "Edit your brain".into(),
            detail: "Write and change notes inside the brain folder".into(),
            rules: vec![
                format!("Edit(//{brain}/**)"),
                format!("Write(//{brain}/**)"),
            ],
        });
    }
    grants.extend([
        Grant {
            title: "Run everyday shell commands".into(),
            detail: "git, search, list, copy and move files".into(),
            rules: [
                "git", "gh pr", "gh issue", "ls", "cat", "head", "tail", "wc", "grep", "rg",
                "find", "sed -n", "awk", "sort", "uniq", "mkdir", "mv", "cp", "touch", "date",
                "echo", "jq",
            ]
            .iter()
            .map(|command| format!("Bash({command}:*)"))
            .collect(),
        },
        Grant {
            title: "Run Python scripts".into(),
            detail: "Python can do anything your account can; turn off to approve each run".into(),
            rules: vec!["Bash(python3:*)".into()],
        },
        Grant {
            title: "Open apps and links".into(),
            detail: "Uses the macOS open command".into(),
            rules: vec!["Bash(open:*)".into()],
        },
        Grant {
            title: "Search and read the web".into(),
            detail: "Web search and fetching pages".into(),
            rules: vec!["WebFetch".into(), "WebSearch".into()],
        },
    ]);
    for server in servers {
        grants.push(Grant {
            title: format!("Use {server}").into(),
            detail:
                "Reading is allowed; sending or changing things still asks while the guard is on"
                    .into(),
            rules: vec![format!("mcp__{server}")],
        });
    }
    grants
}

fn allowed_rules(settings: &serde_json::Value) -> Vec<String> {
    settings["permissions"]["allow"]
        .as_array()
        .map(|rules| {
            rules
                .iter()
                .filter_map(|rule| rule.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn set_grant(settings: &mut serde_json::Value, grant: &Grant, on: bool) -> Result<()> {
    let object = settings
        .as_object_mut()
        .context("settings.json is not an object")?;
    let permissions = object
        .entry("permissions")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .context("permissions is not an object")?;
    let allow = permissions
        .entry("allow")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .context("permissions.allow is not a list")?;
    allow.retain(|rule| {
        !rule
            .as_str()
            .is_some_and(|rule| grant.rules.iter().any(|ours| ours == rule))
    });
    if on {
        allow.extend(grant.rules.iter().cloned().map(serde_json::Value::from));
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Activity {
    at: String,
    tool: String,
    #[serde(default)]
    detail: String,
}

/// A file an agent was about to change, with a copy of what it held before.
#[derive(Clone, Debug, Deserialize, PartialEq)]
struct Change {
    at: String,
    id: String,
    path: PathBuf,
    existed: bool,
}

fn read_changes(log: &Path) -> Vec<Change> {
    let Ok(text) = std::fs::read_to_string(log) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Puts the file back the way it was before this change, which also takes
/// back any later agent changes to it, and drops those entries.
fn undo_change(log: &Path, backups: &Path, id: &str) -> Result<()> {
    anyhow::ensure!(
        !id.is_empty() && id.chars().all(|ch| ch.is_ascii_digit() || ch == '-'),
        "Unknown change"
    );
    let changes = read_changes(log);
    let position = changes
        .iter()
        .position(|change| change.id == id)
        .context("That change is no longer available to undo")?;
    let change = &changes[position];
    if change.existed {
        let backup = backups.join(&change.id);
        std::fs::copy(&backup, &change.path)
            .with_context(|| format!("Couldn't restore {}", change.path.display()))?;
    } else if change.path.exists() {
        std::fs::remove_file(&change.path)
            .with_context(|| format!("Couldn't remove {}", change.path.display()))?;
    }
    let target = change.path.clone();
    let mut kept = String::new();
    for (index, each) in changes.iter().enumerate() {
        if index >= position && each.path == target {
            let backup = backups.join(&each.id);
            if backup.exists() {
                std::fs::remove_file(&backup).log_err();
            }
            continue;
        }
        kept.push_str(&serde_json::to_string(&serde_json::json!({
            "at": each.at,
            "id": each.id,
            "path": each.path,
            "existed": each.existed,
        }))?);
        kept.push('\n');
    }
    std::fs::write(log, kept).with_context(|| format!("writing {}", log.display()))
}

fn read_activity() -> Vec<Activity> {
    let Ok(text) = std::fs::read_to_string(activity_path()) else {
        return Vec::new();
    };
    let mut items: Vec<Activity> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    items.reverse();
    items.truncate(ACTIVITY_SHOWN);
    items
}

/// Everything the page shows, read in one go off the main thread.
#[derive(Default)]
struct Snapshot {
    mac: Vec<crate::capture_menu::native_capture::MacAccess>,
    mac_error: Option<String>,
    calendar: Option<crate::LoadState>,
    policy: Policy,
    grants: Vec<(Grant, bool)>,
    rules_set_up: bool,
    chrome_connected: bool,
    activity: Vec<Activity>,
    changes: Vec<Change>,
}

fn read_snapshot(brain: Option<PathBuf>) -> Snapshot {
    let (mac, mac_error) = match crate::capture_menu::native_capture::mac_access() {
        Ok(mac) => (mac, None),
        Err(error) => (Vec::new(), Some(format!("{error:#}"))),
    };
    let calendar = crate::load_events().ok().map(|(state, _)| state);
    let settings: serde_json::Value = std::fs::read_to_string(settings_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let allowed = allowed_rules(&settings);
    let servers = crate::mcp::claude_server_names();
    let grants = grants(brain.as_deref(), &servers)
        .into_iter()
        .map(|grant| {
            let on = grant.rules.iter().all(|rule| allowed.contains(rule));
            (grant, on)
        })
        .collect();
    Snapshot {
        mac,
        mac_error,
        calendar,
        policy: Policy::load(),
        grants,
        rules_set_up: settings.get("permissions").is_some(),
        chrome_connected: crate::capture_menu::work_tabs::manifest().exists(),
        activity: read_activity(),
        changes: {
            let mut changes = read_changes(&changes_path());
            changes.reverse();
            changes.truncate(CHANGES_SHOWN);
            changes
        },
    }
}

pub struct PermissionsView {
    focus_handle: FocusHandle,
    snapshot: Option<Snapshot>,
    error: Option<SharedString>,
    _load: Option<Task<()>>,
}

impl PermissionsView {
    pub fn open(workspace: &mut Workspace, window: &mut Window, cx: &mut Context<Workspace>) {
        let existing = workspace.items_of_type::<PermissionsView>(cx).next();
        if let Some(existing) = existing {
            workspace.activate_item(&existing, true, true, window, cx);
            existing.update(cx, |view, cx| view.refresh(cx));
        } else {
            let view = cx.new(|cx| {
                let mut view = PermissionsView {
                    focus_handle: cx.focus_handle(),
                    snapshot: None,
                    error: None,
                    _load: None,
                };
                view.refresh(cx);
                view
            });
            workspace.add_item_to_active_pane(Box::new(view), None, true, window, cx);
        }
    }

    fn brain(cx: &App) -> Option<PathBuf> {
        crate::github_sync::state(cx).and_then(|state| state.read(cx).repo().cloned())
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let brain = Self::brain(cx);
        self._load = Some(cx.spawn(async move |this, cx| {
            let snapshot = cx
                .background_spawn(async move { read_snapshot(brain) })
                .await;
            this.update(cx, |this, cx| {
                this.snapshot = Some(snapshot);
                cx.notify();
            })
            .ok();
        }));
    }

    /// Runs a blocking change off the main thread, then reloads the page.
    fn change(
        &mut self,
        change: impl FnOnce() -> Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { change() }).await;
            this.update(cx, |this, cx| {
                this.error = result.err().map(|error| format!("{error:#}").into());
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    fn set_guard(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(
            move || {
                Policy {
                    ask_before_outward: on,
                    ..Policy::load()
                }
                .save()?;
                apply_guard(on)
            },
            cx,
        );
    }

    fn set_delete_call_audio(&mut self, on: bool, cx: &mut Context<Self>) {
        self.change(
            move || {
                Policy {
                    delete_call_audio: on,
                    ..Policy::load()
                }
                .save()?;
                if on {
                    crate::capture_menu::native_capture::delete_old_call_audio(
                        chrono::Duration::days(CALL_AUDIO_DAYS),
                    )?;
                }
                Ok(())
            },
            cx,
        );
    }

    fn set_grant(&mut self, grant: Grant, on: bool, cx: &mut Context<Self>) {
        self.change(
            move || update_settings(&settings_path(), |settings| set_grant(settings, &grant, on)),
            cx,
        );
    }

    fn set_up_rules(&mut self, cx: &mut Context<Self>) {
        let Some(brain) = Self::brain(cx) else {
            self.error = Some("Open a brain first.".into());
            cx.notify();
            return;
        };
        self.change(
            move || {
                crate::permissions::write_defaults(&brain, &crate::mcp::claude_server_names())
                    .map(|_| ())
            },
            cx,
        );
    }

    fn request_mac(&mut self, key: &'static str, cx: &mut Context<Self>) {
        self.change(
            move || crate::capture_menu::native_capture::request_mac_access(key),
            cx,
        );
    }

    fn undo(&mut self, id: String, cx: &mut Context<Self>) {
        self.change(move || undo_change(&changes_path(), &undo_dir(), &id), cx);
    }

    fn disconnect_chrome(&mut self, cx: &mut Context<Self>) {
        self.change(
            || {
                std::fs::remove_file(crate::capture_menu::work_tabs::manifest())
                    .context("Couldn't remove the Chrome companion link")
            },
            cx,
        );
    }

    fn section(title: &'static str, note: &'static str) -> Div {
        v_flex()
            .gap_1()
            .pt_4()
            .child(Label::new(title).size(LabelSize::Large))
            .child(Label::new(note).color(Color::Muted).size(LabelSize::Small))
    }

    fn row(
        title: impl Into<SharedString>,
        detail: impl Into<SharedString>,
        control: AnyElement,
    ) -> Div {
        h_flex()
            .w_full()
            .gap_3()
            .py_1p5()
            .justify_between()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(Label::new(title.into()))
                    .child(
                        Label::new(detail.into())
                            .color(Color::Muted)
                            .size(LabelSize::Small),
                    ),
            )
            .child(control)
    }

    fn status(on: bool, label_on: &'static str, label_off: &'static str) -> AnyElement {
        Label::new(if on { label_on } else { label_off })
            .color(if on { Color::Success } else { Color::Warning })
            .size(LabelSize::Small)
            .into_any_element()
    }
}

impl EventEmitter<()> for PermissionsView {}

impl Focusable for PermissionsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Item for PermissionsView {
    type Event = ();

    fn to_item_events(_: &Self::Event, _: &mut dyn FnMut(workspace::item::ItemEvent)) {}

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        "Permissions".into()
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Lock))
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        None
    }
}

impl Render for PermissionsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut page = v_flex()
            .id("brainz-permissions")
            .key_context("BrainzPermissions")
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .gap_1()
            .max_w(px(720.))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Icon::new(IconName::Lock).color(Color::Muted))
                            .child(Label::new("Permissions").size(LabelSize::Large)),
                    )
                    .child(
                        IconButton::new("brainz-permissions-refresh", IconName::ArrowCircle)
                            .icon_size(IconSize::Small)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    ),
            )
            .child(
                Label::new("Everything Brainz and its agents may do, in one place.")
                    .color(Color::Muted),
            );
        if let Some(error) = &self.error {
            page = page.child(Label::new(error.clone()).color(Color::Error));
        }
        let Some(snapshot) = &self.snapshot else {
            return page.child(Label::new("Checking…").color(Color::Muted));
        };

        // Agents first: it's the part that changes what happens without you.
        let guard_on = snapshot.policy.ask_before_outward;
        let mut agents = Self::section(
            "Agents",
            "Brainz's Claude agents. Codex follows its own approval settings.",
        )
        .child(Self::row(
            "Ask before acting outside your brain",
            "Sending, posting, deleting, scheduling, calls, payments, git push and merges always ask first, for every connector",
            Switch::new("brainz-guard", guard_on.into())
                .on_click(cx.listener(|this, state: &ToggleState, _, cx| {
                    this.set_guard(*state == ToggleState::Selected, cx)
                }))
                .into_any_element(),
        ));
        if !snapshot.rules_set_up {
            agents = agents.child(Self::row(
                "Agents ask before everything",
                "No standing rules yet. Set up the recommended ones to stop routine prompts.",
                Button::new("brainz-rules-setup", "Set up")
                    .on_click(cx.listener(|this, _, _, cx| this.set_up_rules(cx)))
                    .into_any_element(),
            ));
        }
        for (index, (grant, on)) in snapshot.grants.iter().enumerate() {
            let grant_for_click = grant.clone();
            agents = agents.child(Self::row(
                grant.title.clone(),
                grant.detail.clone(),
                Switch::new(("brainz-grant", index), (*on).into())
                    .on_click(cx.listener(move |this, state: &ToggleState, _, cx| {
                        this.set_grant(grant_for_click.clone(), *state == ToggleState::Selected, cx)
                    }))
                    .into_any_element(),
            ));
        }
        page = page.child(agents);

        let mut mac = Self::section("Mac access", "What macOS lets Brainz use.");
        if let Some(error) = &snapshot.mac_error {
            mac = mac.child(
                Label::new(error.clone())
                    .color(Color::Error)
                    .size(LabelSize::Small),
            );
        }
        let calendar_on = matches!(snapshot.calendar, Some(crate::LoadState::Ready));
        mac = mac.child(Self::row(
            "Calendars",
            "Needed for meeting prep, briefs and the Calendar card",
            if calendar_on {
                Self::status(true, "On", "Off")
            } else {
                Button::new("brainz-mac-calendar", "Turn on")
                    .on_click(|_, _, cx| {
                        cx.open_url(
                            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
                        )
                    })
                    .into_any_element()
            },
        ));
        for (index, access) in snapshot.mac.iter().enumerate() {
            let key = access.key;
            let url = access.settings_url;
            let control = if access.on {
                Self::status(true, "On", "Off")
            } else if access.can_ask {
                Button::new(("brainz-mac-ask", index), "Turn on")
                    .on_click(cx.listener(move |this, _, _, cx| this.request_mac(key, cx)))
                    .into_any_element()
            } else {
                Button::new(("brainz-mac-open", index), "Open Settings")
                    .on_click(move |_, _, cx| cx.open_url(url))
                    .into_any_element()
            };
            mac = mac.child(Self::row(access.title, access.why, control));
        }
        mac = mac.child(Self::row(
            "Accessibility",
            "Needed to arrange windows and read selected text. Brainz Windows has its own entry in Settings.",
            Button::new("brainz-mac-accessibility", "Open Settings")
                .on_click(|_, _, cx| {
                    cx.open_url(
                        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
                    )
                })
                .into_any_element(),
        ));
        page = page.child(mac);

        let chrome = Self::section(
            "Browser",
            "Brainz only sees work links you choose to share.",
        )
        .child(Self::row(
            "Chrome companion",
            "Lets Brainz see the work tabs you link, like pull requests and docs",
            if snapshot.chrome_connected {
                Button::new("brainz-chrome-disconnect", "Disconnect")
                    .on_click(cx.listener(|this, _, _, cx| this.disconnect_chrome(cx)))
                    .into_any_element()
            } else {
                Self::status(false, "Connected", "Not connected")
            },
        ))
        .child(Self::row(
            "Recent and Watch",
            "Turned on per project from the avatar's Recent settings",
            Label::new("Per project")
                .color(Color::Muted)
                .size(LabelSize::Small)
                .into_any_element(),
        ));
        page = page.child(chrome);

        let recordings =
            Self::section("Recordings", "Call recordings stay on this Mac.").child(Self::row(
                "Delete call audio after 30 days",
                "For calls saved to your brain. Notes and transcripts stay; only the sound goes.",
                Switch::new(
                    "brainz-delete-call-audio",
                    snapshot.policy.delete_call_audio.into(),
                )
                .on_click(cx.listener(|this, state: &ToggleState, _, cx| {
                    this.set_delete_call_audio(*state == ToggleState::Selected, cx)
                }))
                .into_any_element(),
            ));
        page = page.child(recordings);

        let mut changes = Self::section(
            "Files agents changed",
            "Undo puts a file back the way it was before that change. Kept for 14 days.",
        );
        if snapshot.changes.is_empty() {
            changes = changes.child(
                Label::new("Nothing yet.")
                    .color(Color::Muted)
                    .size(LabelSize::Small),
            );
        }
        let home = util::paths::home_dir();
        for (index, change) in snapshot.changes.iter().enumerate() {
            let shown = change
                .path
                .strip_prefix(home)
                .map(|relative| format!("~/{}", relative.display()))
                .unwrap_or_else(|_| change.path.display().to_string());
            let when = chrono::DateTime::parse_from_rfc3339(&change.at)
                .map(|at| {
                    at.with_timezone(&chrono::Local)
                        .format("%b %-d, %-I:%M %p")
                        .to_string()
                })
                .unwrap_or_else(|_| change.at.clone());
            let detail = if change.existed {
                format!("Edited {when}")
            } else {
                format!("Created {when}")
            };
            let id = change.id.clone();
            changes = changes.child(Self::row(
                shown,
                detail,
                Button::new(("brainz-undo", index), "Undo")
                    .on_click(cx.listener(move |this, _, _, cx| this.undo(id.clone(), cx)))
                    .into_any_element(),
            ));
        }
        page = page.child(changes);

        let mut activity = Self::section(
            "Recent agent actions",
            "Actions that reached outside your brain and were sent to you to approve.",
        );
        if snapshot.activity.is_empty() {
            activity = activity.child(
                Label::new("Nothing yet.")
                    .color(Color::Muted)
                    .size(LabelSize::Small),
            );
        }
        for item in &snapshot.activity {
            let when = chrono::DateTime::parse_from_rfc3339(&item.at)
                .map(|at| {
                    at.with_timezone(&chrono::Local)
                        .format("%b %-d, %-I:%M %p")
                        .to_string()
                })
                .unwrap_or_else(|_| item.at.clone());
            let tool = item.tool.trim_start_matches("mcp__").replace("__", " · ");
            activity = activity.child(Self::row(
                tool,
                item.detail.clone(),
                Label::new(when)
                    .color(Color::Muted)
                    .size(LabelSize::Small)
                    .into_any_element(),
            ));
        }
        page.child(activity)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_hook_is_added_once_and_removed_without_touching_others() {
        let guard = Path::new("/tmp/brainz/hooks/brainz-guard.sh");
        let mut settings = serde_json::json!({
            "model": "x",
            "hooks": { "PreToolUse": [{ "matcher": "Edit", "hooks": [{ "type": "command", "command": "/other" }] }] }
        });
        set_guard_hook(&mut settings, guard, true);
        set_guard_hook(&mut settings, guard, true);
        assert_eq!(
            settings["hooks"]["PreToolUse"].as_array().map(Vec::len),
            Some(2)
        );
        set_guard_hook(&mut settings, guard, false);
        assert_eq!(
            settings["hooks"]["PreToolUse"].as_array().map(Vec::len),
            Some(1)
        );
        assert_eq!(
            settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "/other"
        );
        assert_eq!(settings["model"], "x");
    }

    #[test]
    fn grants_toggle_only_their_own_rules() {
        let grant = Grant {
            title: "Run Python scripts".into(),
            detail: "".into(),
            rules: vec!["Bash(python3:*)".into()],
        };
        let mut settings = serde_json::json!({ "permissions": { "allow": ["Bash(git:*)"] } });
        set_grant(&mut settings, &grant, true).unwrap();
        assert_eq!(
            allowed_rules(&settings),
            vec!["Bash(git:*)", "Bash(python3:*)"]
        );
        set_grant(&mut settings, &grant, false).unwrap();
        assert_eq!(allowed_rules(&settings), vec!["Bash(git:*)"]);
    }

    #[test]
    fn undo_restores_edits_and_removes_created_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let log = dir.path().join("changes.jsonl");
        let backups = dir.path().join("undo");
        std::fs::create_dir(&backups)?;
        let note = dir.path().join("note.md");
        let fresh = dir.path().join("fresh.md");
        std::fs::write(&backups.join("1-1"), "original")?;
        std::fs::write(&backups.join("2-1"), "first edit")?;
        std::fs::write(&note, "second edit")?;
        std::fs::write(&fresh, "made by agent")?;
        let line = |id: &str, path: &Path, existed: bool| {
            format!(
                "{{\"at\":\"2026-12-21T15:00:00Z\",\"id\":\"{id}\",\"path\":\"{}\",\"existed\":{existed}}}\n",
                path.display()
            )
        };
        std::fs::write(
            &log,
            [
                line("1-1", &note, true),
                line("2-1", &note, true),
                line("3-1", &fresh, false),
            ]
            .concat(),
        )?;
        undo_change(&log, &backups, "1-1")?;
        assert_eq!(std::fs::read_to_string(&note)?, "original");
        assert_eq!(read_changes(&log).len(), 1);
        assert!(!backups.join("2-1").exists());
        undo_change(&log, &backups, "3-1")?;
        assert!(!fresh.exists());
        assert!(read_changes(&log).is_empty());
        assert!(undo_change(&log, &backups, "../x").is_err());
        Ok(())
    }

    /// Runs the real guard script against sample tool calls.
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn guard_asks_for_outward_actions_only() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("guard.sh");
        let log = dir.path().join("activity.jsonl");
        let changes = dir.path().join("changes.jsonl");
        let undo = dir.path().join("undo");
        let text = guard_script()
            .replace(
                &activity_path().display().to_string(),
                &log.display().to_string(),
            )
            .replace(
                &changes_path().display().to_string(),
                &changes.display().to_string(),
            )
            .replace(
                &undo_dir().display().to_string(),
                &undo.display().to_string(),
            );
        std::fs::write(&script, text).unwrap();
        let run = |input: &str| {
            use std::io::Write as _;
            let mut child = std::process::Command::new("/bin/sh")
                .arg(&script)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            String::from_utf8_lossy(&output.stdout).contains("\"ask\"")
        };
        assert!(run(
            r#"{"tool_name":"mcp__claude_ai_Gmail__send_message","tool_input":{}}"#
        ));
        assert!(run(
            r#"{"tool_name":"mcp__vapi-mcp__create_call","tool_input":{}}"#
        ));
        assert!(run(
            r#"{"tool_name":"mcp__Linear__createIssue","tool_input":{}}"#
        ));
        assert!(!run(
            r#"{"tool_name":"mcp__granola__get_meetings","tool_input":{}}"#
        ));
        assert!(!run(
            r#"{"tool_name":"mcp__claude_ai_Gmail__search_threads","tool_input":{}}"#
        ));
        assert!(run(
            r#"{"tool_name":"Bash","tool_input":{"command":"git push origin main"}}"#
        ));
        assert!(run(
            r#"{"tool_name":"Bash","tool_input":{"command":"curl -X POST https://x"}}"#
        ));
        assert!(run(
            r#"{"tool_name":"Bash","tool_input":{"command":"rm notes.md"}}"#
        ));
        assert!(!run(
            r#"{"tool_name":"Bash","tool_input":{"command":"git status"}}"#
        ));
        assert!(!run(
            r#"{"tool_name":"Bash","tool_input":{"command":"grep -r term ."}}"#
        ));
        let note = dir.path().join("note.md");
        std::fs::write(&note, "before").unwrap();
        let edit = format!(
            r#"{{"tool_name":"Edit","tool_input":{{"file_path":"{}","old_string":"a"}}}}"#,
            note.display()
        );
        assert!(!run(&edit));
        let recorded = read_changes(&changes);
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].existed);
        assert_eq!(
            std::fs::read_to_string(undo.join(&recorded[0].id)).unwrap(),
            "before"
        );
        let logged = std::fs::read_to_string(&log).unwrap();
        assert_eq!(logged.lines().count(), 6);
        assert!(logged.contains("send_message"));
    }
}
