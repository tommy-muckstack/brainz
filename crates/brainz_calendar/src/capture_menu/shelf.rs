//! Scoped source identities and deterministic local ranking. No provider reads.
use super::*;
use anyhow::ensure;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    sync::Mutex,
};

pub const DAY: i64 = 86400;
const LIMIT: usize = 128;
static WRITER: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    Pr,
    Look,
    Report,
    Issue,
    Thread,
    Document,
    Prototype,
    Note,
    Text,
    Link,
}
impl Kind {
    pub fn can_watch(self) -> bool {
        matches!(
            self,
            Self::Pr | Self::Look | Self::Report | Self::Issue | Self::Thread
        )
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pr => "GitHub PR",
            Self::Look => "Looker",
            Self::Report => "Dashboard",
            Self::Issue => "Jira",
            Self::Thread => "Slack thread",
            Self::Document => "Document",
            Self::Prototype => "Prototype",
            Self::Note => "Brain note",
            Self::Text => "Local excerpt",
            Self::Link => "Link only",
        }
    }
    pub fn action(self) -> (&'static str, &'static str) {
        match self {
            Self::Thread => (
                "Draft reply",
                "Draft a reply using the attached reference. Ask if thread content is missing.",
            ),
            Self::Text => ("Rewrite", "Rewrite the attached passage clearly."),
            Self::Look | Self::Report => {
                ("Inspect", "What evidence would help interpret this report?")
            }
            Self::Issue => ("Ask", "What should I check on this issue?"),
            _ => (
                "Ask",
                "Help me with this reference. Distinguish a link from evidence.",
            ),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    pub value: String,
}
fn atom(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 120
        && !s.starts_with('.')
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
fn number(s: &str) -> bool {
    s.parse::<u64>().is_ok_and(|n| n > 0 && n.to_string() == s)
}
fn issue(s: &str) -> bool {
    s.split_once('-').is_some_and(|(key, n)| {
        (2..=16).contains(&key.len())
            && key.starts_with(|c: char| c.is_ascii_uppercase())
            && key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && number(n)
    })
}

impl Source {
    pub fn parse(raw: &str) -> Self {
        if let Some(source) = Self::link(raw.trim()) {
            return source;
        }
        Self {
            kind: if issue(raw.trim()) {
                Kind::Issue
            } else {
                Kind::Text
            },
            value: raw.to_owned(),
        }
    }
    pub fn link(raw: &str) -> Option<Self> {
        if raw.len() > 2000 || raw.chars().any(char::is_whitespace) || raw.contains(['\\', '@']) {
            return None;
        }
        let url = url::Url::parse(raw).ok()?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return None;
        }
        let host = url.domain()?;
        let parts: Vec<_> = url.path().trim_matches('/').split('/').collect();
        if !parts.iter().all(|p| atom(p)) {
            return None;
        }
        if url.query_pairs().any(|(k, _)| {
            !matches!(
                k.as_ref(),
                "utm_source" | "utm_medium" | "utm_campaign" | "utm_content"
            )
        }) {
            return None;
        }
        if parts.iter().any(|p| {
            matches!(
                p.to_ascii_lowercase().as_str(),
                "login"
                    | "admin"
                    | "password"
                    | "billing"
                    | "medical"
                    | "payments"
                    | "banking"
                    | "finance"
                    | "settings"
            )
        }) {
            return None;
        }
        let (kind, path) = match (host, parts.as_slice()) {
            (
                "github.com",
                [org, repo, "pull", n] | [org, repo, "pull", n, "files" | "commits" | "checks"],
            ) if number(n) => (
                Kind::Pr,
                format!(
                    "{}/{}/pull/{n}",
                    org.to_ascii_lowercase(),
                    repo.to_ascii_lowercase()
                ),
            ),
            (
                "docs.google.com",
                [
                    kind @ ("document" | "spreadsheets" | "presentation"),
                    "d",
                    id,
                    ..,
                ],
            ) if id.len() >= 8 => (Kind::Document, format!("{kind}/d/{id}")),
            ("www.figma.com", ["design" | "proto" | "file", id, ..]) if id.len() >= 6 => {
                (Kind::Prototype, format!("design/{id}"))
            }
            (_, ["browse", key]) if host.ends_with(".atlassian.net") && issue(key) => {
                (Kind::Issue, format!("browse/{key}"))
            }
            (_, ["archives", channel, stamp])
                if host.ends_with(".slack.com")
                    && channel.starts_with('C')
                    && stamp
                        .strip_prefix('p')
                        .is_some_and(|id| id.len() == 16 && number(id)) =>
            {
                (Kind::Thread, format!("archives/{channel}/{stamp}"))
            }
            (_, ["looks", id]) if host.ends_with(".looker.com") && number(id) => {
                (Kind::Look, format!("looks/{id}"))
            }
            (_, ["dashboards", id]) if host.ends_with(".looker.com") && number(id) => {
                (Kind::Report, format!("dashboards/{id}"))
            }
            _ if !host.starts_with("github.com.")
                && !host.starts_with("docs.google.com.")
                && url.query().is_none()
                && url.fragment().is_none()
                && ![
                    "github.com",
                    "docs.google.com",
                    "www.figma.com",
                    "mail.google.com",
                    "accounts.google.com",
                    "localhost",
                ]
                .contains(&host)
                && host.contains('.')
                && ![".looker.com", ".slack.com", ".atlassian.net", ".local"]
                    .iter()
                    .any(|end| host.ends_with(end)) =>
            {
                (Kind::Link, parts.join("/"))
            }
            _ => return None,
        };
        if url.fragment().is_some() && kind != Kind::Pr {
            return None;
        }
        Some(Self {
            kind,
            value: format!("https://{host}/{path}"),
        })
    }
    pub fn sensitive(&self) -> bool {
        let lower = self.value.to_lowercase();
        if lower.contains('\0')
            || lower.contains("-----begin ")
            || lower.contains("oauth")
            || lower.contains("signed_url")
        {
            return true;
        }
        [
            "password",
            "authorization:",
            "private key",
            "access_token",
            "secret=",
            "token=",
            "sk-",
            "ghp_",
            "xoxb-",
            "bearer ",
            "api_key",
            "session=",
        ]
        .iter()
        .any(|s| lower.contains(s))
            || (self.kind == Kind::Text
                && (lower.split_whitespace().any(|w| {
                    w.contains("://")
                        && Source::link(w.trim_matches(|c: char| "()[]<>,".contains(c))).is_none()
                }) || lower.starts_with("javascript:")
                    || lower.starts_with("data:")))
    }
    pub fn site(&self) -> Option<String> {
        Self::link(&self.value)
            .filter(|s| s == self)
            .and_then(|s| url::Url::parse(&s.value).ok()?.domain().map(str::to_owned))
    }
    pub fn label(&self) -> String {
        let short = self.value.split_whitespace().collect::<Vec<_>>().join(" ");
        let name = short.strip_prefix("https://").unwrap_or(&short);
        if self.kind == Kind::Text {
            name.chars().take(62).collect()
        } else {
            name.to_owned()
        }
    }
    pub fn excerpt(&self) -> String {
        if self.kind == Kind::Note {
            return self.value.clone();
        }
        let kind = if self.site().is_some() {
            "Link only"
        } else {
            "Local excerpt"
        };
        format!("{kind} · {}\n{}", self.kind.label(), self.value)
    }
    pub fn key(&self, project: &Option<String>) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!("{project:?}\0{:?}\0{}", self.kind, self.value))
        )
    }
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Activity {
    pub visits: u32,
    pub seconds: u32,
    pub edit: bool,
    pub linked: bool,
    pub paired: bool,
}
impl Activity {
    fn score(&self, age: i64) -> i64 {
        if !(0..DAY).contains(&age) {
            return 0;
        }
        3 * i64::from(self.visits.saturating_sub(1).min(4))
            + match self.seconds {
                0..=119 => 0,
                120..=299 => 2,
                300..=899 => 4,
                _ => 8,
            }
            + 4 * i64::from(self.edit)
            + 4 * i64::from(self.linked)
            + 2 * i64::from(self.paired)
            - if age >= 43200 {
                4
            } else if age >= 21600 {
                2
            } else {
                0
            }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub source: Source,
    pub project: Option<String>,
    pub last: i64,
    pub keep: i64,
    pub buckets: BTreeMap<i64, Activity>,
    pub label: Option<String>,
}
impl Entry {
    pub fn score(&self, now: i64) -> i64 {
        if self.keep > now {
            return 100;
        }
        self.aggregate(now).score(now - self.last)
    }
    pub fn aggregate(&self, now: i64) -> Activity {
        let mut sum = Activity::default();
        for a in self.buckets.range((now - DAY + 1)..=now).map(|(_, a)| a) {
            sum.visits = sum.visits.saturating_add(a.visits);
            sum.seconds = sum.seconds.saturating_add(a.seconds);
            sum.edit |= a.edit;
            sum.linked |= a.linked;
            sum.paired |= a.paired;
        }
        sum
    }
    pub fn title(&self) -> String {
        self.label.clone().unwrap_or_else(|| self.source.label())
    }
    pub fn reason(&self, now: i64) -> String {
        if self.keep > now {
            return format!("Kept · {}d left", (self.keep - now + DAY - 1) / DAY);
        }
        let active = self.aggregate(now);
        if active.edit {
            return "Used as context".into();
        }
        format!(
            "{} visits · {} active min",
            active.visits,
            active.seconds / 60
        )
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Returns {
    site: String,
    last: i64,
    days: BTreeMap<i32, u8>,
}
pub fn local_day(now: i64) -> i32 {
    use chrono::Datelike as _;
    chrono::DateTime::from_timestamp(now, 0)
        .map(|d| d.with_timezone(&chrono::Local).num_days_from_ce())
        .unwrap_or_default()
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub sequence: u64,
    pub tabs: bool,
    pub offers_off: bool,
    pub offered: i32,
    pub returns: BTreeMap<String, Returns>,
    pub declined: BTreeMap<String, i64>,

    pub version: u32,
    pub revision: u64,
    pub enabled: bool,
    pub expanded: bool,
    pub items: BTreeMap<String, Entry>,
    pub blocked: HashSet<String>,
    pub dismissed: BTreeMap<String, i64>,
    pub generation: u64,
}
impl State {
    pub fn clear_tabs(&mut self, now: i64) {
        self.generation += 1;
        self.returns.clear();
        self.items.retain(|_, e| {
            if e.source.site().is_none() {
                return true;
            }
            e.buckets.clear();
            e.label = None;
            e.keep > now
        });
    }
    pub fn forget_site(&mut self, host: &str, now: i64) {
        self.generation += 1;
        self.returns.retain(|_, r| r.site != host);
        self.items.retain(|_, e| {
            if e.source.site().as_deref() != Some(host) {
                return true;
            }
            e.label = None;
            e.buckets.clear();
            e.keep > now
        });
    }
    pub fn credit_return(&mut self, key: String, now: i64, host: &str) {
        if self.offers_off || self.returns.len() >= LIMIT && !self.returns.contains_key(&key) {
            return;
        }
        let day = local_day(now);
        let item = self.returns.entry(key).or_default();
        if now - item.last < 900 || item.days.keys().any(|d| *d > day) {
            return;
        }
        item.last = now;
        item.site = host.to_owned();
        let n = item.days.entry(day).or_default();
        *n = n.saturating_add(1);
    }
    pub fn offer(&self, key: &str, now: i64) -> Option<usize> {
        if self.offers_off
            || self.offered >= local_day(now)
            || self.declined.get(key).is_some_and(|until| *until > now)
        {
            return None;
        }
        let r = self.returns.get(key)?;
        let total = r.days.values().map(|n| *n as usize).sum::<usize>();
        (r.days.len() >= 2 && total >= 6).then_some(total)
    }
    pub fn prune(&mut self, now: i64) {
        self.declined.retain(|_, until| *until > now);
        let day = local_day(now);
        self.returns.retain(|_, r| {
            r.days.retain(|d, _| *d >= day - 6 && *d <= day);
            !r.days.is_empty()
        });

        self.dismissed.retain(|_, until| *until > now);
        self.items.retain(|_, item| {
            item.buckets.retain(|t, _| *t > now - DAY && *t <= now);
            item.keep > now
                || (!item.buckets.is_empty() && item.last <= now && item.last > now - DAY)
        });
        while self.items.len() > LIMIT {
            let Some(key) = self
                .items
                .iter()
                .filter(|(_, e)| e.keep <= now)
                .min_by_key(|(_, e)| (e.score(now), e.last))
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            self.items.remove(&key);
        }
    }
    pub fn keep(&mut self, source: Source, project: Option<String>, now: i64) -> Result<()> {
        ensure!(
            source.excerpt().len() <= 2000
                && !source.sensitive()
                && !source.value.trim().is_empty(),
            "Edit the selection before keeping it."
        );
        ensure!(
            !source
                .site()
                .is_some_and(|site| self.blocked.contains(&site)),
            "Unblock the site in Recent settings first."
        );
        let key = source.key(&project);
        ensure!(
            self.items.len() < LIMIT || self.items.contains_key(&key),
            "Remove an old item first."
        );
        self.dismissed.remove(&key);
        let entry = self.items.entry(key).or_insert(Entry {
            source,
            project,
            last: now,
            keep: 0,
            buckets: Default::default(),
            label: None,
        });
        entry.keep = now + 7 * DAY;
        Ok(())
    }
    pub fn clear_notes(&mut self, now: i64) {
        self.generation += 1;
        self.items.retain(|_, e| {
            if e.source.kind == Kind::Note {
                e.buckets.clear();
                return e.keep > now;
            }
            for bucket in e.buckets.values_mut() {
                bucket.linked = false;
            }
            true
        });
    }
    pub fn clear(&mut self, now: i64) {
        self.generation += 1;
        self.returns.clear();
        self.items.retain(|_, item| {
            item.buckets.clear();
            item.label = None;
            item.keep > now
        });
    }
    pub fn ranked(&self, project: &Option<String>, now: i64) -> Vec<(String, Entry)> {
        let mut list: Vec<_> = self
            .items
            .iter()
            .filter(|(id, e)| {
                e.project == *project
                    && e.score(now) >= 8
                    && !self.dismissed.get(*id).is_some_and(|t| *t > now)
                    && !e.source.site().is_some_and(|s| self.blocked.contains(&s))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        list.sort_by_key(|(id, e)| {
            (
                std::cmp::Reverse(e.score(now)),
                std::cmp::Reverse(e.last),
                id.clone(),
            )
        });
        let mut providers = BTreeMap::new();
        list.retain(|(_, e)| {
            if e.keep > now {
                return true;
            }
            let count = providers
                .entry(
                    e.source
                        .site()
                        .unwrap_or_else(|| e.source.kind.label().into()),
                )
                .or_insert(0);
            *count += 1;
            *count <= 2
        });
        list
    }
}
pub fn read(path: &Path, now: i64) -> Result<State> {
    use std::io::Read as _;
    let mut state: State = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW_ANY | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => {
            ensure!(
                file.metadata()?.is_file() && file.metadata()?.len() <= 2_000_000,
                "Invalid shelf file"
            );
            let mut bytes = Vec::new();
            file.take(2_000_001).read_to_end(&mut bytes)?;
            serde_json::from_slice(&bytes)?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => State {
            version: 1,
            ..Default::default()
        },
        Err(e) => return Err(e.into()),
    };
    ensure!(
        state.generation < u64::MAX - 1
            && state.revision < u64::MAX - 1
            && state.version == 1
            && state.items.len() <= LIMIT
            && state
                .items
                .iter()
                .all(|(id, e)| *id == e.source.key(&e.project)),
        "Unsupported recent context"
    );
    state.prune(now);
    Ok(state)
}
pub fn update(path: &Path, change: impl FnOnce(&mut State) -> Result<()>) -> Result<State> {
    let _guard = WRITER.lock().map_err(|_| anyhow!("Shelf busy"))?;
    let dir = path.parent().context("Missing shelf directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    ensure!(
        !dir.is_symlink() && !dir.parent().is_some_and(Path::is_symlink),
        "Unsafe context folder"
    );
    let now = chrono::Utc::now().timestamp();
    let mut state = read(path, now)?;
    change(&mut state)?;
    state.prune(now);
    state.revision = state.revision.checked_add(1).context("Invalid revision")?;
    let temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(temp.as_file(), &state)?;
    ensure!(temp.as_file().metadata()?.len() <= 2_000_000, "Shelf full");
    temp.persist(path)?;
    Ok(state)
}

#[test]
fn policy_examples_and_scope() -> Result<()> {
    for (visits, seconds, linked, points) in [
        (5, 600, false, 16),
        (3, 120, false, 8),
        (1, 1500, false, 8),
        (0, 0, false, 0),
        (1, 360, true, 8),
        (3, 330, false, 10),
        (1, 90, false, 0),
    ] {
        let activity = Activity {
            visits,
            seconds,
            linked,
            ..Default::default()
        };
        assert_eq!(activity.score(0), points);
        assert_eq!(activity.score(DAY), 0);
        if points == 10 {
            assert!(activity.score(13 * 3600) < 8)
        }
    }
    let mut s = State::default();
    let link = Source::parse("https://github.com/Test/Repo/pull/42/files?utm_source=ad");
    assert_eq!(link, Source::parse("https://github.com/test/repo/pull/42"));
    assert_eq!(link.kind, Kind::Pr);
    for url in [
        "123",
        "https://github.com/a/b/pull/42?token=123",
        "https://mail.google.com/mail",
        "http://github.com/a/b/pull/1",
        "https://github.com.evil.org/a/b/pull/1",
    ] {
        assert_eq!(Source::link(url), None);
    }
    s.keep(link, Some("a".into()), 0)?;
    assert!(s.ranked(&None, 10).is_empty());
    assert_eq!(s.ranked(&Some("a".into()), 1).len(), 1);
    s.clear(2);
    assert_eq!(s.items.len(), 1);
    s.prune(7 * DAY);
    assert!(s.items.is_empty());
    let dir = tempfile::tempdir()?;
    let path = dir.path().canonicalize()?.join("state.json");
    fs::write(&path, b"future")?;
    assert!(update(&path, |_| Ok(())).is_err());
    assert_eq!(fs::read(path)?, b"future");
    Ok(())
}

#[test]
fn return_offer_needs_two_dates_and_five_real_returns() {
    let now = 1_780_000_000;
    let mut state = State::default();
    for i in 0..5 {
        let at = now - DAY + i * 900;
        state.credit_return("a".into(), at, "github.com");
        state.credit_return("a".into(), at + 5, "github.com");
        state.credit_return("a".into(), at - 1, "github.com");
    }
    assert!(state.offer("a", now).is_none());
    state.credit_return("a".into(), now, "github.com");
    assert_eq!(state.offer("a", now), Some(6));
    state.forget_site("github.com", now);
    assert!(state.returns.is_empty());
}

#[test]
fn sidecar_rejects_newer_state_and_keeps_survive_clear() -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let temp = tempfile::tempdir()?;
    let path = temp.path().canonicalize()?.join("brain/state.json");
    let now = chrono::Utc::now().timestamp();
    let state = update(&path, |state| {
        state.keep(Source::parse("Draft only"), None, now)
    })?;
    assert!(!state.enabled && !state.tabs);
    let alias = temp.path().canonicalize()?.join("alias");
    std::os::unix::fs::symlink(path.parent().context("folder")?, &alias)?;
    assert!(read(&alias.join("state.json"), now).is_err());
    assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
    let state = update(&path, |state| {
        state.clear(now);
        Ok(())
    })?;
    assert_eq!(state.ranked(&None, now).len(), 1);
    assert!(read(&path, now + 8 * DAY)?.items.is_empty());
    let future = br#"{"version":99}"#;
    fs::write(&path, future)?;
    assert!(update(&path, |_| Ok(())).is_err());
    assert_eq!(fs::read(path)?, future);
    Ok(())
}
