use std::{
    collections::HashSet,
    fs,
    io::Read as _,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_SNAPSHOT_BYTES: usize = 128 * 1024;
pub const MAX_INSTRUCTION_CHARS: usize = 2_000;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Codex,
    Bridge,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Stopping,
    Waiting,
    Queued,
    Working,
    NeedsYou,
    Ready,
    Stopped,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopping => "Stop requested",
            Self::Queued => "Queued",
            Self::Waiting => "Waiting",
            Self::Working => "Working",
            Self::NeedsYou => "Needs you",
            Self::Ready => "Ready",
            Self::Stopped => "Stopped",
            Self::Failed => "Failed",
        }
    }

    pub fn active(self) -> bool {
        matches!(
            self,
            Self::Waiting | Self::Queued | Self::Working | Self::NeedsYou | Self::Stopping
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct MeetingRef {
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    pub(crate) event: Option<Box<crate::CalendarEvent>>,
    pub key: String,
    pub capture: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<u64>,
    pub title: String,
    pub calendar: String,
    pub start: DateTime<chrono::Local>,
}

#[cfg(target_os = "macos")]
impl From<&crate::CalendarEvent> for MeetingRef {
    fn from(event: &crate::CalendarEvent) -> Self {
        Self {
            event: Some(Box::new(event.clone())),
            key: crate::codex_work::proactive::key(event),
            capture: None,
            duration_seconds: None,
            title: event.title.to_string(),
            calendar: event.calendar.to_string(),
            start: event.start,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Version {
    pub body: String,
    pub done: bool,
    pub author: String,
    pub at: Option<DateTime<Utc>>,
}

/// A proposed change is separate from the draft, clipboard and future prompts.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Suggestion {
    pub reviewer: String,
    pub quote: String,
    pub reason: String,
    pub replacement: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Section {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) saved_note: Option<String>,
    // In chat these are the previews for this turn. On the task they are
    // snapshots explicitly inserted by the user, independent of chat history.
    #[cfg(target_os = "macos")]
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::codex_work::wireframe::saved"
    )]
    pub(crate) images: Vec<crate::codex_work::wireframe::Frame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) prior_turns: Vec<(String, Option<String>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) commitments: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) resolutions: Vec<(String, DateTime<Utc>)>,
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) handoffs: Vec<crate::codex_work::follow_through::Handoff>,
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) draft: Option<crate::codex_work::follow_through::Draft>,
    #[serde(skip)]
    pub(crate) replace_selection: bool,
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) watch: Option<Box<crate::codex_work::ownership::Watch>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_on: Option<chrono::NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Version>,
    // Hashed follow-up pattern, retained when a worker joins an existing brief.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub author: String,
    pub key: String,
    pub title: String,
    pub body: String,
    pub done: bool,
}

impl Section {
    pub fn kind(&self) -> &'static str {
        match self.key.split(':').nth(1) {
            Some("task") => "Task",
            Some("discovery") => "Discovery",
            Some("decision") => "Decision",
            Some("prep") => "Pre-meeting brief",
            Some("notes") => "Notes",
            Some("scorecard") => "Scorecard",
            Some("recap") => "Recap",
            Some("research" | "calendar" | "question") => "Q&A",
            _ => "Follow-up",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Work {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) away: Option<(Uuid, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) task_avatar: Option<(String, String)>,
    // Derived from the queue's plan. Scheduling slots and connector labels can
    // both change during a run without changing who owns the conversation.
    #[cfg(target_os = "macos")]
    #[serde(skip)]
    pub(crate) lead: Option<crate::codex_work::specialists::Role>,
    #[cfg(target_os = "macos")]
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::codex_work::wireframe::decode"
    )]
    pub(crate) wireframes: Vec<crate::codex_work::wireframe::Frame>,
    #[cfg(target_os = "macos")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) prototype: Vec<crate::codex_work::ownership::Screen>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<Section>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<MeetingRef>,
    #[serde(skip)]
    pub meeting_id: Option<String>,
    #[serde(skip)]
    pub temporary_until: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub approval: Option<(Uuid, String)>,
    pub result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_result: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_slot: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prep_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series_key: Option<String>,
    pub id: Uuid,
    pub title: String,
    pub worker: Option<String>,
    pub project_id: Option<String>,
    pub decision: Option<String>,
    pub reason: Option<String>,
    pub review_url: Option<String>,
    pub status: Status,
    pub milestone: String,
    pub url: Option<String>,
    pub updated_at: DateTime<Utc>,
}

impl Work {
    pub(crate) fn is_live(&self) -> bool {
        self.prep_key
            .as_deref()
            .is_some_and(|key| key.starts_with("live:"))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeetingReminder {
    pub key: String,
    pub source: PathBuf,
    pub meeting: String,
    pub due: String,
    pub task: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Inbox {
    #[serde(skip)]
    pub highlights: Vec<MeetingReminder>,
    pub version: u32,
    pub mode: Mode,
    pub items: Vec<Work>,
    pub heartbeat_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub supports_prep: bool,
    #[serde(skip)]
    pub run_usage: Option<(u32, u64, Option<u32>)>,
    #[serde(skip)]
    pub signed_in: bool,
}

impl Inbox {
    pub fn online(&self) -> bool {
        if self.mode == Mode::Codex {
            return self.signed_in;
        }
        self.heartbeat_at
            .is_some_and(|heartbeat| (-5..=45).contains(&(Utc::now() - heartbeat).num_seconds()))
    }

    pub fn can_prep(&self) -> bool {
        self.online() && self.supports_prep
    }
}

pub fn external(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

#[derive(Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Command {
    Start {
        #[cfg(target_os = "macos")]
        #[serde(skip)]
        plan: Option<crate::codex_work::specialists::Plan>,
        #[serde(skip)]
        worker_slot: Option<usize>,
        #[serde(skip)]
        meeting: Option<MeetingRef>,
        #[serde(skip)]
        prep_key: Option<String>,
        #[serde(skip)]
        series_key: Option<String>,
        #[serde(skip)]
        note: Option<String>,
        instruction: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        project_id: Option<String>,
    },
    Steer {
        task_id: Uuid,
        instruction: String,
    },
    Stop {
        task_id: Uuid,
    },
}

#[derive(Serialize)]
struct Request {
    version: u32,
    id: Uuid,
    created_at: DateTime<Utc>,
    #[serde(flatten)]
    command: Command,
}

pub fn root() -> PathBuf {
    paths::data_dir().join("dot-work")
}

pub fn load_route(root: &Path, expected: Mode) -> Result<Option<Inbox>> {
    #[cfg(target_os = "macos")]
    if expected == Mode::Codex {
        return crate::codex_work::snapshot(root).map(Some);
    }
    let snapshot = load(root)?;
    ensure!(
        snapshot.as_ref().is_none_or(|inbox| inbox.mode == expected),
        "Unpaired inbox. Check the Brain workspace and reopen the avatar."
    );
    Ok(snapshot)
}

pub fn load(root: &Path) -> Result<Option<Inbox>> {
    let file = match fs::File::open(root.join("inbox.json")) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("read Dot inbox"),
    };
    let mut bytes = Vec::new();
    file.take((MAX_SNAPSHOT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    parse(&bytes).map(Some)
}

fn parse(bytes: &[u8]) -> Result<Inbox> {
    ensure!(
        bytes.len() <= MAX_SNAPSHOT_BYTES,
        "Dot inbox exceeds the size limit"
    );
    let mut inbox: Inbox = serde_json::from_slice(bytes).context("invalid Dot inbox")?;
    ensure!(inbox.version == 1, "unsupported Dot inbox version");
    let mut ids = HashSet::new();
    inbox.items.retain_mut(|work| {
        // Only a local task can own a local edit.
        work.edited_result = None;
        work.worker_slot = None;
        work.meeting = None;
        work.sections.clear();
        work.prep_key = None;
        work.series_key = None;
        !work.title.trim().is_empty()
            && work.title.chars().count() <= 120
            && work.milestone.chars().count() <= 220
            && work
                .worker
                .as_ref()
                .is_none_or(|worker| worker.chars().count() <= 50)
            && ids.insert(work.id)
    });
    inbox
        .items
        .sort_by_key(|work| (!work.status.active(), std::cmp::Reverse(work.updated_at)));
    inbox.items.truncate(16);
    Ok(inbox)
}

#[cfg(test)]
pub fn submit(root: &Path, expected_mode: Mode, command: Command) -> Result<()> {
    submit_for_brain(root, expected_mode, command, None)
}

pub fn submit_for_brain(
    root: &Path,
    expected_mode: Mode,
    command: Command,
    brain: Option<PathBuf>,
) -> Result<()> {
    if expected_mode == Mode::Codex {
        if let Command::Start { instruction, .. } | Command::Steer { instruction, .. } = &command {
            validate_instruction(instruction)?;
        }
        #[cfg(target_os = "macos")]
        return crate::codex_work::submit(root, command, brain);
        #[cfg(not(target_os = "macos"))]
        anyhow::bail!("Codex tasks require macOS.");
    }
    #[cfg(target_os = "macos")]
    if let Command::Start { instruction, .. } | Command::Steer { instruction, .. } = &command {
        ensure!(
            !crate::codex_work::mentions_slack(instruction),
            "Slack drafts require a local worker. Nothing was queued."
        );
    }
    #[cfg(target_os = "macos")]
    ensure!(
        !matches!(&command, Command::Start { plan: Some(_), .. }),
        "Private tasks cannot use a bridge."
    );
    let inbox = load(root)?.context("Dot inbox isn't configured")?;
    ensure!(
        inbox.mode == expected_mode,
        "Dot inbox mode changed; reopen the avatar"
    );
    ensure!(
        inbox.online(),
        "Worker offline. Check the connection and try again."
    );
    match &command {
        Command::Start { instruction, .. } => validate_instruction(instruction)?,
        Command::Steer {
            task_id,
            instruction,
        } => {
            validate_instruction(instruction)?;
            validate_active(&inbox, task_id)?;
        }
        Command::Stop { task_id } => validate_active(&inbox, task_id)?,
    }
    let path = root.join("outbox");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir_all(&path)?;
    let request = Request {
        version: 1,
        id: Uuid::new_v4(),
        created_at: Utc::now(),
        command,
    };
    let file = tempfile::NamedTempFile::new_in(&path)?;
    serde_json::to_writer(file.as_file(), &request)?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path.join(format!("{}.json", request.id)))
        .map_err(|error| error.error)?;
    #[cfg(target_os = "macos")]
    {
        let (action, id) = match request.command {
            Command::Start { .. } => ("Start requested", request.id),
            Command::Steer { task_id, .. } => ("Steer requested", task_id),
            Command::Stop { task_id } => ("Stop requested", task_id),
        };
        crate::activity::record(root, "Bridge", action, Some(id), "");
    }
    Ok(())
}

pub(crate) fn validate_instruction(instruction: &str) -> Result<()> {
    ensure!(!instruction.trim().is_empty(), "Enter an instruction first");
    ensure!(
        instruction.chars().count() <= MAX_INSTRUCTION_CHARS,
        "Use at most {MAX_INSTRUCTION_CHARS} characters"
    );
    Ok(())
}

fn validate_active(inbox: &Inbox, id: &Uuid) -> Result<()> {
    ensure!(
        inbox
            .items
            .iter()
            .any(|work| work.id == *id && work.status.active()),
        "This task is no longer active"
    );
    Ok(())
}

pub fn chatgpt_link(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("chatgpt.com")
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none())
    .then_some(url)
}

pub fn reveal(value: &str, frame: usize) -> String {
    let count = value.chars().count();
    value
        .chars()
        .take((count * frame.min(12)).div_ceil(12))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_stay_in_their_own_mode_and_check_current_status() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        assert_eq!(load(root)?, None);
        let task_id = Uuid::new_v4();
        let snapshot = |mode: &str, status: &str| {
            let item = serde_json::json!({
                "id": task_id, "title": "Example", "status": status,
                "milestone": "Starting", "updated_at": Utc::now()
            });
            fs::write(
                root.join("inbox.json"),
                serde_json::json!({
                    "version": 1, "mode": mode, "items": [item, item],"heartbeat_at":Utc::now()
                })
                .to_string(),
            )
        };
        snapshot("demo", "working")?;
        assert!(load_route(root, Mode::Bridge).is_err());
        assert!(submit(root, Mode::Bridge, Command::Stop { task_id }).is_err());
        assert!(!root.join("outbox").exists());
        snapshot("bridge", "working")?;
        #[cfg(target_os = "macos")]
        {
            use crate::codex_work::specialists::{Plan, Role};
            let private = Command::Start {
                plan: Some(Plan {
                    actions: false,
                    lead: Role::Strategy,
                    reviewer: Some(Role::Coding),
                }),
                worker_slot: None,
                meeting: None,
                prep_key: None,
                series_key: None,
                note: None,
                instruction: "Review a private draft".into(),
                project_id: None,
            };
            assert!(submit(root, Mode::Bridge, private).is_err());
            assert!(!root.join("outbox").exists());
        }
        assert_eq!(load(root)?.context("missing bridge")?.items.len(), 1);
        submit(
            root,
            Mode::Bridge,
            Command::Steer {
                task_id,
                instruction: "Compare both".into(),
            },
        )?;
        let entry = fs::read_dir(root.join("outbox"))?
            .next()
            .context("missing request")??;
        let request: serde_json::Value = serde_json::from_slice(&fs::read(entry.path())?)?;
        assert_eq!(
            request.get("action").and_then(|value| value.as_str()),
            Some("steer")
        );
        assert_eq!(request.get("task_id"), Some(&serde_json::json!(task_id)));

        submit(root, Mode::Bridge, Command::Stop { task_id })?;
        assert_eq!(fs::read_dir(root.join("outbox"))?.count(), 2);
        snapshot("bridge", "ready")?;
        assert!(submit(root, Mode::Bridge, Command::Stop { task_id }).is_err());
        Ok(())
    }

    #[test]
    fn stale_and_unpaired_snapshots_cannot_receive_commands() -> Result<()> {
        let root = tempfile::tempdir()?;
        let inbox = root.path().join("inbox.json");
        for heartbeat in [None, Some(Utc::now() - chrono::Duration::minutes(1))] {
            fs::write(&inbox,serde_json::json!({"version":1,"mode":"bridge","items":[],"supports_prep":true,"heartbeat_at":heartbeat}).to_string())?;

            assert!(!load_route(root.path(), Mode::Bridge)?.unwrap().can_prep());
            assert!(
                submit(
                    root.path(),
                    Mode::Bridge,
                    Command::Start {
                        #[cfg(target_os = "macos")]
                        plan: None,
                        worker_slot: None,
                        meeting: None,
                        prep_key: None,
                        series_key: None,
                        instruction: "Sample".into(),
                        note: None,
                        project_id: None
                    }
                )
                .is_err()
            );
            assert!(!root.path().join("outbox").exists());
        }
        Ok(())
    }

    #[test]
    fn only_opens_chatgpt_https() {
        assert!(chatgpt_link("https://chatgpt.com/library?file_id=sample").is_some());
        for unsafe_link in [
            "https://chatgpt.com.example.org/c/1",
            "https://user@chatgpt.com/c/1",
            "https://chatgpt.com:9999/c/1",
            "file:///tmp/a",
            "http://chatgpt.com/c/1",
        ] {
            assert!(chatgpt_link(unsafe_link).is_none(), "{unsafe_link}");
        }
    }

    #[test]
    fn rejects_unknown_version_and_reveals_unicode_safely() {
        assert!(parse(br#"{"version":2,"mode":"demo","items":[]}"#).is_err());
        assert_eq!(reveal("é🟠OK", 3), "é");
        assert_eq!(reveal("é🟠OK", 12), "é🟠OK");
        assert!(validate_instruction("   ").is_err());
    }
}
